from pathlib import Path
import sys
p=Path(sys.argv[1])
s=p.read_text()
for old,new in [
 ("fn verify<A: Child + Clone, B: Child>", "fn verify<A: Child + Clone, B: Child + Clone>"),
 ("        let copy = a.clone();\n        assert_eq!(a.write(), buf);", """        let copy = a.clone();
        let peer_copy = b.clone();
        assert_eq!(a.write(), buf);"""),
 ("        assert_eq!(a.read(), b.read());\n        a.edit();", """        assert_eq!(a.read(), b.read());
        let warm = a.clone();
        let peer_warm = b.clone();
        a.edit();"""),
 ("        assert_eq!(copy.write(), buf);\n        drop(copy);", """        assert_eq!(copy.read(), peer_copy.read());
        assert_eq!(warm.read(), peer_warm.read());
        assert_eq!(warm.write(), buf);
        assert_eq!(copy.write(), buf);
        drop(copy);"""),
 ("fn measure<T: Child>", "fn measure<T: Child + Clone>"),
 ('if !matches!(op, "cached" | "forward" | "edit")', 'if !matches!(op, "cached" | "forward" | "edit" | "clone" | "warm" | "clone-read")'),
 ('        "cached" => sample(','''        "clone" => sample(n, 1, parse, |m| drop(black_box(T::clone(m)))),
        "warm" => sample(n, 1, || {
            let m = parse();
            black_box(m.read());
            m
        }, |m| drop(black_box(T::clone(m)))),
        "clone-read" => sample(n, 1, || (), |_| {
            let m = black_box(parse());
            let copy = black_box(T::clone(&m));
            drop(m);
            black_box(copy.read());
        }),
        "cached" => sample(''')]:
    assert s.count(old)==1,old
    s=s.replace(old,new)
p.write_text(s)
