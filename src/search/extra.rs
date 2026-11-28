//! Clipboard history rows, the `command:` PowerShell row and the "Look with LLM" row.

use super::engine::Provider;
use super::result::*;
use super::store::{now, Store};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

// ------------------------------------------------------------------ clipboard

pub struct ClipboardProvider {
    pub store: Arc<Store>,
}

pub fn ago(ts: i64) -> String {
    let d = now() - ts;
    match d {
        d if d < 60 => "just now".into(),
        d if d < 3600 => format!("{} min ago", d / 60),
        d if d < 86400 => format!("{} h ago", d / 3600),
        d => format!("{} days ago", d / 86400),
    }
}

impl Provider for ClipboardProvider {
    fn name(&self) -> &'static str {
        "clipboard"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::Clipboard || q.prefix.as_deref() == Some("clip") || (q.filter == Filter::None && q.prefix.is_none() && q.text.chars().count() >= 3)
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let focused = q.filter == Filter::Clipboard || q.prefix.is_some();
        let clips = self.store.clips(Some(q.text.as_str()).filter(|t| !t.is_empty()), if focused { 80 } else { 3 });
        clips
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let one: String = c.text.replace(['\r', '\n', '\t'], " ").chars().take(140).collect();
                let kind = match c.kind.as_str() {
                    "files" => "Files".to_string(),
                    "image" => "Image".to_string(),
                    _ => format!("{} characters", c.text.chars().count()),
                };
                let icon = match c.kind.as_str() {
                    "files" => c.path.clone().map(Icon::Shell).unwrap_or(Icon::Glyph('\u{E8B7}')),
                    "image" => c.path.clone().map(Icon::Shell).unwrap_or(Icon::Glyph('\u{EB9F}')),
                    _ => Icon::Glyph('\u{E77F}'),
                };
                let preview = match (c.kind.as_str(), &c.path) {
                    ("image", Some(p)) => Preview::File { path: p.clone() },
                    _ => Preview::Text(c.text.chars().take(4000).collect()),
                };
                SearchResult::new(format!("clip:{}", c.id), one, Category::Clipboard)
                    .sub(format!("{}{} · {} · Enter pastes, Ctrl+Enter copies", if c.pinned { "📌 " } else { "" }, kind, ago(c.ts)))
                    .score(if focused { 0.9 - i as f64 * 0.001 } else { 0.3 - i as f64 * 0.01 })
                    .icon(icon)
                    .action(Action::PasteClip(c.id))
                    .preview(preview)
                    .copy(c.text.clone())
                    .not_learnable()
            })
            .collect()
    }
}

// ------------------------------------------------------------------ PowerShell

/// Commands that delete, format or power off need a second Enter.
pub fn is_risky(cmd: &str) -> bool {
    let l = cmd.to_lowercase();
    const PATTERNS: &[&str] = &[
        "remove-item", " rm ", "rm -", "rmdir", "del ", "erase ", "rd ", "format-volume", "format ", "clear-disk", "initialize-disk",
        "remove-partition", "stop-computer", "restart-computer", "shutdown", "diskpart", "reg delete", "remove-itemproperty",
        "clear-content", "set-executionpolicy", "bcdedit", "cipher /w", "takeown", "icacls", "stop-process", "kill ", "taskkill",
        "uninstall", "remove-appxpackage", "disable-", "vssadmin", "wevtutil cl",
    ];
    let padded = format!(" {l} ");
    PATTERNS.iter().any(|p| padded.contains(p)) || l.starts_with("rm ") || l.starts_with("del ") || l.starts_with("kill ")
}

pub struct CommandProvider;

impl Provider for CommandProvider {
    fn name(&self) -> &'static str {
        "command"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.prefix.as_deref() == Some("command")
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let cmd = q.text.trim();
        if cmd.is_empty() {
            return vec![SearchResult::new("cmd:hint", "Type a PowerShell command", Category::Command)
                .sub("Enter runs it here · Ctrl+Enter in a terminal · Ctrl+Shift+Enter as admin")
                .score(1.0)
                .icon(Icon::Glyph('\u{E756}'))
                .not_learnable()];
        }
        let risky = is_risky(cmd);
        let mut r = SearchResult::new(format!("cmd:{cmd}"), cmd, Category::Command)
            .sub(if risky {
                "⚠ Changes or deletes things — press Enter twice · Ctrl+Enter terminal · Ctrl+Shift+Enter admin"
            } else {
                "Run in PowerShell · Ctrl+Enter terminal · Ctrl+Shift+Enter admin"
            })
            .score(1.0)
            .icon(Icon::Glyph('\u{E756}'))
            .action(Action::RunCommand(cmd.to_string()))
            .copy(cmd)
            .not_learnable();
        if risky {
            r = r.confirm();
        }
        vec![r]
    }
}

