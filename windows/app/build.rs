//! Nama dan ikon `MicStudio.exe` di Windows (Explorer, Task Manager, Search):
//! "MicStudio", bukan nama berkas. Hanya untuk target Windows.

fn main() {
    println!("cargo:rerun-if-changed=../ui/assets/micstudio.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../ui/assets/micstudio.ico")
            .set("ProductName", "MicStudio")
            .set("FileDescription", "MicStudio")
            .set("CompanyName", "IkanAsinn Apps");
        res.compile().expect("resource Windows MicStudio");
    }
}
