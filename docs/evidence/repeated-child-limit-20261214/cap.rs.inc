    let path = out.join("pbrs/codec_cases.rs");
    let generated = fs::read_to_string(&path).unwrap();
    let baseline = "let capacity = if ends_here { hint.min(14) } else { hint };";
    assert_eq!(generated.matches(baseline).count(), 2);
    let trial = "let capacity = if ends_here { hint.min(14) } else { hint.min(128) };";
    fs::write(path, generated.replace(baseline, trial)).unwrap();
