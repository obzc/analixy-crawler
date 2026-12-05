// Embeds the icon and version information into the Windows .exe.
fn main() {
    println!("cargo:rerun-if-changed=packaging/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icon.ico")
            .set("ProductName", "Analixy Crawler")
            .set("FileDescription", "Analixy Crawler");
        res.compile()
            .expect("Windows resources could not be compiled");
    }
}
