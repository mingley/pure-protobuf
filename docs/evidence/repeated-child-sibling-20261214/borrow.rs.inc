    let path = out.join("pbrs/codec_cases.rs");
    let mut generated = fs::read_to_string(&path).unwrap();
    for field in ["low", "high"] {
        let end = format!("self.{field}.push(inner);");
        let first = generated.find(&end).unwrap() + end.len();
        let second = first + generated[first..].find(&end).unwrap();
        generated.replace_range(second..second + end.len(), "children.push(inner);");
        generated.insert_str(first, &format!("\n            let mut children = self.{field}.as_mut();"));
    }
    fs::write(path, generated).unwrap();
