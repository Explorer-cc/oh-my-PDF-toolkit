fn main() {
    println!("cargo:rustc-check-cfg=cfg(embedded_engines)");
    let profile = std::env::var("PROFILE").unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && (profile == "release" || std::env::var_os("CARGO_FEATURE_EMBED_ENGINES").is_some())
    {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        // OUT_DIR is <target>/<profile>/build/<crate>/out, including custom targets.
        let root = out.ancestors().nth(3).unwrap();
        println!("cargo:rerun-if-changed=scripts/embed_engines.py");
        println!("cargo:rerun-if-changed=LICENSE");
        for name in ["engine", "renderer", "ghostscript"] {
            println!("cargo:rerun-if-changed={}", root.join(name).display());
        }
        let status = std::process::Command::new("python")
            .arg("scripts/embed_engines.py")
            .arg(root)
            .arg(&out)
            .status()
            .expect("需要 Python 3.9 或更高版本才能打包 Windows 内嵌引擎");
        assert!(
            status.success(),
            "请先按 README 准备三个对应构建目录的 PDF 引擎"
        );
        println!("cargo:rustc-cfg=embedded_engines");
    }

    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new()
            .with_style("fluent-light".into())
            .with_debug_info(std::env::var_os("CARGO_FEATURE_UI_TESTS").is_some())
            .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles),
    )
    .expect("failed to compile the desktop UI");

    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    embed_resource::compile("assets/app.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("failed to embed the executable icon");
}
