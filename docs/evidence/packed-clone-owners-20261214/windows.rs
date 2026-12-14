        // Additional cases for the generated exercise in packed-lifetime.
        "output" | "twice" | "edit" | "get" => {
            black_box(read(&msg));
            let source = black_box(&msg);
            return run(iters, tails, || {
                let mut copy = black_box(source.clone());
                match mode {
                    "get" => return read(&copy),
                    "edit" => edit(&mut copy),
                    "twice" => drop(black_box(encode(&copy))),
                    _ => {}
                }
                black_box(encode(&copy)).len() as i64
            });
        }
