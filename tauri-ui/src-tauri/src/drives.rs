use serde::Serialize;

/// 单块固定盘的桥接返回结构（serde 序列化为 camelCase 供前端 JS 使用）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    /// 盘符字母，如 "C"
    pub key: String,
    /// 盘符带冒号，如 "C:"
    pub letter: String,
    /// 根路径，如 "C:\\"
    pub root: String,
    /// 卷标（GetVolumeInformationW）；卷标为空时回退为类型名
    pub label: String,
    /// 类型名（固定盘）
    pub kind: String,
    /// 卷总字节数（lpTotalNumberOfBytes）
    pub total_bytes: u64,
    /// 卷总剩余字节数（lpTotalNumberOfFreeBytes）
    pub free_bytes: u64,
    /// 当前用户可用剩余字节数（lpFreeBytesAvailableToCaller）
    pub available_bytes: u64,
    /// 卷身份标识（GetVolumeInformationW 返回的 32 位卷序列号十六进制表示，仅用于切盘换卷缓存失效校验，不含路径导出面）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_serial: Option<String>,
}

/// 将 Win32 32 位卷序列号格式化为 8 位大写十六进制标识；0 视为不可用并返回 None。
pub(crate) fn format_volume_serial(serial: u32) -> Option<String> {
    if serial == 0 {
        None
    } else {
        Some(format!("{serial:08X}"))
    }
}

#[cfg(windows)]
pub fn list_fixed_drives() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    // Win32 DRIVE_FIXED = 3（DRIVE_REMOVABLE=2、DRIVE_REMOTE=4 均排除，只返回固定盘）
    const DRIVE_FIXED: u32 = 3;

    // SAFETY: GetLogicalDrives 无参数，返回进程位掩码，无内存所有权问题。
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Vec::new();
    }

    let mut drives = Vec::new();
    for bit in 0u32..26 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let ch = (b'A' + bit as u8) as char;
        let root_w = [ch as u16, b':' as u16, b'\\' as u16, 0u16];

        // SAFETY: root_w 为以 NUL 结尾的有效盘根路径。
        let drive_type = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if drive_type != DRIVE_FIXED {
            continue;
        }

        let mut label_buf = [0u16; 261];
        let mut raw_serial: u32 = 0;
        // SAFETY: root_w 有效；label_buf 与 raw_serial 在调用期间有效；其余可选输出传空指针与 0。
        let vol_ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                label_buf.as_mut_ptr(),
                label_buf.len() as u32,
                &mut raw_serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        let volume_label = if vol_ok != 0 {
            let len = label_buf.iter().position(|&c| c == 0).unwrap_or(label_buf.len());
            String::from_utf16_lossy(&label_buf[..len]).trim().to_string()
        } else {
            String::new()
        };
        let volume_serial = if vol_ok != 0 {
            format_volume_serial(raw_serial)
        } else {
            None
        };

        let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: root_w 有效且三个 u64 输出参数均在本栈帧内有效。与 rust-ui/src/ui/overview.rs 调用口径一致。
        let space_ok =
            unsafe { GetDiskFreeSpaceExW(root_w.as_ptr(), &mut available, &mut total, &mut free) };
        if space_ok == 0 || total == 0 {
            continue;
        }

        let kind = String::from("固定盘");
        let label = if volume_label.is_empty() {
            kind.clone()
        } else {
            volume_label
        };
        let key = ch.to_string();
        drives.push(DriveInfo {
            letter: format!("{key}:"),
            root: format!("{key}:\\"),
            key,
            label,
            kind,
            total_bytes: total,
            free_bytes: free.min(total),
            available_bytes: available,
            volume_serial,
        });
    }
    drives
}

#[cfg(not(windows))]
pub fn list_fixed_drives() -> Vec<DriveInfo> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_volume_serial_handles_zero_and_padding() {
        assert_eq!(format_volume_serial(0), None);
        assert_eq!(format_volume_serial(0x00A1_B2C3), Some("00A1B2C3".to_string()));
        assert_eq!(format_volume_serial(0xFFFF_FFFF), Some("FFFFFFFF".to_string()));
    }

    #[test]
    fn drive_info_serializes_volume_serial_camel_case_without_extra_paths() {
        let with_serial = DriveInfo {
            key: "D".to_string(),
            letter: "D:".to_string(),
            root: "D:\\".to_string(),
            label: "数据盘".to_string(),
            kind: "固定盘".to_string(),
            total_bytes: 1_000_000,
            free_bytes: 400_000,
            available_bytes: 400_000,
            volume_serial: format_volume_serial(0x1A2B_3C4D),
        };
        let v = serde_json::to_value(&with_serial).expect("serialize DriveInfo with serial");
        assert_eq!(v["volumeSerial"].as_str(), Some("1A2B3C4D"));
        let obj = v.as_object().expect("DriveInfo must be JSON object");
        assert_eq!(obj.len(), 9);

        let without_serial = DriveInfo {
            volume_serial: None,
            ..with_serial
        };
        let v2 = serde_json::to_value(&without_serial).expect("serialize DriveInfo without serial");
        assert!(v2.get("volumeSerial").is_none());
        assert_eq!(v2.as_object().expect("object").len(), 8);
    }

    #[cfg(windows)]
    #[test]
    fn list_fixed_drives_emits_valid_volume_serial_format() {
        let drives = list_fixed_drives();
        assert!(!drives.is_empty(), "expected at least one fixed drive on Windows");
        for d in &drives {
            if let Some(serial) = &d.volume_serial {
                assert_eq!(serial.len(), 8, "volumeSerial must be 8 uppercase hex chars");
                assert!(serial.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
            }
        }
    }
}
