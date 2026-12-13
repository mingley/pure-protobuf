use pbrs::ClearAndParse;
use prost::Message;
use std::io::Read;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/cases.rs"));
}

fn main() {
    let mut stream = Vec::new();
    std::io::stdin().read_to_end(&mut stream).unwrap();
    let mut rows = stream.as_slice();
    while let Some((&size, data)) = rows.split_first() {
        let (wire, next) = data.split_at(usize::from(size));
        rows = next;
        let mut a = native::Id::new();
        a.set_id(42);
        let mut b = peer::Id { id: 42 };
        let native = a.merge_from_bytes(wire).ok().map(|_| a.id());
        let prost = b.merge(wire).ok().map(|_| b.id);
        println!("{}", serde_json::to_string(&(native, prost)).unwrap());
    }
}
