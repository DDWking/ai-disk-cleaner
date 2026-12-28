use crate::{
    ai_config::{load_ai_config, post_chat, resolve_chat_completions_url, AiConfig},
    drives::{list_fixed_drives, DriveInfo},
    scan::{CategoryTotal, ScanCompletePayload, ScanManager},
};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

const TIMEOUT: Duration = Duration::from_secs(30);
const STALE: &str = "扫描已切换，原分析已失效，请在新扫描完成后重试";
const SYSTEM: &str = "你是中文磁盘空间分析助手。仅根据聚合扫描摘要，用简短中文纯文本分段说明主要占用、检查顺序和注意事项。分类百分比按扫描到的字节合计计算，可能与卷已用量不同。跳过项表示统计可能不完整。不要推测文件名、路径或可释放容量，不要建议直接删除系统文件或个人数据，提醒用户先核对。";

// 只缓存分析所需的聚合量，不保留路径、卷标、子项或诊断文本。
#[derive(Clone)]
pub(crate) struct ScanEvidence {
    drive: Option<String>,
    categories: Vec<CategoryTotal>,
    visited: u64,
    skipped: u64,
    source: &'static str,
}

impl From<&ScanCompletePayload> for ScanEvidence {
    fn from(scan: &ScanCompletePayload) -> Self {
        let root = scan.root.strip_prefix(r"\\?\").unwrap_or(&scan.root);
        let drive = root
            .get(..2)
            .filter(|s| s.as_bytes()[0].is_ascii_alphabetic() && s.ends_with(':'))
            .map(str::to_ascii_uppercase);
        Self {
            drive,
            categories: scan.categories.clone(),
            visited: scan.visited,
            skipped: scan.skipped,
            source: scan.source,
        }
    }
}

fn request_body(model: &str, scan: &ScanEvidence, drives: &[DriveInfo]) -> Value {
    let volume = drives
        .iter()
        .find(|d| Some(&d.letter) == scan.drive.as_ref());
    let measured: f64 = scan.categories.iter().map(|c| c.bytes as f64).sum();
    let categories: Vec<_> = scan
        .categories
        .iter()
        .map(|c| {
            let percent = if measured == 0.0 {
                0.0
            } else {
                (c.bytes as f64 * 10000.0 / measured).round() / 100.0
            };
            json!({"name":c.label, "bytes":c.bytes, "percent":percent})
        })
        .collect();
    let summary = json!({
        "totalBytes":volume.map(|d| d.total_bytes),
        "usedBytes":volume.map(|d| d.total_bytes.saturating_sub(d.free_bytes)),
        "categories":categories, "visited":scan.visited, "skipped":scan.skipped,
        "source":scan.source,
    });
    json!({"model":model.trim(), "stream":false, "messages":[
        {"role":"system", "content":SYSTEM}, {"role":"user", "content":summary.to_string()}
    ]})
}

fn parse_response(value: &Value, key: &str) -> Result<String, String> {
    let text = value["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if text.is_empty() {
        return Err("服务商没有返回分析正文，请检查模型是否支持对话，或稍后重试".to_owned());
    }
    if !key.is_empty() && text.contains(key) {
        return Err("服务商响应含敏感信息，已拦截，请检查 API 地址".to_owned());
    }
    Ok(text.to_owned())
}

fn analyze(
    config: &AiConfig,
    scan: &ScanEvidence,
    drives: &[DriveInfo],
    waiting: impl FnOnce(),
) -> Result<String, String> {
    if !config.is_configured() {
        return Err("请先填写并保存 API 密钥、模型和接口地址".to_owned());
    }
    let key = config.api_key.trim();
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("API 密钥包含空格或无效字符，请检查后重试".to_owned());
    }
    let url = resolve_chat_completions_url(&config.provider, &config.base_url)?;
    if config.model.contains(key) || url.as_str().contains(key) {
        return Err("请勿在模型名称或 API 地址中填写密钥".to_owned());
    }
    let body = request_body(&config.model, scan, drives);
    waiting();
    let (_, value) = post_chat(&url, key, &body, TIMEOUT).map_err(|(_, message)| message)?;
    parse_response(&value, key)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    scan_id: u64,
    request_id: u64,
    phase: &'static str,
}

