        "reuse" | "reserve" => {
            // Check the same append and reset sequence the caller will run.
            let mut output = Vec::new();
            let sample = parse(&input);
            for _ in 0..2 {
                output.clear();
                if mode == "reserve" {
                    output.reserve(size(&sample));
                }
                encode(&sample, &mut output);
                assert_eq!(output, canonical);
            }
            let capacity = output.capacity();
            drop(sample);

            // Match "again". Each message was parsed and serialized once,
            // without reading its IDs. The caller owns one reusable vector.
            let values: Vec<_> = (0..iters + 2048).map(|_| parse(&input)).collect();
            for value in &values {
                black_box(write(black_box(value)));
            }
            let mut batch = values.iter();
            let mut next = |reserve| {
                let value = black_box(batch.next().unwrap());
                output.clear();
                if reserve {
                    output.reserve(size(value));
                }
                encode(value, &mut output);
                black_box(&output).len() as i64
            };
            if mode == "reserve" {
                run(iters, tails, || next(true));
            } else {
                run(iters, tails, || next(false));
            }
            assert!(batch.next().is_none());
            assert_eq!(output, canonical);
            assert_eq!(output.capacity(), capacity);
        }
