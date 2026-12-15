//! Read-only model discovery. The editor can always use a manually typed model.
use super::*;
use std::collections::BTreeMap;

fn catalog_request(config: &Config) -> Result<ureq::Request, String> {
    let mut url = base_url(&config.endpoint)?;
    let path = url.path().trim_end_matches('/');
    let lower = path.to_ascii_lowercase();
    let prefix = ["/chat/completions", "/responses", "/messages", "/models"]
        .iter()
        .find(|suffix| lower.ends_with(**suffix))
        .map(|s| &path[..path.len() - s.len()])
        .or_else(|| {
            (config.protocol == Protocol::Gemini)
                .then(|| lower.rfind("/models/"))
                .flatten()
                .map(|i| &path[..i])
        })
        .unwrap_or(path);
    let suffix = match config.protocol {
        _ if lower.ends_with("/models") => "/models",
        Protocol::Gemini if !prefix.ends_with("/v1beta") && !prefix.ends_with("/v1") => {
            "/v1beta/models"
        }
        Protocol::Anthropic if !prefix.ends_with("/v1") => "/v1/models",
        _ => "/models",
    };
    url.set_path(&format!("{prefix}{suffix}"));
    // Request a larger first page where supported. Never follow a returned URL.
    match config.protocol {
        Protocol::Gemini => url.set_query(Some("pageSize=1000")),
        Protocol::Anthropic => url.set_query(Some("limit=1000")),
        _ => (),
    }
    Ok(
        authenticated("GET", &url, config.protocol, config.api_key.trim())?
            .timeout(Duration::from_secs(15)),
    )
}

pub fn models(config: &Config) -> Result<Vec<String>, String> {
    let response = checked(catalog_request(config)?.call())?;
    parse(response.into_reader(), config.api_key.trim())
}

fn parse(reader: impl Read, key: &str) -> Result<Vec<String>, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| tr!("读取 AI 响应失败或超时。"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr!("模型列表过大，请手动输入模型名称").into());
    }
    let invalid = tr!("未获取到可用模型，请手动输入模型名称");
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
    let rows = body["data"]
        .as_array()
        .or_else(|| body["models"].as_array())
        .or_else(|| body.as_array())
        .ok_or(invalid)?;
    let mut names = BTreeMap::new();
    for row in rows {
        if row["supportedGenerationMethods"]
            .as_array()
            .is_some_and(|methods| !methods.iter().any(|m| m == "generateContent"))
        {
            continue;
        }
        let Some(raw) = row
            .as_str()
            .or_else(|| row["id"].as_str())
            .or_else(|| row["name"].as_str())
        else {
            continue;
        };
        let raw = raw.trim();
        let name = raw.strip_prefix("models/").unwrap_or(raw);
        if name.is_empty()
            || name.len() > 200
            || name.chars().any(|ch| {
                ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || (!key.is_empty() && (key == name || key.len() >= 6 && name.contains(key)))
        {
            continue;
        }
        names
            .entry(name.to_ascii_lowercase())
            .or_insert_with(|| name.to_owned());
        if names.len() == 2048 {
            break;
        }
    }
    if names.is_empty() {
        return Err(invalid.into());
    }
    Ok(names.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovers_models_before_selection_and_handles_full_endpoints() {
        for (protocol, base, expected, header) in [
            (
                Protocol::Chat,
                "/prefix/v1/chat/completions",
                "/prefix/v1/models",
                "Authorization",
            ),
            (
                Protocol::Responses,
                "/prefix/v1/responses",
                "/prefix/v1/models",
                "Authorization",
            ),
            (
                Protocol::Anthropic,
                "/api/v1/messages",
                "/api/v1/models",
                "x-api-key",
            ),
            (
                Protocol::Gemini,
                "/v1beta/models/test:generateContent",
                "/v1beta/models",
                "x-goog-api-key",
            ),
        ] {
            let mut c = Config::preset("custom");
            c.endpoint = format!("https://example.invalid{base}");
            c.protocol = protocol;
            c.api_key = "example-value".into();
            let req = catalog_request(&c).unwrap();
            assert_eq!(Url::parse(req.url()).unwrap().path(), expected);
            assert!(req.header(header).is_some());
            assert!(!req.url().contains(&c.api_key));
            assert_eq!(c.meter.counts(), (0, 0));
            c.endpoint = "http://example.invalid/v1".into();
            assert!(catalog_request(&c).is_err());
        }
    }
    #[test]
    fn catalog_is_bounded_sanitized_and_excludes_unsupported_generation_methods() {
        let body = json!({"models":[{"name":"models/zeta"},{"name":"models/alpha","supportedGenerationMethods":["generateContent"]},{"id":"ZETA"},{"name":"models/audio","supportedGenerationMethods":["embedContent"]},{"id":"echo-sample-key"},"bad\nname"]});
        assert_eq!(
            parse(body.to_string().as_bytes(), "sample-key").unwrap(),
            ["alpha", "zeta"]
        );
        assert!(parse(&b"{\"error\": \"private\"}"[..], "").is_err());
        assert!(parse(std::io::repeat(0), "").is_err());
    }
}
