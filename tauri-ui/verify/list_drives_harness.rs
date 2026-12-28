// 独立验收小工具：直接复用 src-tauri/src/drives.rs 的 list_fixed_drives()，
// 绕开尚未编译完的 Tauri GUI，单独验证 Win32 枚举逻辑真实可编译且返回真实磁盘字节。
#[path = "../src-tauri/src/drives.rs"]
mod drives;

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn main() {
    let list = drives::list_fixed_drives();
    println!("[");
    for (i, d) in list.iter().enumerate() {
        let comma = if i + 1 < list.len() { "," } else { "" };
        println!(
            "  {{\"key\":\"{}\",\"letter\":\"{}\",\"root\":\"{}\",\"label\":\"{}\",\"kind\":\"{}\",\"totalBytes\":{},\"freeBytes\":{},\"availableBytes\":{}}}{}",
            esc(&d.key),
            esc(&d.letter),
            esc(&d.root),
            esc(&d.label),
            esc(&d.kind),
            d.total_bytes,
            d.free_bytes,
            d.available_bytes,
            comma
        );
    }
    println!("]");
}
