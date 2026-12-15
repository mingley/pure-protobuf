// Only the two known, nonrecursive fields in the scratch consumer are eligible.
fn schema(dir: PathBuf) -> PathBuf {
    if !cfg!(feature = "observe") {
        return dir;
    }
    let mut src = fs::read_to_string(dir.join("bench.proto")).unwrap();
    src.push_str("\nmessage Link { Link next = 1; }\n");
    let tmp = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("schema");
    fs::create_dir_all(&tmp).unwrap();
    fs::write(tmp.join("bench.proto"), src).unwrap();
    tmp
}

fn main() {
    generate();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("pbrs/bench.rs");
    let mut code = fs::read_to_string(&out).unwrap();
    if cfg!(feature = "observe") {
        assert!(code.contains("::std::boxed::Box<Link>"));
    }
    if cfg!(feature = "inline") {
        // Option<Leaf> is not guaranteed to start absent when zeroed.
        assert!(!cfg!(feature = "stock") && !code.contains("zeroed_message()"));
        assert_eq!(code.matches("::std::boxed::Box<Leaf>").count(), 2);
        code = code.replace("::std::boxed::Box<Leaf>", "Leaf");
        for field in ["leaf", "r#where"] {
            code = code.replace(
                &format!(".{field}.as_deref()"),
                &format!(".{field}.as_ref()"),
            );
            code = code.replace(
                &format!(".{field}.get_or_insert_with(|| ::std::boxed::Box::new(Leaf::default())).as_mut()"),
                &format!(".{field}.get_or_insert_with(Leaf::default)"),
            );
            for var in ["v", "inner"] {
                let prefix = format!(".{field} = ::core::option::Option::Some");
                let old = format!("{prefix}(::std::boxed::Box::new({var}))");
                assert_eq!(code.matches(&old).count(), 1);
                code = code.replace(&old, &format!("{prefix}({var})"));
            }
        }
    }
    let pos = code.find("::pbrs::impl_typed_message!(Record,").unwrap();
    code.insert_str(pos, "\npub fn sizes() -> [usize; 5] { [size_of::<Leaf>(), size_of::<Branch>(), size_of::<RecordCold>(), size_of::<Record>(), size_of::<Nested>()] }\n");
    fs::write(out, code).unwrap();
}
