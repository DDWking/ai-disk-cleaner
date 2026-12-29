mod ai_analysis;
pub mod ai_config;
mod browse;
mod drives;
mod evidence;
mod recycle;
mod scan;
use evidence::analysis;

use ai_config::{
    AiConfigInput, AiConfigPublic, AiConnectionTestResult, AppInfo, AI_CONFIG_CHANGED_EVENT,
};
use drives::DriveInfo;
use scan::{ScanManager, ScanStartAck};
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State};

/// 启动小 Logo 可见/点击区域尺寸（逻辑像素）：完整包住居中 Logo、下方字幕与停止按钮，无裁切。
pub const SPLASH_WINDOW_WIDTH: f64 = 380.0;
pub const SPLASH_WINDOW_HEIGHT: f64 = 420.0;
/// 展开后的默认主窗尺寸（1280×800 的 3/4，保持 16:10 构图比例）。
pub const DEFAULT_WINDOW_WIDTH: f64 = 960.0;
pub const DEFAULT_WINDOW_HEIGHT: f64 = 600.0;
/// 展开后的主窗最小尺寸下限（16:10）。
pub const DEFAULT_MIN_WINDOW_WIDTH: f64 = 720.0;
pub const DEFAULT_MIN_WINDOW_HEIGHT: f64 = 450.0;
/// 默认暖白陶瓷外缘底色（#f3f0e8），与 html/body/canvas 外缘一致。
const DEFAULT_HOME_BG: (u8, u8, u8, u8) = (243, 240, 232, 255);

#[derive(Debug, Clone, Copy, PartialEq)]
struct CachedWorkArea {
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale_factor: f64,
}

/// 返回本机固定盘列表（盘符、卷标/类型名、总字节、剩余字节）。
/// 真实 Win32 枚举（GetLogicalDrives + GetDriveTypeW + GetVolumeInformationW + GetDiskFreeSpaceExW），无硬编码。
#[tauri::command]
fn list_drives() -> Vec<DriveInfo> {
    drives::list_fixed_drives()
}

/// 异步调用正式版 `dashao_huo::scan::browse` 扫描指定目录（缺省当前主固定盘根），
/// 通过 scan-progress / scan-complete / scan-enhanced / scan-cancelled / scan-error 事件推送结果。
#[tauri::command]
fn start_scan(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    path: Option<String>,
) -> Result<ScanStartAck, String> {
    scan::spawn_scan(app, manager.inner().clone(), path)
}

/// 停止当前正在运行的扫描任务；已完成的直接子项会随 scan-cancelled 事件返回，不冒充完整结果。
#[tauri::command]
fn stop_scan(manager: State<'_, ScanManager>) -> bool {
    manager.stop()
}

/// 读取本机持久化的 AI 配置（脱敏视图，绝不向前端回传明文密钥）。
#[tauri::command]
fn get_ai_config(app: AppHandle) -> Result<AiConfigPublic, String> {
    let cfg = ai_config::load_ai_config(&app)?;
    Ok(cfg.to_public())
}

/// 保存 AI 配置到 Tauri app config 目录下的 `ai-config.json`，并推送 `ai-config-changed` 事件同步全部界面入口。
#[tauri::command]
fn set_ai_config(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    input: AiConfigInput,
) -> Result<AiConfigPublic, String> {
    let dir = ai_config::config_dir(&app)?;
    let saved = ai_config::update_config_in_dir(&dir, &input)?;
    manager.invalidate_preview();
    let public = saved.to_public();
    let _ = app.emit(AI_CONFIG_CHANGED_EVENT, &public);
    Ok(public)
}

/// 向配置的 OpenAI 兼容端点发一次最小探测请求验证密钥与模型连通性（单次结果返回，无轮询）。
#[tauri::command]
async fn test_ai_connection(
    app: AppHandle,
    input: AiConfigInput,
) -> Result<AiConnectionTestResult, String> {
    let existing = ai_config::load_ai_config(&app).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        ai_config::test_connection_blocking(&existing, &input)
    })
    .await
    .map_err(|_| "连接测试任务异常中止，请重试".to_owned())
}

/// 返回应用名称、Cargo 版本号与扫描方式信息（供关于页展示）。
#[tauri::command]
fn get_app_info() -> AppInfo {
    ai_config::app_info()
}

