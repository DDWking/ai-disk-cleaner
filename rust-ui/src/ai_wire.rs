//! Non-streaming classification and connectivity probes. Run on a worker thread.
use crate::ai_config::{Config, Protocol};
use crate::tr;
use serde_json::{Value, json};
use std::{io::Read, sync::LazyLock, time::Duration};
use url::{Host, Url};

static CLIENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(60))
        .build()
});
const MAX_BYTES: u64 = 1024 * 1024;
mod catalog;
pub use catalog::models;

pub struct Reply {
    pub issue: Option<&'static str>,
    pub text: String,
    pub input: u64,
    pub output: u64,
}

pub fn complete(config: &Config, system: &str, prompt: &str) -> Result<Reply, String> {
    send(config, Task::Classify(system, prompt))
}

pub fn probe(config: &Config) -> Result<Reply, String> {
    send(config, Task::Probe)
}

pub fn validate(config: &Config) -> Result<(), String> {
    request(
        config.protocol,
        &config.endpoint,
        &config.model,
        &config.api_key,
        Task::Probe,
    )
    .map(|_| ())
}

#[derive(Clone, Copy)]
enum Task<'a> {
    Classify(&'a str, &'a str),
    Probe,
}

fn base_url(base: &str) -> Result<Url, String> {
    let base = base.trim();
    if base.contains('\\') || base.chars().any(char::is_control) {
        return Err(tr!("请检查接口地址。").into());
    }
    let url = Url::parse(base).map_err(|_| tr!("请填写完整的接口地址。"))?;
    let local = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => name == "localhost",
        None => return Err(tr!("接口地址缺少主机名。").into()),
    };
    if !(url.scheme() == "https" || url.scheme() == "http" && local) {
        return Err(tr!("远程接口必须使用 HTTPS，HTTP 仅限本机。").into());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(tr!("接口地址不能包含账号、密码、查询参数或片段。").into());
    }
    Ok(url)
}

fn endpoint(base: &str, protocol: Protocol, model: &str) -> Result<Url, String> {
    let mut url = base_url(base)?;
    let path = url.path().trim_end_matches('/');
    let lower = path.to_ascii_lowercase();
    let suffix = match protocol {
        Protocol::Chat => "/chat/completions",
        Protocol::Responses => "/responses",
        Protocol::Anthropic if lower.ends_with("/v1") || lower.ends_with("/messages") => {
            "/messages"
        }
        Protocol::Anthropic => "/v1/messages",
        Protocol::Gemini => {
            if lower.ends_with(":generatecontent") || lower.ends_with(":streamgeneratecontent") {
                let (prefix, _) = path.rsplit_once(':').unwrap();
                url.set_path(&format!("{prefix}:generateContent"));
            } else {
                let prefix = if lower.ends_with("/v1beta") || lower.ends_with("/v1") {
                    ""
                } else {
                    "/v1beta"
                };
                url.set_path(&format!("{path}{prefix}/models"));
                let name = model.strip_prefix("models/").unwrap_or(model);
                url.path_segments_mut()
                    .map_err(|_| tr!("请检查 Gemini 接口地址。"))?
                    .push(&format!("{name}:generateContent"));
            }
            return Ok(url);
        }
    };
    let suffix = if lower.ends_with(suffix) { "" } else { suffix };
    url.set_path(&format!("{path}{suffix}"));
    Ok(url)
}

fn authenticated(
    method: &str,
    url: &Url,
    protocol: Protocol,
    key: &str,
) -> Result<ureq::Request, String> {
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(tr!("密钥包含空格或无效字符。").into());
    }
    let mut req = CLIENT
        .request_url(method, url)
        .set("Accept", "application/json");
    if protocol == Protocol::Anthropic {
        req = req.set("anthropic-version", "2023-06-01");
    }
    if !key.is_empty() {
        req = match protocol {
            Protocol::Chat | Protocol::Responses => {
                req.set("Authorization", &format!("Bearer {key}"))
            }
            Protocol::Anthropic => req.set("x-api-key", key),
            Protocol::Gemini => req.set("x-goog-api-key", key),
        };
    }
    Ok(req)
}

