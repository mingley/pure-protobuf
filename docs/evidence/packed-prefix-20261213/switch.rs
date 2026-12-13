        "readnine" | "readsix" | "readlarge" => input(&case[4..], width),
        "readfront" | "readback" => {
            let mut message = input("nine", 128);
            message.ids.extend(input("six", 128).ids);
            if case == "readback" {
                message.ids.rotate_left(128);
            }
            assert_eq!(message.encoded_len(), 3 + 128 * (9 + 6));
            message
        }
