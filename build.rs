fn main() {
    // Of the system it is built for, not of the one it is built on.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Tests need the manifest too, or their windows are scaled.
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let macros = [
        format!("VERSION=\"{version}\""),
        format!("VERSION_NUMBERS={numbers},0"),
    ];
    embed_resource::compile_for_everything("assets/app.rc", &macros)
        .manifest_required()
        .unwrap();
}
