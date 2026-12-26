fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        static_vcruntime::metabuild();
    }
    if target_os == "windows" {
        println!("cargo:rerun-if-changed=../app/icons/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../app/icons/app.ico");
        res.set("ProductName", "My Download Manager");
        res.set("FileDescription", "My Download Manager Native Messaging Host");
        res.set("CompanyName", "aey-dev");
        res.set("LegalCopyright", "Copyright (C) 2026 aey-dev (GPL-3.0-or-later)");
        res.set("OriginalFilename", "mdm-native-host.exe");
        res.set("InternalName", "mdm-native-host");
        res.compile().expect("native-host windows resource");
    }
}
