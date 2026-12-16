//! One loopback exchange drives the shipping HTTP client, parser and event path.
//! The listener is dropped after accept, so a refinement never incurs another bill.
use dashao_huo::{ai_config::Config, ai_wire};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

type Result<T> = io::Result<T>;
const TIMEOUT: Duration = Duration::from_secs(5);

fn accept(listener: TcpListener) -> Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(TIMEOUT))?;
                stream.set_write_timeout(Some(TIMEOUT))?;
                return Ok(stream);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < TIMEOUT => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
}

fn read(stream: &TcpStream, nonce: &str) -> Result<Value> {
    let mut reader = BufReader::new(stream.take(64 * 1024));
    let mut length = None;
    let mut permitted = false;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            return Err(io::Error::other("回放请求不完整"));
        }
        if header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
            if name.eq_ignore_ascii_case("authorization") {
                permitted = value.trim() == format!("Bearer {nonce}");
            }
        }
    }
    if !permitted {
        return Err(io::Error::other("无效本机会话"));
    }
    let mut bytes = vec![
        0;
        length
            .filter(|n| *n <= 32768)
            .ok_or_else(|| io::Error::other("请求大小异常"))?
    ];
    reader.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

// Only send a known, bounded set of synthetic cards. Reject unexpected fields,
// names, paths, repeated IDs or extra samples before accessing a paid endpoint.
fn checked_cards(system: &str, prompt: &str, cases: &[Value]) -> Result<Vec<Value>> {
    let invalid = || io::Error::other("候选范围或脱敏证据发生变化");
    let request: Value = serde_json::from_str(prompt)?;
    let items = request["items"].as_array().ok_or_else(invalid)?;
    if system.len() > 6000
        || cases.len() > 12
        || cases.len() != items.len()
        || request != json!({"items":items})
    {
        return Err(invalid());
    }
    let mut replies = vec![];
    for case in cases {
        let idx = items
            .iter()
            .position(|card| card["name"] == case["name"])
            .ok_or_else(invalid)?;
        let mut expected = json!({"name":case["name"], "id":idx+1});
        if !case["marker"].is_null() {
            expected["markers"] = json!([case["marker"]]);
        }
        if items[idx] != expected {
            return Err(invalid());
        }
        if let Some(mut row) = case["reply"].as_object().cloned() {
            row.insert("id".into(), json!(idx + 1));
            replies.push(row.into());
        }
    }
    Ok(replies)
}

pub(super) fn exchange(
    listener: TcpListener,
    data: &Value,
    live: Option<&Config>,
    nonce: &str,
) -> Result<()> {
    let mut stream = accept(listener)?;
    let request = read(&stream, nonce)?;
    let text = |n: usize| {
        request["messages"][n]["content"]
            .as_str()
            .ok_or_else(|| io::Error::other("请求格式异常"))
    };
    let (system, prompt) = (text(0)?, text(1)?);
    let rows = checked_cards(system, prompt, data["cases"].as_array().unwrap())?;
    let (answer, input, output) = if let Some(cfg) = live {
        let reply =
            ai_wire::complete(cfg, system, prompt).map_err(|_| io::Error::other("服务不可用"))?;
        (
            if reply.issue.is_some() {
                String::new()
            } else {
                reply.text
            },
            json!(reply.input),
            json!(reply.output),
        )
    } else {
        (
            json!({"items":rows}).to_string(),
            data["input_tokens"].clone(),
            data["output_tokens"].clone(),
        )
    };
    let body = json!({"choices":[{"message":{"content":answer}}],
        "usage":{"prompt_tokens":input,"completion_tokens":output}})
    .to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}
