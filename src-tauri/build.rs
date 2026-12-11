fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rerun-if-changed=native/ios_document_preview.m");
        let out = std::env::var("OUT_DIR").expect("Cargo build output directory");
        cc::Build::new()
            .file("native/ios_document_preview.m")
            .flag("-fobjc-arc")
            .flag("-fmodules")
            .flag(format!("-fmodules-cache-path={out}/clang-modules"))
            .compile("haven_ios_document_preview");
        println!("cargo:rustc-link-lib=framework=QuickLook");
        println!("cargo:rustc-link-lib=framework=UIKit");
    }
    tauri_build::build()
}
