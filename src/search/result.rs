//! What a search returns. Kept platform-free; the Windows layer executes `Action`s and draws `Icon`s.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    TopHit,
    Answer,
    Command,
    Suggested,
    Recent,
    Applications,
    Actions,
    System,
    Settings,
    Clipboard,
    Documents,
    Folders,
    Images,
    Videos,
    Music,
    OtherFiles,
    Browser,
    History,
    Web,
    Ai,
}

impl Category {
    pub fn header(self) -> &'static str {
        match self {
            Category::TopHit => "Top Hit",
            Category::Answer => "Answer",
            Category::Command => "PowerShell",
            Category::Actions => "Actions",
            Category::System => "System",
            Category::Clipboard => "Clipboard",
            Category::Browser => "Bookmarks & History",
            Category::Suggested => "Suggestions",
            Category::Recent => "Recent",
            Category::Applications => "Applications",
            Category::Settings => "Settings",
            Category::Documents => "Documents",
            Category::Folders => "Folders",
            Category::Images => "Images",
            Category::Videos => "Videos",
            Category::Music => "Music",
            Category::OtherFiles => "Other Files",
            Category::History => "Search History",
            Category::Web => "Web",
            Category::Ai => "Ask",
        }
    }
    pub fn order(self) -> u8 {
        self as u8
    }
}

/// What Enter does.
#[derive(Clone, Debug)]
pub enum Action {
    /// Start-menu app: AppsFolder parsing name (AUMID or path) + resolved exe if any.
    LaunchApp { parsing: String, exe: Option<String> },
    /// Open a file or folder with its default handler.
    Open(String),
    /// ShellExecute a target with optional arguments (ms-settings:, control.exe /name ..., mmc snap-ins).
    Run { target: String, args: Option<String> },
    /// Open a shell namespace item by parsing name (Control Panel tasks).
    ShellItem(String),
    /// Put text on the clipboard.
    Copy(String),
    /// A calculator answer: Enter copies `copy`; Ctrl+Enter sends `input` to Windows Calculator,
    /// Ctrl+Shift+Enter (and any equation) to Desmos.
    Calc { copy: String, input: String, equation: bool },
    /// Web search for the text.
    WebSearch(String),
    /// Open Registry Editor at this key.
    RegJump(String),
    /// Hand the query to the LLM (build 3).
    AskAi(String),
    /// Replace the query text (e.g. history row).
    SetQuery(String),
    /// Clipboard history item: paste into the app you came from / only copy.
    PasteClip(i64),
    CopyClip(i64),
    /// Start a countdown timer.
    Timer { secs: u64, label: String },
    /// Reminder at a unix time.
    Remind { due: i64, text: String },
    CancelReminder(i64),
    /// System control by id: lock, sleep, restart, shutdown, signout, vol_up, vol_down, mute, play, next, prev,
    /// wifi_on, wifi_off, bt_on, bt_off, dark, light, empty_bin, screenshot
    System(String),
    /// Append a line to the notes file.
    Note(String),
    /// Run in a fresh PowerShell, output streamed into the panel.
    RunCommand(String),
    /// Download and install a newer Glare.
    InstallUpdate,
    /// A Windows operation run off the UI thread (services, processes, audio, uninstall, WizTree, …):
    /// see win::ops. Its message, if any, is shown as a notification.
    Do { op: String, arg: String },
    /// Put text on the clipboard and paste it into the app you came from (emoji).
    Paste(String),
    None,
}

#[derive(Clone, Debug)]
pub enum Icon {
    /// Shell parsing name or file path; the UI asks the shell for the icon.
    Shell(String),
    /// Segoe Fluent Icons code point.
    Glyph(char),
    None,
}

#[derive(Clone, Debug)]
pub enum Preview {
    None,
    App { exe: Option<String> },
    File { path: String },
    Folder { path: String },
    Answer { big: String, small: String },
    Text(String),
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    /// Stable id for learning, e.g. "app:{aumid}", "file:{path}", "set:{uri}".
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub category: Category,
    /// 0..1 text-match quality from the provider.
    pub score: f64,
    /// After learning/recency boosts.
    pub final_score: f64,
    pub icon: Icon,
    pub action: Action,
    /// Ctrl+Enter: reveal in Explorer by default.
    pub reveal: Option<String>,
    pub copy: Option<String>,
    /// Text Tab completion may offer when this is the top result.
    pub completion: Option<String>,
    pub preview: Preview,
    /// Executable to prewarm when this looks like the pick.
    pub prewarm: Option<String>,
    /// Whether picking it should be learned (answers and web rows are not).
    pub learnable: bool,
    /// Needs a second Enter (restart, shut down, risky PowerShell).
    pub confirm: bool,
    /// More things to do with it, listed by Ctrl+K (title, action).
    pub extra: Vec<(String, Action)>,
}

