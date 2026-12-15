#!/usr/bin/env bash
# Compare the data left by both parsers in a single generated message type.
set -euo pipefail
tools=${1:?pass the directory created by prepare.sh}
dest=${2:?pass an absolute output directory}
mkdir -p "$dest"
# Reuse the timing probe and locked build, in scratch space only.
sed '/^args=(--locked/,$d' "$tools/build.sh" > "$dest/build.sh"
cp "$tools/probe.rs" "$dest/probe.rs"
bash "$dest/build.sh" "$dest"
app="$CARGO_TARGET_DIR/record-probe"
git show 3dfc7e0456eaaac98cc921b0c5cf880d91c28858:src/generated/field_mask.rs > "$dest/mask.rs"
python3 -B - "$app" "$dest/mask.rs" <<'PY'
import sys
from pathlib import Path
app = Path(sys.argv[1])
# FieldMask.paths and Strings.values are both checked string field 1.
mask = Path(sys.argv[2]).read_text()
start = mask.index("let (mut s, mut e) = ::pbrs::rt::read_len_span")
end = mask.index("\n                        }\n                        _ => self", start)
old = mask[start:end].replace("self.paths", "self.values")
assert "while let [10," in old and old.count("self.values") == 2
call = "::pbrs::rt::LazyStr::merge_run(&mut self.values, wire, data, pos, 10)?"
body = ("if crate::OLD.load(::std::sync::atomic::Ordering::Relaxed) {"
        + old + "} else { " + call + " }")
p = app / "build.rs"
s = p.read_text().rstrip()
assert s.endswith("}")
p.write_text(s[:-1] + '''
    let path = out.join("pbrs/bench.rs");
    let generated = fs::read_to_string(&path).unwrap();
    let call = r#"''' + call + '''"#;
    assert_eq!(generated.matches(call).count(), 1);
    fs::write(path, generated.replace(call, r#"''' + body + '''"#)).unwrap();
}
''')
p = app / "src/main.rs"
s = p.read_text()
hook = '        "pbrs" => true,'
assert s.count(hook) == 1
p.write_text(s.replace(hook, hook + '''
        "base" => { OLD.store(true, std::sync::atomic::Ordering::Relaxed); true },''')
    + '\nstatic OLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);\n')
PY
cargo build --locked --release --manifest-path "$app/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$dest/time"
"$dest/time" "$SX_GRPC_DIR/codec/data" check
