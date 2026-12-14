        "first" | "again" => {
            // Check two writes without asking for IDs on this message.
            let value = parse(&input);
            assert_eq!(write(&value), canonical);
            assert_eq!(write(&value), canonical);
            drop(value);

            // Both timing paths run 2,048 warmups. Walk the same number of
            // distinct messages in the same order, without timing their drop.
            let values: Vec<_> = (0..iters + 2048).map(|_| parse(&input)).collect();
            if mode == "again" {
                for value in &values {
                    black_box(write(black_box(value)));
                }
            }
            let mut batch = values.iter();
            run(iters, tails, || {
                let value = batch.next().unwrap();
                black_box(write(black_box(value))).len() as i64
            });
            assert!(batch.next().is_none());
        }
        "hot" => {
            let value = parse(&input);
            assert_eq!(write(&value), canonical);
            run(iters, tails, || {
                black_box(write(black_box(&value))).len() as i64
            });
        }
