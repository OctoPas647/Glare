//! Local LLM (llama.cpp's llama-server, OpenAI-compatible). Off by default: only `ai:` or the
//! "Look with LLM" row use it. If nothing answers at the endpoint, Glare starts llama-server
//! with your model from D:\AI and stops it again after the idle time.

use super::command::Sink;
use super::http;
use crate::config::Config;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server {
    child: Option<Child>,
}

static SERVER: Mutex<Server> = Mutex::new(Server { child: None });
static LAST_USED: Mutex<Option<Instant>> = Mutex::new(None);
/// Set by Esc to stop a streaming answer.
pub static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone)]
pub struct Msg {
    pub role: &'static str,
    pub content: String,
}

fn endpoint(cfg: &Config) -> String {
    cfg.ai_endpoint.trim_end_matches('/').to_string()
}

pub fn is_up(cfg: &Config) -> bool {
    http::get(&format!("{}/models", endpoint(cfg)), 1200).map(|r| r.status == 200).unwrap_or(false)
}

fn find_file(root: &std::path::Path, depth: u32, pred: &dyn Fn(&std::path::Path) -> bool, out: &mut Vec<std::path::PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            find_file(&p, depth - 1, pred, out);
        } else if pred(&p) {
            out.push(p);
        }
    }
}

/// llama-server.exe and the newest .gguf model (not a vision projector) under D:\AI, unless set in settings.
fn locate(cfg: &Config) -> Option<(String, String)> {
    let roots = ["D:\\AI", "C:\\AI"];
    let exe = if !cfg.ai_server_exe.is_empty() {
        cfg.ai_server_exe.clone()
    } else {
        let mut v = Vec::new();
        for r in roots {
            find_file(std::path::Path::new(r), 5, &|p| p.file_name().map(|n| n.eq_ignore_ascii_case("llama-server.exe")).unwrap_or(false), &mut v);
        }
        v.first()?.to_string_lossy().to_string()
    };
    let model = if !cfg.ai_model_path.is_empty() {
        cfg.ai_model_path.clone()
    } else {
        let mut v = Vec::new();
        for r in roots {
            find_file(
                std::path::Path::new(r),
                5,
                &|p| {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                    n.ends_with(".gguf") && !n.contains("mmproj")
                },
                &mut v,
            );
        }
        v.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        v.last()?.to_string_lossy().to_string()
    };
    Some((exe, model))
}

/// Make sure a server answers; start llama-server if needed.
pub fn ensure_up(cfg: &Config, sink: &Sink) -> Result<(), String> {
    *LAST_USED.lock() = Some(Instant::now());
    if is_up(cfg) {
        return Ok(());
    }
    let Some((exe, model)) = locate(cfg) else {
        return Err(format!(
            "No AI server at {} and no llama-server.exe + .gguf model found in D:\\AI.\nSet \"ai_server_exe\" and \"ai_model_path\" in Glare's settings.",
            cfg.ai_endpoint
        ));
    };
    let port = endpoint(cfg).rsplit(':').next().and_then(|p| p.split('/').next()).and_then(|p| p.parse::<u16>().ok()).unwrap_or(9931);
    let name = std::path::Path::new(&model).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    sink.status(format!("Loading {name}…"));
    let child = Command::new(&exe)
        .args(["-m", &model, "--host", "127.0.0.1", "--port", &port.to_string(), "-ngl", "99", "-c", "8192"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("couldn't start {exe}: {e}"))?;
    SERVER.lock().child = Some(child);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(180) {
        std::thread::sleep(Duration::from_millis(500));
        if is_up(cfg) {
            return Ok(());
        }
        if let Some(c) = SERVER.lock().child.as_mut() {
            if let Ok(Some(st)) = c.try_wait() {
                return Err(format!("llama-server exited ({st}) — check the model path"));
            }
        }
    }
    Err("The model took too long to load".into())
}

/// Called every minute: stop a server Glare started once it has been idle long enough.
pub fn stop_if_idle(cfg: &Config) {
    let idle = LAST_USED.lock().map(|t| t.elapsed() > Duration::from_secs(cfg.ai_idle_minutes as u64 * 60)).unwrap_or(false);
    if idle {
        let mut s = SERVER.lock();
        if let Some(mut c) = s.child.take() {
            let _ = c.kill();
        }
    }
}

pub fn shutdown() {
    if let Some(mut c) = SERVER.lock().child.take() {
        let _ = c.kill();
    }
}

/// Stream a chat completion into `sink`. Returns the full answer.
pub fn chat(cfg: &Config, history: &[Msg], sink: &Sink) -> Result<String, String> {
    ensure_up(cfg, sink)?;
    sink.status("Thinking…".to_string());
    let mut messages = vec![json!({"role": "system", "content": "You are Glare, a concise assistant inside a Spotlight-style search bar on Windows. Answer briefly and directly in plain text; use short lists when helpful. Reply in the user's language."})];
    for m in history {
        messages.push(json!({"role": m.role, "content": m.content}));
    }
    let body = json!({ "model": "local", "messages": messages, "stream": true, "temperature": 0.6 }).to_string();
    let mut answer = String::new();
    let mut pending = String::new();
    let started = Instant::now();
    let status = http::request(
        "POST",
        &format!("{}/chat/completions", endpoint(cfg)),
        &[("Content-Type", "application/json"), ("Accept", "text/event-stream")],
        Some(body.as_bytes()),
        120_000,
        &mut |chunk| {
            if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            pending.push_str(&String::from_utf8_lossy(chunk));
            while let Some(i) = pending.find('\n') {
                let line = pending[..i].trim().to_string();
                pending.drain(..=i);
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    return false;
                }
                if let Ok(v) = serde_json::from_str::<Value>(data) {
                    if let Some(t) = v["choices"][0]["delta"]["content"].as_str() {
                        answer.push_str(t);
                        sink.text(t.to_string());
                    }
                }
            }
            true
        },
    )?;
    *LAST_USED.lock() = Some(Instant::now());
    if status != 200 && answer.is_empty() {
        return Err(format!("The AI server answered HTTP {status}"));
    }
    sink.done(format!("{:.1} s · Enter asks a follow-up · Esc ends the chat", started.elapsed().as_secs_f32()));
    Ok(answer)
}
