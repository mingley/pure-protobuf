        "size" | "raw" | "reuse" => {
            // Only the public "reuse" path enforces checked encode semantics.
            // Require identical bytes and lengths before timing any phase.
            let sample = parse(&input);
            let mut output = Vec::with_capacity(canonical.len());
            assert_eq!(write(&sample), canonical);
            assert_eq!(size(&sample), canonical.len());
            raw(&sample, &mut output);
            assert_eq!(output, canonical);
            output.clear();
            encode(&sample, &mut output);
            assert_eq!(output, canonical);
            let capacity = output.capacity();
            drop(sample);

            // Match the original "again" mode. Prime one serialization per
            // distinct message without reading any fields through accessors.
            let values: Vec<_> = (0..iters + 2048).map(|_| parse(&input)).collect();
            for value in &values {
                black_box(write(black_box(value)));
            }
            let mut batch = values.iter();
            let mut next = || black_box(batch.next().unwrap());
            match mode {
                "size" => run(iters, tails, || size(next()) as i64),
                "raw" => run(iters, tails, || {
                    output.clear();
                    raw(next(), &mut output);
                    black_box(&output).len() as i64
                }),
                _ => run(iters, tails, || {
                    output.clear();
                    encode(next(), &mut output);
                    black_box(&output).len() as i64
                }),
            }
            assert!(batch.next().is_none());
            assert_eq!(output, canonical);
            assert_eq!(output.capacity(), capacity);
        }
