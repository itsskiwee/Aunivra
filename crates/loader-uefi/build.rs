fn main() {
    // Keep release PE headers and debug identifiers independent of build paths.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("uefi") {
        println!("cargo:rustc-link-arg=/timestamp:0");
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            println!("cargo:rustc-link-arg=/debug:none");
        }
    }
}
