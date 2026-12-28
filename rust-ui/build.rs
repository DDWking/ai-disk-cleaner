fn main() {
    if cfg!(windows) {
        println!("cargo:rerun-if-env-changed=DASHAOHUO_SKIP_WINRES");
        // 作为 lib 依赖被 tauri-ui 等宿主链接时，由宿主 .cargo/config.toml 设置 DASHAOHUO_SKIP_WINRES=1
        // 跳过 winres，避免与 tauri-build 的 VERSION 资源冲突（CVT1100）；GPUI 自身构建未设该变量，照常嵌入图标与版本信息。
        if std::env::var("DASHAOHUO_SKIP_WINRES")
            .ok()
            .is_some_and(|v| !v.is_empty() && v != "0")
        {
            return;
        }
        let icon = "../src/AiDiskCleaner/Assets/app.ico";
        println!("cargo:rerun-if-changed={icon}");
        println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");
        let mut resource = winres::WindowsResource::new();
        if let Some(fxc) = std::env::var_os("GPUI_FXC_PATH")
            && let Some(dir) = std::path::Path::new(&fxc).parent()
            && dir.join("rc.exe").is_file()
        {
            resource.set_toolkit_path(&dir.to_string_lossy());
        }
        resource
            .set_icon(icon)
            .set("ProductName", "大扫货")
            .set("FileDescription", "大扫货")
            .compile()
            .expect("Windows SDK resource compiler");
    }
}
