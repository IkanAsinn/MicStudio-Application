//! Kompilasi berkas `.slint` hanya bila targetnya Windows (juga saat
//! cross-check dari Linux); di target lain crate ini hanya berisi model
//! tampilan portabel (D43).

fn main() {
    println!("cargo:rerun-if-changed=ui");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
        slint_build::compile_with_config("ui/app.slint", config).expect("kompilasi ui/app.slint");
    }
}
