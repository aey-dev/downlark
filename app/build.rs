fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint ui");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/app.ico");
        res.set("ProductName", "My Download Manager");
        res.set("FileDescription", "My Download Manager");
        res.compile().expect("windows icon resource");
    }
}
