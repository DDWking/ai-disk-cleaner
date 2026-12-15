fn main() {
    if cfg!(windows) {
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
