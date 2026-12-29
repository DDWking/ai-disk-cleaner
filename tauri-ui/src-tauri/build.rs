use std::env;
use std::path::PathBuf;
use tauri_build::{AppManifest, Attributes, WindowsAttributes};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    let windows_attributes = if target_os == "windows" && target_env == "msvc" {
        // tauri-build 的 `WindowsAttributes::app_manifest` 通过 `compile_for_everything()` 将同一份
        // RT_MANIFEST 链接进所有目标（含 `cargo test --lib` 测试二进制），会导致非提权 shell 下
        // `cargo test --lib` 报 ERROR_ELEVATION_REQUIRED (740)。
        // 在 MSVC 下关闭 tauri-build 默认 RT_MANIFEST（保留其 ICON + VERSIONINFO 资源），
        // 再通过 `cargo:rustc-link-arg-bins` 为正式产物 bin（debug/release exe）嵌入
        // `src-tauri/app.manifest`（含 Common-Controls v6 + requireAdministrator），
        // 使 `cargo test --lib` 保持非提权可运行，而 `dashao-huo-tauri.exe` 强制管理员启动。
        let manifest_dir =
            PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
        let app_manifest_path = manifest_dir.join("app.manifest");
        assert!(
            app_manifest_path.is_file(),
            "missing Windows application manifest at {}",
            app_manifest_path.display()
        );
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            app_manifest_path.display()
        );
        let example_manifest = manifest_dir
            .join("examples")
            .join("common-controls-v6.manifest");
        if example_manifest.is_file() {
            println!("cargo:rerun-if-changed=examples/common-controls-v6.manifest");
            println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-examples=/MANIFESTINPUT:{}",
                example_manifest.display()
            );
        }

        WindowsAttributes::new_without_app_manifest()
    } else {
        // 非 MSVC 目标（如 MinGW）沿用 tauri-build 标准清单嵌入路径
        WindowsAttributes::new().app_manifest(include_str!("app.manifest"))
    };

    // 为应用自定义命令显式启用权限清单（自动生成 allow-*），使 capabilities/default.json 可以按最小权限显式放行。
    tauri_build::try_build(
        Attributes::new()
            .app_manifest(AppManifest::new().commands(&[
                "list_drives",
                "start_scan",
                "stop_scan",
                "get_scan_evidence_status",
                "browse_directory",
                "browse_detail",
                "recycle_preview",
                "reveal_startup",
                "finalize_home_window",
                "get_ai_config",
                "set_ai_config",
                "test_ai_connection",
                "ai_prepare",
                "ai_start",
                "ai_pause",
                "ai_resume",
                "ai_cancel",
                "ai_retry_failed",
                "ai_abandon_failed",
                "ai_reidentify",
                "ai_snapshot",
                "ai_items",
                "ai_ask",
                "ai_plan",
                "ai_clear_checkpoints",
                "ai_analyze",
                "get_app_info",
            ]))
            .windows_attributes(windows_attributes),
    )
    .expect("failed to run tauri-build");
}
