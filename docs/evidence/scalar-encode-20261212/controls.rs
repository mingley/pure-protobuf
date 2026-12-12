        "name" => {
            let r = r::Name { name: "x".repeat(len as usize) };
            let wire = r.encode_to_vec();
            let m = p::Name::parse(&wire).unwrap();
            assert_eq!(m.serialize().unwrap(), wire);
            assert_eq!(m.serialized_len(), r.encoded_len());
            pair!(black_box(&m).serialize().unwrap(), black_box(&r).encode_to_vec());
        }
        "map" => {
            // One entry has deterministic ordering in both implementations.
            let r = r::Headers {
                h: [("k".to_string(), "x".repeat(len as usize))].into_iter().collect(),
            };
            let wire = r.encode_to_vec();
            let m = p::Headers::parse(&wire).unwrap();
            assert_eq!(m.serialize().unwrap(), wire);
            assert_eq!(m.serialized_len(), r.encoded_len());
            pair!(black_box(&m).serialize().unwrap(), black_box(&r).encode_to_vec());
        }
