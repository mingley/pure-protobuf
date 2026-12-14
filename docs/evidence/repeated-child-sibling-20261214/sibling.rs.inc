    let path = out.join("pbrs/codec_cases.rs");
    let mut generated = fs::read_to_string(&path).unwrap();
    for (tag, width, field, number) in [("10", 1, "low", 1), ("130, 3", 2, "high", 48)] {
        let start = generated.find("                    if count == 3 {").unwrap();
        let end = generated[start..].find("                    if *first >= 128 {").unwrap();
        generated.replace_range(start..start + end, "");
        let pos = generated[start..].find("                    count += 1;").unwrap() + start;
        let end = generated[pos..].find("\n            }\n").unwrap() + pos;
        let slot = width + 1;
        let trial = format!(r#"                    count += 1;
                    if count == 5 {{ break; }}
                }}
                if count == 4 {{
                    self.{field}.reserve(hint.min(14));
                }} else if count == 5 {{
                    let mut capacity = hint;
                    if !look.starts_with(&[{tag}]) {{
                        let mut skip = 0;
                        if let Ok((next, ::pbrs::rt::WIRE_LEN)) = ::pbrs::rt::decode_tag(look, &mut skip) {{
                            if next != {number} && ::pbrs::rt::read_len_span(look, &mut skip).is_ok() {{
                                capacity = hint.min(7 + (look.len() - skip) / {slot});
                            }}
                        }}
                    }}
                    self.{field}.reserve(capacity);
                }}"#);
        generated.replace_range(pos..end, &trial);
    }
    fs::write(path, generated).unwrap();
