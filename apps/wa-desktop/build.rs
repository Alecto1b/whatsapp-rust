fn main() {
    println!("cargo:rustc-check-cfg=cfg(wa_media_window_debug)");
    // Even --release --all-features (including release debug info) must not
    // advertise or compile the screenshot-only launch path.
    if std::env::var("PROFILE").as_deref() == Ok("debug")
        && std::env::var_os("CARGO_FEATURE_QA_MEDIA_WINDOW").is_some()
    {
        println!("cargo:rustc-cfg=wa_media_window_debug");
    }
}