fn request(
    protocol: Protocol,
    base: &str,
    model: &str,
    key: &str,
    task: Task<'_>,
) -> Result<(ureq::Request, Value), String> {
    let model = model.trim();
    let key = key.trim();
    if model.is_empty() || model.chars().any(char::is_control) {
        return Err(tr!("请填写模型名称。").into());
    }
    let url = endpoint(base, protocol, model)?;
    let flash_classification = url.host_str() == Some("api.deepseek.com")
        && model.eq_ignore_ascii_case("deepseek-flash")
        && matches!(task, Task::Classify(..));
    let mut req =
        authenticated("POST", &url, protocol, key)?.set("Content-Type", "application/json");
    let (system, prompt, cap) = match task {
        Task::Classify(system, prompt) => (system, prompt, 4096),
        Task::Probe => {
            req = req.timeout(Duration::from_secs(15));
            ("你是连通性测试。只回复两个字：可以", "在吗", 64)
        }
    };
    let body = match protocol {
        Protocol::Chat => {
            let mut body = json!({"model":model,"stream":false,"messages":[
                {"role":"system","content":system},{"role":"user","content":prompt}
            ]});
            if flash_classification {
                body["thinking"] = json!({"type":"disabled"});
            }
            let name = model.to_ascii_lowercase();
            let reasoning = ["o1", "o3", "o4", "gpt-5"]
                .iter()
                .any(|prefix| name.starts_with(prefix));
            body[if reasoning {
                "max_completion_tokens"
            } else {
                "max_tokens"
            }] = json!(cap);
            body
        }
        Protocol::Responses => json!({
            "model":model,"store":false,"stream":false,"instructions":system,
            "input":[{"role":"user","content":[{"type":"input_text","text":prompt}]}],
            "max_output_tokens":cap
        }),
        Protocol::Anthropic => {
            json!({"model":model,"stream":false,"system":system,"max_tokens":cap,
                "messages":[{"role":"user","content":prompt}]})
        }
        Protocol::Gemini => json!({
            "systemInstruction":{"parts":[{"text":system}]},
            "contents":[{"role":"user","parts":[{"text":prompt}]}],
            "generationConfig":{"maxOutputTokens":cap}
        }),
    };
    Ok((req, body))
}

fn send(config: &Config, task: Task<'_>) -> Result<Reply, String> {
    let (req, body) = request(
        config.protocol,
        &config.endpoint,
        &config.model,
        &config.api_key,
        task,
    )?;
    let classification = matches!(task, Task::Classify(..));
    if classification {
        config.meter.sent();
    }
    let response = checked(req.send_bytes(body.to_string().as_bytes()))?;
    let reply = decode(response.into_reader(), config.protocol, !classification)?;
    if classification {
        config.meter.received();
    }
    Ok(reply)
}

