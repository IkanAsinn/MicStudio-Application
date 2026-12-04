//! Kompilasi berkas `.slint` hanya bila targetnya Windows (juga saat
//! cross-check dari Linux); di target lain crate ini hanya berisi model
//! tampilan portabel (D43).

fn main() {
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=assets/micstudio.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
        slint_build::compile_with_config("ui/app.slint", config).expect("kompilasi ui/app.slint");

        // Logo di Explorer, taskbar, dan Alt+Tab (dibuat oleh assets/render_icon.py).
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/micstudio.ico")
            .set("ProductName", "MicStudio")
            .set("FileDescription", "MicStudio")
            .set("CompanyName", "IkanAsinn Apps");
        res.compile().expect("resource ikon Windows");
    }
}
