//! Clone a generated message after editing a specified subset of each field.
use protobuf::{Parse, Serialize};

#[allow(nonstandard_style, unused, clippy::wrong_self_convention)]
mod generated {
    include!(env!("BATCH_RS"));
}
use generated::Batch;

#[cfg(all(not(test), feature = "count"))]
mod heap;
#[cfg(test)]
mod ownership;
#[cfg(all(not(test), not(feature = "count")))]
mod timing;

// The independently generated expected message also supplies the replacement
// values. Each setter owns the replacement before the slot is exposed.
fn edit(msg: &mut Batch, replacement: &Batch, stride: usize) {
    if stride == 0 {
        return;
    }
    let values = replacement.values();
    let labels = replacement.labels();
    for i in (0..values.len()).step_by(stride) {
        msg.values_mut().set(i, values.get(i).unwrap());
    }
    for i in (0..labels.len()).step_by(stride) {
        msg.labels_mut().set(i, labels.get(i).unwrap());
    }
}

#[cfg(not(test))]
fn main() {
    use std::hint::black_box;
    let args: Vec<_> = std::env::args().collect();
    let wire = std::fs::read(&args[2]).unwrap();
    let expected = std::fs::read(&args[3]).unwrap();
    let edited = std::fs::read(&args[4]).unwrap();
    let stride = args[5].parse().unwrap();
    let replacement = Batch::parse(&edited).unwrap();
    let parse = || Batch::parse(black_box(wire.as_slice())).unwrap();
    let prepare = || {
        let mut msg = parse();
        edit(&mut msg, &replacement, stride);
        msg
    };
    // Check output outside both the allocation and CPU measurements. Never
    // expose the prepared source to a read before the measured operation.
    let check = |msg: &Batch, bytes: &[u8]| {
        assert_eq!(msg.serialized_len(), bytes.len());
        assert_eq!(msg.serialize().unwrap(), bytes);
    };
    check(&parse(), &expected);
    {
        let msg = prepare();
        check(&msg, &edited);
        let copy = msg.clone();
        drop(msg);
        check(&copy, &edited);
        let second = copy.clone();
        drop(copy);
        check(&second, &edited);
    }
    #[cfg(feature = "count")]
    heap::trace(&wire, &replacement, stride);
    #[cfg(not(feature = "count"))]
    {
        let n = args[6].parse().unwrap();
        let source = prepare();
        let measure_clone = |msg: &Batch| {
            timing::measure(n, || {
                black_box(&black_box(msg).clone());
            });
        };
        match args[1].as_str() {
            "check" => (),
            "parse" => timing::measure(n, || {
                black_box(&parse());
            }),
            "edit" => timing::measure(n, || {
                black_box(&prepare());
            }),
            "clone" => measure_clone(&source),
            "reclone" => measure_clone(&source.clone()),
            _ => panic!("unknown operation"),
        }
    }
}