fn checked(result: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, String> {
    // Never display transport errors, headers, or server error bodies: each can echo private data.
    match result {
        Ok(response) if (200..300).contains(&response.status()) => Ok(response),
        Ok(response) => Err(status_error(response.status())),
        Err(ureq::Error::Status(code, _)) => Err(status_error(code)),
        Err(ureq::Error::Transport(_)) => {
            Err(tr!("无法连接 AI 服务，请检查接口地址、网络和证书。").into())
        }
    }
}

fn status_error(code: u16) -> String {
    let reason = match code {
        300..=399 => tr!("服务要求跳转，请直接填写最终接口地址"),
        401 | 403 => tr!("请检查密钥和模型访问权限"),
        404 => tr!("请检查接口路径、模型和协议"),
        408 | 504 => tr!("请求超时，请稍后重试"),
        429 => tr!("请求过于频繁或额度不足"),
        500..=599 => tr!("服务暂时不可用，请稍后重试"),
        _ => tr!("请求失败，请检查接口和模型设置"),
    };
    tr!("{}（HTTP {}）", reason, code)
}

fn decode(reader: impl Read, protocol: Protocol, probe: bool) -> Result<Reply, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| tr!("读取 AI 响应失败或超时。"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr!("AI 返回的内容过大。").into());
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| tr!("响应格式异常，请检查接口与协议是否匹配。"))?;
    if !value["error"].is_null() {
        return Err(tr!("AI 服务返回错误，请检查服务配置和额度。").into());
    }
    let mut text = String::new();
    let mut thought = false;
    let usage = &value["usage"];
    let count = |field: &str| usage[field].as_u64().unwrap_or_default();
    let (input, output) = match protocol {
        Protocol::Chat => {
            let msg = &value["choices"][0]["message"];
            if let Some(s) = msg["content"].as_str() {
                text.push_str(s);
            } else {
                for part in items(&msg["content"]) {
                    if part["type"] == "text" {
                        text.push_str(string(&part["text"]));
                    }
                }
            }
            thought = !string(&msg["reasoning_content"]).trim().is_empty()
                || !string(&msg["reasoning"]).trim().is_empty();
            let read = |primary: &str, alias: &str| match count(primary) {
                0 => count(alias),
                n => n,
            };
            (
                read("prompt_tokens", "input_tokens"),
                read("completion_tokens", "output_tokens"),
            )
        }
        Protocol::Responses => {
            for item in items(&value["output"]) {
                if item["type"] == "message" {
                    for part in items(&item["content"]) {
                        if part["type"] == "output_text" || part["type"] == "text" {
                            text.push_str(string(&part["text"]));
                        }
                    }
                } else if item["type"] == "reasoning" {
                    thought |= items(&item["summary"])
                        .iter()
                        .any(|s| !string(&s["text"]).trim().is_empty());
                }
            }
            if text.is_empty() {
                text.push_str(string(&value["output_text"]));
            }
            (count("input_tokens"), count("output_tokens"))
        }
        Protocol::Anthropic => {
            for part in items(&value["content"]) {
                if part["type"] == "text" {
                    text.push_str(string(&part["text"]));
                } else if part["type"] == "thinking" {
                    thought |= !string(&part["thinking"]).trim().is_empty();
                }
            }
            let input = count("input_tokens")
                .saturating_add(count("cache_read_input_tokens"))
                .saturating_add(count("cache_creation_input_tokens"));
            (input, count("output_tokens"))
        }
        Protocol::Gemini => {
            for part in items(&value["candidates"][0]["content"]["parts"]) {
                let s = string(&part["text"]);
                if part["thought"] == true {
                    thought |= !s.trim().is_empty();
                } else {
                    text.push_str(s);
                }
            }
            let usage = &value["usageMetadata"];
            (
                usage["promptTokenCount"].as_u64().unwrap_or_default(),
                usage["candidatesTokenCount"].as_u64().unwrap_or_default(),
            )
        }
    };
    // Usage is still billable when generation finishes before the answer.
    let truncated = match protocol {
        Protocol::Chat => value["choices"][0]["finish_reason"] == "length",
        Protocol::Anthropic => value["stop_reason"] == "max_tokens",
        Protocol::Responses => value["incomplete_details"]["reason"] == "max_output_tokens",
        Protocol::Gemini => value["candidates"][0]["finishReason"] == "MAX_TOKENS",
    };
    let issue = if probe {
        None
    } else if truncated {
        Some(tr!("回复达到输出上限，结果被截断"))
    } else if matches!(protocol, Protocol::Chat)
        && value["choices"][0]["finish_reason"] == "content_filter"
    {
        Some(tr!("服务未提供此批次的识别结果"))
    } else if text.trim().is_empty() && thought {
        Some(tr!("模型只返回了思考内容，没有识别结果"))
    } else if text.trim().is_empty() {
        Some(tr!("模型返回了空回复"))
    } else {
        None
    };
    if probe && text.trim().is_empty() && !thought {
        return Err(tr!("AI 未返回可用内容，请检查协议和模型。").into());
    }
    // Probe responses are only used to check availability; never display arbitrary service text.
    if probe {
        text.clear();
    }
    Ok(Reply {
        issue,
        text,
        input,
        output,
    })
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Protocol::*;

    #[test]
    fn flash_classification_uses_only_the_official_toggle_and_preserves_empty_usage() {
        for (host, expected) in [
            ("https://api.deepseek.com/v1", true),
            ("https://example.test/v1", false),
        ] {
            let (_, body) = request(
                Chat,
                host,
                "deepseek-flash",
                "test-value",
                Task::Classify("classify", "{}"),
            )
            .unwrap();
            assert_eq!(body["thinking"]["type"] == "disabled", expected);
        }
        let mut reasons = Vec::new();
        for finish in ["length", "stop", "content_filter"] {
            let raw = json!({"choices":[{"message":{"content":"  "},"finish_reason":finish}],"usage":{"prompt_tokens":55,"completion_tokens":4000}});
            let answer = decode(raw.to_string().as_bytes(), Chat, false).unwrap();
            assert_eq!((answer.input, answer.output), (55, 4000));
            reasons.push(answer.issue.unwrap());
        }
        reasons.sort_unstable();
        reasons.dedup();
        assert_eq!(reasons.len(), 3);
    }

    #[test]
    fn builds_protocol_requests_without_embedding_credentials() {
        for (protocol, path, header, token, prompt_pointer) in [
            (
                Chat,
                "/v1/chat/completions",
                "Authorization",
                "Bearer test-value",
                "/messages/1/content",
            ),
            (
                Responses,
                "/v1/responses",
                "Authorization",
                "Bearer test-value",
                "/input/0/content/0/text",
            ),
            (
                Anthropic,
                "/v1/messages",
                "x-api-key",
                "test-value",
                "/messages/0/content",
            ),
            (
                Gemini,
                "/v1/models/test:generateContent",
                "x-goog-api-key",
                "test-value",
                "/contents/0/parts/0/text",
            ),
        ] {
            let (req, payload) = request(
                protocol,
                "https://example.invalid/v1/",
                "test",
                "test-value",
                Task::Classify("rules", "evidence"),
            )
            .unwrap();
            assert_eq!(req.header(header), Some(token));
            assert_eq!(req.url(), format!("https://example.invalid{path}"));
            assert_eq!(payload.pointer(prompt_pointer).unwrap(), "evidence");
            assert!(!payload.to_string().contains("test-value"));
            if protocol == Responses {
                assert_eq!(payload["store"], false);
            }
            if protocol == Anthropic {
                assert_eq!(req.header("anthropic-version"), Some("2023-06-01"));
            }
            assert_eq!(
                endpoint(req.url(), protocol, "test").unwrap().as_str(),
                req.url()
            );
        }
    }

    #[test]
    fn permits_keyless_loopback_and_rejects_unsafe_settings() {
        for url in [
            "http://localhost:8080/v1",
            "http://127.0.0.1/v1",
            "http://[::1]:1234/v1",
        ] {
            let (req, payload) = request(Chat, url, "gpt-5", "", Task::Probe).unwrap();
            assert!(req.header("Authorization").is_none());
            assert_eq!(payload["messages"][1]["content"], "在吗");
            assert_eq!(payload["max_completion_tokens"], 64);
        }
        for url in [
            "http://localhost.example.invalid",
            "http://192.0.2.1",
            "https://name:pwd@example.invalid",
            "https://example.invalid?key=bad",
            "file:///tmp",
        ] {
            assert!(endpoint(url, Chat, "test").is_err());
        }
        assert!(
            request(
                Chat,
                "https://example.invalid",
                "test",
                "bad\r\nother: field",
                Task::Probe
            )
            .is_err()
        );
        let url = endpoint(
            "https://example.invalid/v1beta/models/test:streamGenerateContent",
            Gemini,
            "test",
        )
        .unwrap();
        assert_eq!(url.path(), "/v1beta/models/test:generateContent");
    }

    #[test]
    fn preserves_text_and_usage_while_excluding_reasoning() {
        for (protocol, response) in [
            (
                Chat,
                json!({"choices":[{"message":{"reasoning_content":"ignore","content":"AB"}}],"usage":{"prompt_tokens":19,"completion_tokens":5}}),
            ),
            (
                Responses,
                json!({"output":[{"type":"reasoning","summary":[{"text":"ignore"}]},{"type":"message","content":[{"type":"output_text","text":"AB"}]}],"usage":{"input_tokens":19,"output_tokens":5}}),
            ),
            (
                Anthropic,
                json!({"content":[{"type":"thinking","thinking":"ignore"},{"type":"text","text":"A"},{"type":"text","text":"B"}],"usage":{"input_tokens":9,"cache_read_input_tokens":7,"cache_creation_input_tokens":3,"output_tokens":5}}),
            ),
            (
                Gemini,
                json!({"candidates":[{"content":{"parts":[{"thought":true,"text":"ignore"},{"text":"AB"}]}}],"usageMetadata":{"promptTokenCount":19,"candidatesTokenCount":5}}),
            ),
        ] {
            let reply = decode(response.to_string().as_bytes(), protocol, false).unwrap();
            assert_eq!(
                (reply.text.as_str(), reply.input, reply.output),
                ("AB", 19, 5)
            );
        }
    }

    #[test]
    fn probe_accepts_reasoning_without_using_it_as_classification() {
        let only_thought =
            br#"{"choices":[{"message":{"reasoning_content":"working"}}]}"#.as_slice();
        assert!(decode(only_thought, Chat, false).unwrap().issue.is_some());
        let reply = decode(only_thought, Chat, true).unwrap();
        assert_eq!((reply.text.as_str(), reply.input, reply.output), ("", 0, 0));
        for bytes in [
            "{}",
            "not json",
            r#"{"error":"private-text","output_text":"ignore"}"#,
        ] {
            let error = decode(bytes.as_bytes(), Responses, true).err().unwrap();
            assert!(!error.contains("private-text"));
        }
        assert!(decode(std::io::repeat(b' '), Gemini, false).is_err());
    }
}
