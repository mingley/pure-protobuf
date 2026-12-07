"""Instrument the existing shape fixtures in a separate allocation-only binary."""
from pathlib import Path


METER = """
pub fn count(operations: impl FnOnce()) -> (u64, u64, u64) {
    for counter in [&REQ, &BYTES, &FREES] {
        counter.store(0, Relaxed);
    }
    ON.store(true, Relaxed);
    operations();
    ON.store(false, Relaxed);
    (REQ.load(Relaxed), BYTES.load(Relaxed), FREES.load(Relaxed))
}
"""
BATCHES = """
    println!("stage,peer,iterations,requests,requested_bytes,frees");
    for iterations in [256, 512] {
        for fixture in &controls {
            for unpooled in [false, true] {
                let stage = if unpooled { format!("unpooled-{}", fixture.name) } else { fixture.name.to_owned() };
                for (name, native) in [("native", true), ("peer", false)] {
                    let run = || {
                        if !native {
                            black_box(Peer::decode(fixture.peer.clone(), black_box(fixture.wire.as_slice())).unwrap());
                        } else if unpooled {
                            black_box(DynamicMessage::parse_with(fixture.desc.clone(), black_box(&fixture.wire)).unwrap());
                        } else {
                            black_box(DynamicMessage::parse_with_pool(fixture.desc.clone(), Some(pool.clone()), black_box(&fixture.wire)).unwrap());
                        }
                    };
                    for _ in 0..128 { run(); }
                    let (requests, bytes, frees) = meter::count(|| {
                        for _ in 0..iterations { run(); }
                    });
                    println!("{stage},{name},{iterations},{requests},{bytes},{frees}");
                }
            }
        }
    }
}
"""


def create(sources, probe):
    fixtures = (sources / "shapes.rs").read_text()
    before_timing, timing = fixtures.split('    let native = args[2] == "native";', maxsplit=1)
    assert "let iterations = 15000;" in timing
    meter = (probe / "src/alloc_counts.rs").read_text().split("pub fn measure(")[0]
    meter = meter.removeprefix("use super::{Inputs, CASES};\n")
    program = "#![allow(unused_imports, dead_code)]\n" + before_timing + BATCHES + "\nmod meter {\n" + meter + METER + "}\n"
    (probe / "examples/shape_alloc.rs").write_text(program)


if __name__ == "__main__":
    import sys
    create(Path(__file__).resolve().parent / "sources", Path(sys.argv[1]))
