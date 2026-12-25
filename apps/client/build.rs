//! On Windows the program carries the app's icon (as resource 1): Explorer
//! shows it, and the video window takes it (`windows/icon.rs`).

fn main() {
    const ICON: &str = "../desktop/icons/icon.ico";
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon_with_id(ICON, "1")
            .set("ProductName", "Fernsicht")
            .set("FileDescription", "Fernsicht")
            .compile()
            .expect("the program's icon");
    }
}