impl SearchResult {
    pub fn new(key: impl Into<String>, title: impl Into<String>, category: Category) -> Self {
        SearchResult {
            key: key.into(),
            title: title.into(),
            subtitle: String::new(),
            category,
            score: 0.0,
            final_score: 0.0,
            icon: Icon::None,
            action: Action::None,
            reveal: None,
            copy: None,
            completion: None,
            preview: Preview::None,
            prewarm: None,
            learnable: true,
            confirm: false,
            extra: Vec::new(),
        }
    }
    pub fn sub(mut self, s: impl Into<String>) -> Self {
        self.subtitle = s.into();
        self
    }
    pub fn score(mut self, s: f64) -> Self {
        self.score = s;
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = i;
        self
    }
    pub fn action(mut self, a: Action) -> Self {
        self.action = a;
        self
    }
    pub fn preview(mut self, p: Preview) -> Self {
        self.preview = p;
        self
    }
    pub fn copy(mut self, c: impl Into<String>) -> Self {
        self.copy = Some(c.into());
        self
    }
    pub fn completion(mut self, c: impl Into<String>) -> Self {
        self.completion = Some(c.into());
        self
    }
    pub fn reveal(mut self, p: impl Into<String>) -> Self {
        self.reveal = Some(p.into());
        self
    }
    pub fn not_learnable(mut self) -> Self {
        self.learnable = false;
        self
    }
    pub fn confirm(mut self) -> Self {
        self.confirm = true;
        self
    }
    pub fn with(mut self, title: impl Into<String>, a: Action) -> Self {
        self.extra.push((title.into(), a));
        self
    }
}

/// The parsed query handed to providers.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// Exactly what's in the box.
    pub raw: String,
    /// Trimmed, prefix removed.
    pub text: String,
    /// normalize(text)
    pub norm: String,
    /// "apps", "files", "docs", "pics", "settings", "ai", "command", ...
    pub prefix: Option<String>,
    pub filter: Filter,
    /// Same keystrokes in the other keyboard layout, normalized.
    pub alt: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    None,
    Apps,
    Files,
    Actions,
    Clipboard,
}

impl Query {
    pub fn parse(raw: &str, filter: Filter) -> Query {
        let trimmed = raw.trim_start();
        let mut prefix = None;
        let mut text = trimmed.trim_end().to_string();
        if let Some((p, rest)) = trimmed.split_once(':') {
            let p = p.trim().to_lowercase();
            const KNOWN: &[&str] = &[
                "apps", "app", "files", "file", "docs", "pics", "images", "music", "videos", "folders", "settings", "ai",
                "command", "cmd", "web", "define", "weather", "clip", "clipboard", "calc", "reg", "history",
            ];
            if KNOWN.contains(&p.as_str()) && !p.contains(' ') && !(p.len() == 1) {
                let canon = match p.as_str() {
                    "app" => "apps",
                    "file" => "files",
                    "cmd" => "command",
                    "clipboard" => "clip",
                    other => other,
                };
                prefix = Some(canon.to_string());
                text = rest.trim().to_string();
            }
        }
        let norm = super::matcher::normalize(&text);
        let alt = if crate::switches::with(|s| s.layout_fix) { super::layout::LayoutMap::get().convert(&norm) } else { None };
        Query { raw: raw.to_string(), text, norm, prefix, filter, alt }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Best match score over the typed text and its other-layout twin.
    pub fn score(&self, candidate: &str) -> f64 {
        let cn = super::matcher::normalize(candidate);
        self.score_pre(candidate, &cn)
    }

    /// Best match score when `candidate_norm` was already normalized once at load time.
    pub fn score_pre(&self, candidate: &str, candidate_norm: &str) -> f64 {
        let mut s = super::matcher::score_norm(candidate, candidate_norm, &self.norm);
        if let Some(a) = &self.alt {
            s = s.max(super::matcher::score_norm(candidate, candidate_norm, a) * 0.95);
        }
        s
    }
}
