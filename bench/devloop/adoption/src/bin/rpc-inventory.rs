//! Qualify every RPC specimen before registering or measuring transport work.
use pbrs_adoption_corpus::{
    rpc::{Inputs, map_default_report},
    workloads::{CELLS, Codec, Operation},
};
use serde_json::{Value, json};

const USAGE: &str = "Usage: rpc-inventory [--map-defaults]\n\
    With no arguments, qualify the 64 current RPC fixtures.\n\
    --map-defaults  Compare original and current maps and show single-entry hex.";

fn inventory() -> Value {
    CELLS
        .iter()
        .filter(|c| matches!(c.codec, Codec::Prost) && matches!(c.operation, Operation::ReadAll))
        .map(|c| {
            let name = c.id.strip_prefix("codec.adoption.prost.").unwrap();
            json!({
                "specimen": name.strip_suffix(".read_all").unwrap(),
                "qualification": Inputs::prepare(c.specimen).report(),
            })
        })
        .collect()
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let report = match args.as_slice() {
        [] => inventory(),
        [flag] if flag == "--map-defaults" => map_default_report(),
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            return;
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
