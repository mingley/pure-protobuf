    let path = out.join("pbrs/codec_cases.rs");
    let mut generated = fs::read_to_string(&path).unwrap();
    for (tag, width, field) in [("10", 1, "low"), ("130, 3", 2, "high")] {
        let start = generated.find("let ends_here = if *first < 128 {").unwrap();
        let end = generated.find(&format!("self.{field}.reserve(capacity);")).unwrap();
        let trial = format!(r#"let after = if *first < 128 {{
                            tail.get(*first as usize..)
                        }} else {{
                            let mut end = {width};
                            ::pbrs::rt::read_len_span(look, &mut end).ok().map(|_| &look[end..])
                        }};
                        let capacity = match after {{
                            Some([{tag}, len, bytes @ ..]) if *len < 128
                                && bytes.get(*len as usize..).is_some_and(|rest| !rest.starts_with(&[{tag}]))
                                => hint.min(17),
                            Some(next) if !next.starts_with(&[{tag}]) => hint.min(14),
                            _ => hint,
                        }};
                        "#);
        generated.replace_range(start..end, &trial);
    }
    fs::write(path, generated).unwrap();
