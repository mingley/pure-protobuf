    let path = out.join("pbrs/codec_cases.rs");
    let mut generated = fs::read_to_string(&path).unwrap();
    for (tag, width, field) in [("10", 1, "low"), ("130, 3", 2, "high")] {
        let push = format!("self.{field}.push(inner);");
        let end1 = generated.find(&push).unwrap() + push.len();
        let start1 = generated[..end1].rfind("let mut inner = Kid::default();").unwrap();
        let end2 = generated[end1..].find(&push).unwrap() + end1 + push.len();
        let merge = &generated[start1..end1];
        assert!(generated[..end2].ends_with(merge));
        let next = format!(r#"loop {{
                {merge}
                let [{tag}, first, tail @ ..] = &data[*pos..] else {{ break; }};
                *pos += {width};
                if *first < 128 && (*first as usize) <= tail.len() {{
                    s = *pos + 1;
                    e = s + *first as usize;
                    *pos = e;
                }} else {{
                    (s, e) = ::pbrs::rt::read_len_span(data, pos)?;
                }}"#);
        generated.replace_range(start1..end2, &next);
        let start = generated[..start1].rfind("let (s, e) = ::pbrs::rt::read_len_span(data, pos)?;").unwrap();
        generated.replace_range(start..start+"let (s, e)".len(), "let (mut s, mut e)");
    }
    fs::write(path, generated).unwrap();
