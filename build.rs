fn main() {
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");
    // The icon Explorer and the taskbar show for uiSpot.exe.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .compile()
            .expect("Could not embed the icon");
    }
}