// ------------------------------------------------------------------ AI

pub struct AiRowProvider;

/// Who answers `ai:` ("your local model" / "OpenRouter · openrouter/auto"); set by the UI.
pub static AI_LABEL: parking_lot::RwLock<String> = parking_lot::RwLock::new(String::new());

/// A query that carries a secret: nothing but the "save key" row may see it (no web, no LLM).
pub fn is_secret_query(text: &str) -> bool {
    let l = text.trim_start().to_lowercase();
    l.starts_with("openrouter key ") || l.starts_with("openrouter api key ")
}

fn label() -> String {
    let l = AI_LABEL.read().clone();
    if l.is_empty() {
        "your local model".into()
    } else {
        l
    }
}

impl Provider for AiRowProvider {
    fn name(&self) -> &'static str {
        "ai"
    }
    fn accepts(&self, q: &Query) -> bool {
        !q.is_empty() && q.filter == Filter::None && matches!(q.prefix.as_deref(), None | Some("ai"))
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let l = q.text.trim().to_lowercase();
        // OpenRouter key: stored in Windows Credential Manager, never in history
        if is_secret_query(&q.text) {
            let key = q.text.trim()[q.text.trim().to_lowercase().find(" key ").map(|i| i + 5).unwrap_or(0)..].trim().to_string();
            return vec![SearchResult::new("ai:savekey", "Save OpenRouter API key", Category::Actions)
                .sub("Kept in Windows Credential Manager — not in settings, history or logs")
                .score(1.0)
                .icon(Icon::Glyph('\u{E8D7}'))
                .action(Action::Do { op: "save_key".into(), arg: key })
                .not_learnable()];
        }
        let mut out = Vec::new();
        for (words, op, arg, title) in [
            (&["use openrouter", "ai openrouter", "ai provider openrouter", "switch to openrouter"][..], "ai_provider", "openrouter", "Answer ai: with OpenRouter"),
            (&["use local ai", "use llama", "ai local", "ai provider local", "use local model", "switch to local ai"][..], "ai_provider", "local", "Answer ai: with your local model"),
            (&["forget openrouter key", "delete openrouter key", "remove openrouter key"][..], "forget_key", "", "Remove the OpenRouter key"),
        ] {
            if words.contains(&l.as_str()) {
                out.push(SearchResult::new(format!("ai:{op}:{arg}"), title, Category::Actions).sub(format!("Now: {}", label())).score(1.0).icon(Icon::Glyph('\u{E99A}')).action(Action::Do { op: op.into(), arg: arg.into() }).not_learnable());
            }
        }
        if let Some(m) = l.strip_prefix("openrouter model ") {
            let m = q.text.trim()[q.text.trim().len() - m.len()..].trim().to_string();
            out.push(SearchResult::new("ai:model", format!("Use {m} on OpenRouter"), Category::Actions).sub(format!("Now: {}", label())).score(1.0).icon(Icon::Glyph('\u{E99A}')).action(Action::Do { op: "ai_model".into(), arg: m }).not_learnable());
        }
        if l == "openrouter" {
            out.push(SearchResult::new("ai:orhelp", "Set up OpenRouter", Category::Actions).sub("Type “openrouter key sk-or-…”, then “use openrouter”").score(0.98).icon(Icon::Glyph('\u{E99A}')).action(Action::SetQuery("openrouter key ".into())).not_learnable());
            out.push(SearchResult::new("ai:orkeys", "Get an OpenRouter key", Category::Web).sub("openrouter.ai/keys").score(0.5).icon(Icon::Glyph('\u{E774}')).action(Action::Run { target: "https://openrouter.ai/keys".into(), args: None }).not_learnable());
        }
        if !out.is_empty() {
            return out;
        }
        let explicit = q.prefix.as_deref() == Some("ai");
        vec![SearchResult::new("ai:ask", if explicit { q.text.clone() } else { format!("Look with LLM: {}", q.text) }, Category::Ai)
            .sub(if explicit { format!("Ask {} · Enter", label()) } else { format!("Ask {}", label()) })
            .score(if explicit { 1.0 } else { 0.01 })
            .icon(Icon::Glyph('\u{E99A}'))
            .action(Action::AskAi(q.text.clone()))
            .not_learnable()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn risky() {
        assert!(is_risky("Remove-Item -Recurse C:\\temp"));
        assert!(is_risky("rm foo"));
        assert!(is_risky("Stop-Computer"));
        assert!(!is_risky("Get-ChildItem"));
        assert!(!is_risky("ping 1.1.1.1"));
    }
}