#[tauri::command]
pub(crate) async fn ai_analyze(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    scan_id: u64,
    request_id: u64,
) -> Result<String, String> {
    let scan = manager.begin_analysis(scan_id)?;
    let progress = |phase: &'static str| {
        if manager.analysis_current(scan_id) {
            let _ = app.emit(
                "ai-analysis-progress",
                Progress {
                    scan_id,
                    request_id,
                    phase,
                },
            );
        }
    };
    progress("sending");
    let worker = app.clone();
    let active = manager.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let config =
            load_ai_config(&worker).map_err(|_| "无法读取 AI 配置，请重新保存".to_owned())?;
        let drives = list_fixed_drives();
        if !active.analysis_current(scan_id) {
            return Err(STALE.to_owned());
        }
        analyze(&config, &scan, &drives, || {
            let _ = worker.emit(
                "ai-analysis-progress",
                Progress {
                    scan_id,
                    request_id,
                    phase: "waiting",
                },
            );
        })
    })
    .await
    .unwrap_or_else(|_| Err("分析任务中断，请重试".to_owned()));
    manager.finish_analysis(scan_id);
    if !manager.analysis_current(scan_id) {
        return Err(STALE.to_owned());
    }
    progress(if result.is_ok() { "complete" } else { "error" });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Bucket;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn sample() -> ScanEvidence {
        ScanEvidence {
            drive: Some("D:".into()),
            visited: 15,
            skipped: 2,
            source: "目录扫描",
            categories: Bucket::ALL
                .iter()
                .map(|b| CategoryTotal {
                    id: b.id(),
                    label: b.label(),
                    bytes: [30, 20, 40, 10, 0][b.index()],
                })
                .collect(),
        }
    }

    #[test]
    fn chat_sends_only_summary_and_reads_real_content() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = AiConfig {
            provider: "custom".into(),
            saved: true,
            model: "local-model".into(),
            api_key: "local-probe-only".into(),
            base_url: format!("http://{}/v1", server.local_addr().unwrap()),
            ..AiConfig::default()
        };
        let capture = std::thread::spawn(move || {
            let (mut conn, _) = server.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&conn);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line.to_lowercase());
            }
            let size = headers
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut bytes = vec![0; size];
            reader.read_exact(&mut bytes).unwrap();
            let body = r#"{"choices":[{"message":{"content":"  主要占用\n\n请先核对。  "}}]}"#;
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            (headers, String::from_utf8(bytes).unwrap())
        });
        let drives = [DriveInfo {
            key: "D".into(),
            letter: "D:".into(),
            root: "D:\\private".into(),
            label: "private-label".into(),
            kind: "固定盘".into(),
            total_bytes: 1000,
            free_bytes: 400,
            available_bytes: 350,
            volume_serial: None,
        }];
        let result = analyze(&config, &sample(), &drives, || {});
        let (headers, body) = capture.join().unwrap();
        assert_eq!(result.unwrap(), "主要占用\n\n请先核对。");
        assert!(headers.starts_with("post /v1/chat/completions "));
        assert!(headers.contains("authorization: bearer local-probe-only\r\n"));
        assert!(!body.contains(&config.api_key) && !body.contains("private"));
        let wire: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(wire["model"], "local-model");
        assert_eq!(wire["stream"], false);
        let msgs = &wire["messages"];
        assert_eq!(msgs.as_array().unwrap().len(), 2);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[1]["role"], "user");
        let payload: Value = serde_json::from_str(msgs[1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(payload.as_object().unwrap().len(), 6);
        assert!(!body.contains("D:") && payload.get("elapsedMs").is_none());
        assert_eq!(payload["totalBytes"], 1000);
        assert_eq!(payload["usedBytes"], 600);
        assert_eq!(payload["categories"].as_array().unwrap().len(), 5);
        assert_eq!(payload["categories"][0]["percent"], 30.0);
        assert_eq!(payload["visited"], 15);
        assert_eq!(payload["skipped"], 2);
    }

    #[test]
    fn empty_or_sensitive_replies_are_not_published() {
        for response in [
            json!({}),
            json!({"choices":[{"message":{"content":"  "}}]}),
            json!({"choices":[{"message":{"content":"echo: mock-credential"}}]}),
        ] {
            let error = parse_response(&response, "mock-credential").unwrap_err();
            assert!(!error.contains("mock-credential"));
        }
        assert!(analyze(&AiConfig::default(), &sample(), &[], || panic!(
            "must not send"
        ))
        .unwrap_err()
        .contains("请先"));
    }

    #[test]
    fn errors_are_actionable_without_provider_body() {
        for (code, expected) in [
            (401, "鉴权失败"),
            (404, "模型不存在"),
            (429, "频繁"),
            (503, "服务端"),
            (504, "超时"),
        ] {
            assert!(crate::ai_config::map_http_status_message(code).contains(expected));
        }
    }
}