/// 计算指定逻辑尺寸在显示器工作区内的居中物理坐标与尺寸。
fn compute_centered_physical_rect(
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale_factor: f64,
    logical_w: f64,
    logical_h: f64,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let sf = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let pw = (logical_w * sf).round().max(1.0) as u32;
    let ph = (logical_h * sf).round().max(1.0) as u32;
    let px = work_x + (work_w as i32 - pw as i32) / 2;
    let py = work_y + (work_h as i32 - ph as i32) / 2;
    (PhysicalPosition::new(px, py), PhysicalSize::new(pw, ph))
}

fn query_monitor_work_area(win: &tauri::WebviewWindow) -> Option<CachedWorkArea> {
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())?;
    let wa = monitor.work_area();
    let sf = monitor.scale_factor();
    Some(CachedWorkArea {
        work_x: wa.position.x,
        work_y: wa.position.y,
        work_w: wa.size.width,
        work_h: wa.size.height,
        scale_factor: if sf.is_finite() && sf > 0.0 { sf } else { 1.0 },
    })
}

// Keep the client area at the home size, even during a slow scan. The input region is
// independent of the WebView bounds: removing it never resizes the swap chain.
fn home_rect(area: CachedWorkArea) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let fit = ((area.work_w as f64 / area.scale_factor - 32.0) / DEFAULT_WINDOW_WIDTH)
        .min((area.work_h as f64 / area.scale_factor - 32.0) / DEFAULT_WINDOW_HEIGHT)
        .clamp(DEFAULT_MIN_WINDOW_WIDTH / DEFAULT_WINDOW_WIDTH, 1.0);
    compute_centered_physical_rect(
        area.work_x,
        area.work_y,
        area.work_w,
        area.work_h,
        area.scale_factor,
        (DEFAULT_WINDOW_WIDTH * fit).floor(),
        (DEFAULT_WINDOW_HEIGHT * fit).floor(),
    )
}

