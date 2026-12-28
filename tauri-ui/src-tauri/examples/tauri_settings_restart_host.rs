//! 非提权集成验证宿主：直接调用正式库入口 `dashao_huo_tauri_lib::run()`，
//! 供非管理员 shell 实测 Tauri WebView2 双进程重启配置持久化与 IPC 链路（正式 exe 仍保持原清单不变）。
fn main() {
    dashao_huo_tauri_lib::run();
}
