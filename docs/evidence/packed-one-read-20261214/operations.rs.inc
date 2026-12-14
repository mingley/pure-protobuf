        "cached" => {
            let value = parse(&input);
            black_box(sum(&value));
            run(iters, tails, || sum(black_box(&value)));
        }
        "readsend" | "readedit" => run(iters, tails, || {
            let mut value = parse(black_box(&input));
            black_box(sum(black_box(&value)));
            if mode == "readedit" {
                push(black_box(&mut value));
            }
            black_box(write(black_box(&value))).len() as i64
        }),