#[cfg(windows)]
fn splash_region(win: &tauri::WebviewWindow, clip: bool) -> tauri::Result<()> {
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
    let hwnd = win.hwnd()?.0 as _;
    let region = if clip {
        let size = win.inner_size()?;
        let (pos, extent) = compute_centered_physical_rect(
            0,
            0,
            size.width,
            size.height,
            win.scale_factor()?,
            SPLASH_WINDOW_WIDTH,
            SPLASH_WINDOW_HEIGHT,
        );
        unsafe {
            CreateRectRgn(
                pos.x,
                pos.y,
                pos.x + extent.width as i32,
                pos.y + extent.height as i32,
            )
        }
    } else {
        std::ptr::null_mut()
    };
    // Windows takes ownership only on success. On failure the transparent window is still usable.
    if unsafe { SetWindowRgn(hwnd, region, 1) } == 0 {
        let err = std::io::Error::last_os_error();
        if !region.is_null() {
            unsafe {
                DeleteObject(region);
            }
        }
        return Err(err.into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn splash_region(_win: &tauri::WebviewWindow, _clip: bool) -> tauri::Result<()> {
    Ok(())
}

/// 在单次 Win32 `SetWindowPos` 内原子同步设置窗口物理位置与尺寸，避免 `setPosition` + `setSize`
/// 拆分为两次独立消息导致左上角先跳、右下角后跟的斜向微抖与中心漂移。
#[cfg(target_os = "windows")]
fn apply_atomic_window_rect(
    win: &tauri::WebviewWindow,
    pos: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    };

    if let Ok(hwnd) = win.hwnd() {
        let ok = unsafe {
            SetWindowPos(
                hwnd.0 as HWND,
                std::ptr::null_mut(),
                pos.x,
                pos.y,
                size.width as i32,
                size.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        };
        if ok != 0 {
            return;
        }
    }
    let _ = win.set_size(size);
    let _ = win.set_position(pos);
}

#[cfg(not(target_os = "windows"))]
fn apply_atomic_window_rect(
    win: &tauri::WebviewWindow,
    pos: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) {
    let _ = win.set_size(size);
    let _ = win.set_position(pos);
}

#[tauri::command]
fn reveal_startup(win: tauri::WebviewWindow) -> Result<(), String> {
    splash_region(&win, false).map_err(|e| e.to_string())
}

// Tao's Windows shadow flag changes WM_NCCALCSIZE, shrinking the client and moving
// the WebView. Extend the native frame by one pixel instead, without changing its bounds.
#[cfg(windows)]
fn enable_home_shadow(win: &tauri::WebviewWindow) -> tauri::Result<()> {
    use windows_sys::Win32::{
        Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
            DWMWA_COLOR_NONE,
        },
        UI::Controls::MARGINS,
    };
    let margin = MARGINS {
        cxLeftWidth: 1,
        cxRightWidth: 1,
        cyTopHeight: 1,
        cyBottomHeight: 1,
    };
    let border = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            win.hwnd()?.0 as _,
            DWMWA_BORDER_COLOR as u32,
            (&border as *const u32).cast(),
            4,
        );
    }
    let hr = unsafe { DwmExtendFrameIntoClientArea(win.hwnd()?.0 as _, &margin) };
    if hr < 0 {
        win.set_shadow(true)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn enable_home_shadow(win: &tauri::WebviewWindow) -> tauri::Result<()> {
    win.set_shadow(true)
}

fn restore_home_chrome(win: &tauri::WebviewWindow) -> tauri::Result<()> {
    // Also release the clip if the WebView missed its reveal IPC.
    let _ = splash_region(win, false);
    let (r, g, b, a) = DEFAULT_HOME_BG;
    win.set_background_color(Some(tauri::window::Color(r, g, b, a)))?;
    win.set_min_size(Some(LogicalSize::new(
        DEFAULT_MIN_WINDOW_WIDTH,
        DEFAULT_MIN_WINDOW_HEIGHT,
    )))?;
    win.set_resizable(true)?;
    enable_home_shadow(win)
}

#[tauri::command]
fn finalize_home_window(win: tauri::WebviewWindow) -> Result<(), String> {
    win.run_on_main_thread({
        let win = win.clone();
        move || {
            if let Err(err) = restore_home_chrome(&win) {
                eprintln!("Failed to restore home window: {err}");
            }
        }
    })
    .map_err(|e| e.to_string())
}

fn prepare_startup_splash_window(win: &tauri::WebviewWindow) -> tauri::Result<()> {
    win.set_resizable(false)?;
    if let Some(area) = query_monitor_work_area(win) {
        let (pos, size) = home_rect(area);
        apply_atomic_window_rect(win, pos, size);
    }
    splash_region(win, true)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(ScanManager::default())
        .manage(browse::BrowseCache::default())
        .manage(recycle::RecyclePreviewCoordinator::default())
        .setup(move |app| {
            if let Some(win) = app.get_webview_window("main") {
                if let Err(err) = prepare_startup_splash_window(&win) {
                    eprintln!("Startup window setup failed: {err}");
                }
                // 前端首帧透明 Logo 绘制完成后会主动调用 win.show()；此处保留兜底，避免极端加载慢时窗口永久隐藏
                let win_fallback = win.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(650));
                    if !win_fallback.is_visible().unwrap_or(true) {
                        let _ = win_fallback.show();
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_drives,
            start_scan,
            stop_scan,
            scan::get_scan_evidence_status,
            browse::browse_directory,
            browse::detail::browse_detail,
            recycle::recycle_preview,
            reveal_startup,
            finalize_home_window,
            get_ai_config,
            set_ai_config,
            test_ai_connection,
            evidence::ai_prepare,
            analysis::ai_start,
            analysis::ai_pause,
            analysis::ai_resume,
            analysis::ai_cancel,
            analysis::ai_retry_failed,
            analysis::ai_abandon_failed,
            analysis::ai_reidentify,
            analysis::ai_snapshot,
            analysis::ai_items,
            analysis::ai_ask,
            analysis::ai_plan,
            analysis::ai_clear_checkpoints,
            ai_analysis::ai_analyze,
            get_app_info
        ])
        .run(tauri::generate_context!())
        .expect("error while running dashao-huo tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_window_config_is_three_quarters_scale() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("valid tauri.conf.json");
        let win = &conf["app"]["windows"][0];
        assert_eq!(win["width"].as_u64(), Some(DEFAULT_WINDOW_WIDTH as u64));
        assert_eq!(win["height"].as_u64(), Some(DEFAULT_WINDOW_HEIGHT as u64));
        assert_eq!(
            win["minWidth"].as_u64(),
            Some(DEFAULT_MIN_WINDOW_WIDTH as u64)
        );
        assert_eq!(
            win["minHeight"].as_u64(),
            Some(DEFAULT_MIN_WINDOW_HEIGHT as u64)
        );
        assert_eq!(win["center"].as_bool(), Some(true));
        assert_eq!(win["transparent"].as_bool(), Some(true));
        assert_eq!(win["shadow"].as_bool(), Some(false));
        assert!(win.get("backgroundColor").is_none());
    }

    #[test]
    fn centered_physical_rect_preserves_monitor_work_area_center() {
        let (pos, size) = compute_centered_physical_rect(
            0,
            0,
            1920,
            1040,
            1.25,
            SPLASH_WINDOW_WIDTH,
            SPLASH_WINDOW_HEIGHT,
        );
        assert_eq!(size.width, 475);
        assert_eq!(size.height, 525);
        assert_eq!(pos.x, (1920 - 475) / 2);
        assert_eq!(pos.y, (1040 - 525) / 2);
    }

    #[test]
    fn home_client_fits_small_and_offset_monitors() {
        for (w, h, dpi, expected) in [
            (1920, 1140, 1.25, (1200, 750)),
            (1920, 1080, 1.5, (1440, 900)),
            (1024, 720, 1.25, (984, 615)),
            (800, 480, 1.25, (900, 563)),
        ] {
            let (pos, size) = home_rect(CachedWorkArea {
                work_x: -w,
                work_y: 17,
                work_w: w as u32,
                work_h: h,
                scale_factor: dpi,
            });
            assert_eq!((size.width, size.height), expected);
            assert!((pos.x * 2 + size.width as i32 + w).abs() <= 1);
            assert!((pos.y * 2 + size.height as i32 - 34 - h as i32).abs() <= 1);
        }
    }

    #[test]
    fn ai_abandon_failed_command_is_registered_in_manifest_and_capabilities() {
        let cap: serde_json::Value = serde_json::from_str(include_str!(
            "../capabilities/default.json"
        ))
        .expect("valid default capability");
        let perms = cap["permissions"].as_array().expect("permissions array");
        assert!(perms
            .iter()
            .any(|p| p.as_str() == Some("allow-ai-abandon-failed")));
        let build_rs = include_str!("../build.rs");
        assert!(build_rs.contains("\"ai_abandon_failed\""));
    }

    #[test]
    fn browse_directory_command_is_registered_in_manifest_and_capabilities() {
        let cap: serde_json::Value = serde_json::from_str(include_str!(
            "../capabilities/default.json"
        ))
        .expect("valid default capability");
        let perms = cap["permissions"].as_array().expect("permissions array");
        assert!(perms
            .iter()
            .any(|p| p.as_str() == Some("allow-browse-directory")));
        let build_rs = include_str!("../build.rs");
        assert!(build_rs.contains("\"browse_directory\""));
        assert!(perms.iter().any(|p| p.as_str() == Some("allow-browse-detail")));
        assert!(build_rs.contains("\"browse_detail\""));
    }

    #[test]
    fn recycle_preview_command_is_minimal_readonly_in_manifest_and_capabilities() {
        let cap: serde_json::Value = serde_json::from_str(include_str!(
            "../capabilities/default.json"
        ))
        .expect("valid default capability");
        let perms = cap["permissions"].as_array().expect("permissions array");
        let perm_strs: Vec<&str> = perms.iter().filter_map(|p| p.as_str()).collect();
        let recycle_perms: Vec<&str> = perm_strs
            .iter()
            .copied()
            .filter(|p| p.contains("recycle"))
            .collect();
        assert_eq!(
            recycle_perms,
            vec!["allow-recycle-preview"],
            "capabilities must only grant allow-recycle-preview as the single recycle permission"
        );
        for forbidden in ["restore", "delete", "empty", "fs:", "shell:"] {
            assert!(
                !perm_strs.iter().any(|p| p.contains(forbidden)),
                "capabilities must not grant forbidden permission containing {forbidden}"
            );
        }

        let build_rs = include_str!("../build.rs");
        assert!(build_rs.contains("\"recycle_preview\""));
        for forbidden in ["recycle_restore", "recycle_delete", "recycle_empty"] {
            assert!(
                !build_rs.contains(forbidden),
                "build.rs must not register forbidden command {forbidden}"
            );
        }
    }
}
