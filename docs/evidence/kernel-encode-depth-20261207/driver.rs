use protobuf::{CopyFrom, MergeFrom, Parse, Serialize};
use std::io::{self, BufRead};
#[allow(nonstandard_style, unused)]
mod generated;
use generated::{node, Node};

fn wrap_wire(mut wire: Vec<u8>, layers: usize) -> Vec<u8> {
    for _ in 0..layers {
        let mut length = wire.len();
        let mut parent = vec![10];
        while length >= 128 {
            parent.push((length as u8 & 127) | 128);
            length >>= 7;
        }
        parent.push(length as u8);
        parent.extend(wire);
        wire = parent;
    }
    wire
}

fn create(shape: &str, layers: usize) -> Node {
    let mut leaf = Node::new();
    match shape {
        "empty" => {}
        "scalar" => leaf.set_opaque(&b"x"[..]),
        "singular" => leaf.set_next(Node::new()),
        "repeated" => leaf.many_mut().push(Node::new()),
        "empty_repeated" => {
            let _ = leaf.many_mut();
        }
        "group" => {
            let _ = leaf.opt_mut();
        }
        "repeated_group" => leaf.grp_mut().push(node::Grp::new()),
        "empty_repeated_group" => {
            let _ = leaf.grp_mut();
        }
        "empty_map" => {
            let _ = leaf.children_mut();
        }
        "scalar_map" => {
            leaf.counts_mut().insert(1, 0);
        }
        "message_map" => {
            leaf.children_mut().insert(1, Node::new());
        }
        _ => panic!("unrecognized shape {shape}"),
    }
    for _ in 0..layers {
        let mut parent = Node::new();
        parent.set_next(leaf);
        leaf = parent;
    }
    leaf
}
fn copy_and_merge() {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    // Compare operations on live trees even when they cannot cross the wire.
    for (is_map, depths) in [(false, [99, 100, 101]), (true, [49, 50, 51])] {
        let mut src = Node::new();
        src.set_opaque(&b"leaf"[..]);
        for depth in 1..=depths[2] {
            let mut parent = Node::new();
            if is_map {
                parent.children_mut().insert(1, src);
            } else {
                parent.set_next(src);
            }
            src = parent;
            if !depths.contains(&depth) {
                continue;
            }

            let assert_leaf = |node: &Node| {
                let mut view = node.as_view();
                for _ in 0..depth {
                    view = if is_map {
                        view.children().get(1).expect("copied map value")
                    } else {
                        assert!(view.has_next());
                        view.next()
                    };
                }
                assert_eq!(view.opaque(), b"leaf");
            };
            let mut copied = Node::new();
            copied.copy_from(src.as_view());
            assert_leaf(&copied);
            assert_leaf(&src.clone());
            assert_eq!(src.serialize().is_ok(), is_map || depth < 100);

            let mut dst = Node::new();
            dst.set_opaque(&b"original"[..]);
            let merged = catch_unwind(AssertUnwindSafe(|| dst.merge_from(src.as_view())));
            let expected = if is_map { depth <= 50 } else { depth < 100 };
            assert_eq!(merged.is_ok(), expected, "map={is_map}, depth={depth}");
            assert_eq!(dst.opaque(), b"original");
            if expected {
                assert_leaf(&dst);
            } else if !is_map {
                // Encoding failed before the decoder could touch the destination.
                assert!(!dst.has_next());
            }
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--copy-merge") {
        copy_and_merge();
        return;
    }
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut cells = line.split_whitespace();
        let mode = cells.next().unwrap();
        let shape = cells.next().unwrap();
        let layers = cells.next().unwrap().parse().unwrap();
        let hex = cells.next().unwrap();
        let message = if mode == "build" {
            create(shape, layers)
        } else {
            let leaf = if hex == "-" {
                Vec::new()
            } else {
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect()
            };
            let Ok(message) = Node::parse(&wrap_wire(leaf, layers)) else {
                println!("parse-error");
                continue;
            };
            message
        };
        let result = message.serialize();
        #[cfg(feature = "size-check")]
        {
            let length = message.serialized_len();
            if let Ok(bytes) = &result {
                assert_eq!(length, bytes.len());
            } else {
                assert_eq!(length, usize::MAX);
            }
            let mut sink = vec![7];
            let appended = message.encode(&mut sink);
            assert_eq!(appended.is_ok(), result.is_ok());
            if let Ok(bytes) = &result {
                assert_eq!(&sink[1..], bytes);
            } else {
                assert_eq!(sink, [7]);
            }
        }
        match result {
            Ok(bytes) => println!("ok {}", bytes.len()),
            Err(_) => println!("encode-error"),
        }
    }
}
