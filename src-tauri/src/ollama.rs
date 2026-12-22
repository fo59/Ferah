//! Frees Ollama's memory by unloading loaded models (keep_alive = 0) instead
//! of killing the server. Talks only to 127.0.0.1:11434 over plain HTTP;
//! nothing ever leaves the machine.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const ADDR: ([u8; 4], u16) = ([127, 0, 0, 1], 11434);
const MAX_BODY: usize = 1024 * 1024;
const MAX_MODELS: usize = 32;

fn request(method: &str, path: &str, body: Option<&str>) -> Option<String> {
    let addr = SocketAddr::from(ADDR);
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let body = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:11434\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    stream.take(MAX_BODY as u64).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, rest) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        return None;
    }
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        Some(dechunk(rest))
    } else {
        Some(rest.to_string())
    }
}

#[cfg(test)]
pub fn fuzz_dechunk(s: &str) -> String {
    dechunk(s)
}

fn dechunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((size_line, rest)) = s.split_once("\r\n") {
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or("0"), 16)
            .unwrap_or(0);
        // `get` never panics on a bad (or non char-boundary) size.
        let (Some(chunk), Some(next)) = (rest.get(..size), rest.get(size..)) else {
            break;
        };
        if size == 0 {
            break;
        }
        out.push_str(chunk);
        s = next.trim_start_matches("\r\n");
    }
    out
}

fn is_safe_model_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@".contains(c))
}

/// Returns the number of models unloaded, or None if Ollama is not reachable.
pub fn unload_all() -> Option<usize> {
    let body = request("GET", "/api/ps", None)?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let models = v.get("models")?.as_array()?;
    let mut n = 0;
    for m in models.iter().take(MAX_MODELS) {
        let Some(name) = m.get("name").and_then(|x| x.as_str()) else {
            continue;
        };
        if !is_safe_model_name(name) {
            continue;
        }
        let payload = serde_json::json!({ "model": name, "keep_alive": 0 }).to_string();
        if request("POST", "/api/generate", Some(&payload)).is_some() {
            n += 1;
        }
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked() {
        assert_eq!(dechunk("4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), "Wikipedia");
        // Malformed input must never panic.
        assert_eq!(dechunk("ff\r\nshort"), "");
        assert_eq!(dechunk("1\r\né"), "");
    }

    #[test]
    fn model_names() {
        assert!(is_safe_model_name("llama3.1:8b"));
        assert!(is_safe_model_name("hf.co/org/model:Q4_K_M"));
        assert!(!is_safe_model_name("x\r\nHost: evil"));
        assert!(!is_safe_model_name(""));
    }
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct LoadedModel {
    pub name: String,
    pub size: u64,
    pub vram: u64,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct InstalledModel {
    pub name: String,
    pub size: u64,
    pub params: Option<String>,
    pub quant: Option<String>,
}

#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct Status {
    pub reachable: bool,
    pub loaded: Vec<LoadedModel>,
    pub installed: Vec<InstalledModel>,
}

pub fn parse_loaded(body: &str) -> Vec<LoadedModel> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    v.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .take(MAX_MODELS)
                .filter_map(|m| {
                    let name = m.get("name")?.as_str()?;
                    is_safe_model_name(name).then(|| LoadedModel {
                        name: name.to_string(),
                        size: m.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                        vram: m.get("size_vram").and_then(|x| x.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_installed(body: &str) -> Vec<InstalledModel> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let short = |s: Option<&str>| {
        s.map(|x| {
            x.chars()
                .filter(|c| !c.is_control())
                .take(16)
                .collect::<String>()
        })
    };
    v.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .take(200)
                .filter_map(|m| {
                    let name = m.get("name")?.as_str()?;
                    let details = m.get("details");
                    is_safe_model_name(name).then(|| InstalledModel {
                        name: name.to_string(),
                        size: m.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                        params: short(
                            details
                                .and_then(|d| d.get("parameter_size"))
                                .and_then(|x| x.as_str()),
                        ),
                        quant: short(
                            details
                                .and_then(|d| d.get("quantization_level"))
                                .and_then(|x| x.as_str()),
                        ),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn status() -> Status {
    let Some(ps) = request("GET", "/api/ps", None) else {
        return Status::default();
    };
    let tags = request("GET", "/api/tags", None).unwrap_or_default();
    let mut installed = parse_installed(&tags);
    installed.sort_by_key(|m| m.size);
    Status {
        reachable: true,
        loaded: parse_loaded(&ps),
        installed,
    }
}

/// Unloads one model. Returns false if the name is invalid or Ollama refused.
pub fn unload(name: &str) -> bool {
    if !is_safe_model_name(name) {
        return false;
    }
    let payload = serde_json::json!({ "model": name, "keep_alive": 0 }).to_string();
    request("POST", "/api/generate", Some(&payload)).is_some()
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn parses_api_responses() {
        let ps = r#"{"models":[{"name":"llama3.1:8b","size":6000000000,"size_vram":6000000000},{"name":"bad\nname","size":1}]}"#;
        assert_eq!(
            parse_loaded(ps),
            vec![LoadedModel {
                name: "llama3.1:8b".into(),
                size: 6_000_000_000,
                vram: 6_000_000_000
            }]
        );
        let tags = r#"{"models":[{"name":"qwen2.5:7b","size":4700000000,"details":{"parameter_size":"7.6B","quantization_level":"Q4_K_M"}}]}"#;
        let m = parse_installed(tags);
        assert_eq!(m[0].params.as_deref(), Some("7.6B"));
        assert_eq!(m[0].quant.as_deref(), Some("Q4_K_M"));
        assert!(parse_loaded("not json").is_empty());
    }
}
