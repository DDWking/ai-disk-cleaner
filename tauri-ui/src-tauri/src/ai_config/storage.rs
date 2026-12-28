//! V2 seals provider, account, endpoint and key together. Only the envelope is written.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

// B a408a05 rust-ui/src/ai_config.rs:479–543, separate Tauri entropy namespace.
#[cfg(windows)]
pub(crate) fn crypt(bytes: &[u8], protect: bool, domain: &[u8]) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    fn blob(data: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
        Some(CRYPT_INTEGER_BLOB {
            cbData: data.len().try_into().ok()?,
            pbData: data.as_ptr().cast_mut(),
        })
    }
    let input = blob(bytes)?;
    let entropy = blob(domain)?;
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI reads both input buffers synchronously and allocates the result
    // with LocalAlloc. Never permit interactive prompts or machine scope.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                windows_sys::core::w!("DashaoHuo Tauri config"),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = buffer.to_vec();
        if !protect {
            for byte in buffer {
                std::ptr::write_volatile(byte, 0);
            }
        }
        LocalFree(output.pbData.cast());
        (!result.is_empty()).then_some(result)
    }
}

#[cfg(not(windows))]
pub(crate) fn crypt(_: &[u8], _: bool, _: &[u8]) -> Option<Vec<u8>> {
    None
}

fn dpapi(bytes: &[u8], protect: bool) -> Option<Vec<u8>> {
    crypt(bytes, protect, b"DashaoHuo.Tauri.Config.v2")
}

const INVALID: &str = "AI 配置文件格式异常，原文件已保留";
const SEALED: &str = "无法用当前 Windows 用户解密 AI 配置，原文件已保留";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    protected: String,
}

fn unseal(bytes: &[u8]) -> Result<AiConfig, String> {
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if envelope.version != 2 {
        return Err(INVALID.into());
    }
    let cipher = STANDARD.decode(envelope.protected).map_err(|_| SEALED)?;
    let plain = dpapi(&cipher, false).ok_or(SEALED)?;
    serde_json::from_slice(&plain).map_err(|_| INVALID.into())
}

pub(super) fn load(dir: &Path, migrate: bool) -> Result<AiConfig, String> {
    let bytes = match fs::read(dir.join(CONFIG_FILE_NAME)) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(AiConfig::default()),
        Err(_) => return Err("读取本机 AI 配置文件失败，请检查读写权限".into()),
    };
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    #[derive(Deserialize)]
    struct Header {
        #[serde(default)]
        version: u32,
    }
    let header: Header = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if header.version >= 2 {
        return unseal(bytes);
    }
    let mut cfg: AiConfig = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let provider = cfg.normalized_provider();
    if !cfg.provider.trim().eq_ignore_ascii_case(provider) {
        return Err(INVALID.into());
    }
    cfg.version = 1;
    cfg.provider = provider.to_owned();
    cfg.model = cfg.model.trim().to_owned();
    cfg.api_key = cfg.api_key.trim().to_owned();
    cfg.base_url = cfg.effective_base_url();
    if migrate {
        save(dir, &cfg)?;
    }
    Ok(cfg)
}

pub(super) fn save(dir: &Path, cfg: &AiConfig) -> Result<(), String> {
    let plain = serde_json::to_vec(cfg).map_err(|_| INVALID)?;
    let cipher = dpapi(&plain, true).ok_or("Windows 无法加密 AI 配置，未保存更改")?;
    let payload = serde_json::to_vec(&Envelope {
        version: 2,
        protected: STANDARD.encode(cipher),
    })
    .map_err(|_| INVALID)?;
    replace(dir, &payload, cfg)
}

fn replace(dir: &Path, payload: &[u8], expected: &AiConfig) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|_| "无法创建本机配置目录")?;
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        "{CONFIG_FILE_NAME}.{}.{seq}.tmp",
        std::process::id()
    ));
    let mut file = fs::File::create_new(&temp).map_err(|_| "无法创建配置临时文件")?;
    let result = (|| {
        file.write_all(payload)
            .and_then(|_| file.sync_all())
            .map_err(|_| "写入本机 AI 配置文件失败")?;
        drop(file);
        let stored = fs::read(&temp).map_err(|_| "回读 AI 配置失败")?;
        if &unseal(&stored)? != expected {
            return Err("AI 配置回读校验失败".to_owned());
        }
        // Same directory: atomic rename or failure. Never delete the original first.
        fs::rename(&temp, dir.join(CONFIG_FILE_NAME))
            .map_err(|_| "替换本机 AI 配置文件失败".to_owned())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
