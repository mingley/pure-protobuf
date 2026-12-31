//! Generates the same schema with both generators and the same options.
use std::env;
use std::error::Error;
use std::path::PathBuf;

const PROTOS: &[&str] = &["proto/acme/orders/v1/orders.proto", "proto/plain.proto"];

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(env::var("OUT_DIR")?);
    for defaults in [false, true] {
        let prost_dir = out.join(if defaults { "prost_defaults" } else { "prost" });
        let pbrs_dir = out.join(if defaults { "pbrs_defaults" } else { "pbrs" });
        std::fs::create_dir_all(&prost_dir)?;
        std::fs::create_dir_all(&pbrs_dir)?;
        tonic_prost_build::configure()
            .out_dir(&prost_dir)
            .generate_default_stubs(defaults)
            .use_arc_self(defaults)
            .trait_attribute("OrderService", "#[doc(alias = \"orders\")]")
            .server_mod_attribute("acme.orders.v1", "#[allow(clippy::needless_doctest_main)]")
            .client_mod_attribute("acme.orders.v1", "#[allow(clippy::needless_doctest_main)]")
            .client_attribute("acme.orders.v1.OrderService", "#[doc(alias = \"orders\")]")
            .compile_protos(PROTOS, &["proto"])?;
        pbrs::codegen::Config::new()
            .tonic_prost_layout(true)
            .out_dir(&pbrs_dir)
            .generate_default_stubs(defaults)
            .use_arc_self(defaults)
            .trait_attribute("OrderService", "#[doc(alias = \"orders\")]")
            .server_mod_attribute("acme.orders.v1", "#[allow(clippy::needless_doctest_main)]")
            .client_mod_attribute("acme.orders.v1", "#[allow(clippy::needless_doctest_main)]")
            .client_attribute("acme.orders.v1.OrderService", "#[doc(alias = \"orders\")]")
            .compile_protos(PROTOS, &["proto"])?;
    }
    Ok(())
}
