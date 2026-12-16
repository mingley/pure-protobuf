//! Check the public qualification command against both frozen workloads.
use serde_json::{Value, json};
use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rpc-inventory"))
        .args(args)
        .output()
        .unwrap()
}

fn diagnostic() -> Value {
    let output = run(&["--map-defaults"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn ordinary_inventory_is_unchanged_and_unknown_modes_fail() {
    let output = run(&[]);
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        include_bytes!("../evidence/rpc-inventory-equal-wire.json")
    );
    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--map-defaults"));
    for args in [&["--map-default"][..], &["--map-defaults", "extra"]] {
        let error = run(args);
        assert_eq!(error.status.code(), Some(2));
        assert!(error.stdout.is_empty());
        assert!(String::from_utf8_lossy(&error.stderr).contains("--map-defaults"));
    }
}

#[test]
fn distinct_map_workloads_reproduce_both_inventories() {
    let report = diagnostic();
    let maps = report["fixtures"].as_array().unwrap();
    assert_eq!(maps.len(), 3);
    for (name, saved) in [
        ("original", include_str!("../evidence/rpc-inventory.json")),
        (
            "current",
            include_str!("../evidence/rpc-inventory-equal-wire.json"),
        ),
    ] {
        let inventory: Vec<Value> = serde_json::from_str(saved).unwrap();
        for (row, n) in maps.iter().zip([8, 64, 512]) {
            let id = format!("maps.n{n}");
            assert_eq!(row["specimen"], id);
            let entry = inventory.iter().find(|i| i["specimen"] == id).unwrap();
            assert_eq!(row[name], entry["qualification"], "{name} {id}");
            assert_eq!(row[name]["equal_wire_work"], name == "current");
            assert_ne!(
                row["original"]["request_read_checksum"],
                row["current"]["request_read_checksum"]
            );
        }
    }
}

#[test]
fn selected_defaults_and_empty_outer_entries_remain_distinguishable() {
    // Each probe has exactly one entry. Hash-map order cannot affect its bytes.
    let report = diagnostic();
    assert_eq!(
        report["wire_hex"],
        json!({
            "zero_value": {"prost":"0a030a016b", "pbrs":"0a050a016b1000"},
            "zero_key": {"prost":"1a0412021001", "pbrs":"1a06080012021001"},
            "default_entry": {"prost":"0a00", "pbrs":"0a040a001000"},
            "empty_message": {"prost":"1a020801", "pbrs":"1a0408011200"},
            "empty_typed_value": {"prost":"12030a016b", "pbrs":"12050a016b1200"},
            "explicit_false": {"prost":"12070a016b12020800", "pbrs":"12070a016b12020800"}
        })
    );
}

#[test]
fn protoc_reads_both_encodings_and_writes_the_native_entry() {
    use std::io::Write;
    use std::process::Stdio;

    // Reuse the descriptor set from the standalone consumer's build. This
    // also works with a source-built protoc without an installed include tree.
    let bytes = |hex: &str| {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>()
    };
    let protoc = |mode: &str, input: &[u8]| {
        let mut child = Command::new(std::env::var_os("PROTOC").unwrap_or_else(|| "protoc".into()))
            .arg(concat!(
                "--descriptor_set_in=",
                env!("OUT_DIR"),
                "/native-core.fds"
            ))
            .arg(format!("--{mode}=adoption.MapHeavy"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success() && !result.stdout.is_empty());
        result.stdout
    };
    let report = diagnostic();
    for (name, pair) in report["wire_hex"].as_object().unwrap() {
        let native = bytes(pair["pbrs"].as_str().unwrap());
        let prost = bytes(pair["prost"].as_str().unwrap());
        let text = protoc("decode", &prost);
        assert_eq!(text, protoc("decode", &native), "{name}");
        // One entry removes ordering ambiguity. Start from Prost's wire so
        // protoc has to reconstruct any omitted key or value itself.
        assert_eq!(protoc("encode", &text), native, "{name}");
    }
}
