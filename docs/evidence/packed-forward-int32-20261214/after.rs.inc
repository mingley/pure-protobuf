        "thenread" | "thenedit" => {
            let mut value = parse(&input);
            assert_eq!(write(&value), canonical);
            assert_eq!(sum(&value), expected.iter().copied().map(i64::from).sum::<i64>());
            push(&mut value);
            assert_eq!(write(&value), edited);
            drop(value);

            run(iters, tails, || {
                let mut value = parse(black_box(&input));
                black_box(write(black_box(&value)));
                if mode == "thenread" {
                    sum(black_box(&value))
                } else {
                    push(black_box(&mut value));
                    black_box(write(black_box(&value))).len() as i64
                }
            })
        }
