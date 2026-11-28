//! Services and processes: `service spooler`, `restart spooler`, `stop wuauserv`, `kill chrome`,
//! `close discord`, `top ram` / `what's using memory`, `top cpu`.

use super::util::*;
use crate::search::engine::Provider;
use crate::search::result::*;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------------------------------------------------------------- services

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub running: bool,
    pub state: &'static str,
}

pub fn services() -> Vec<Service> {
    let mut out = Vec::new();
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else { return out };
        let mut needed = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        let _ = EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, None, &mut needed, &mut count, Some(&mut resume), None);
        if needed > 0 {
            let mut buf = vec![0u8; needed as usize + 4096];
            resume = 0;
            if EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(&mut buf), &mut needed, &mut count, Some(&mut resume), None).is_ok() {
                let items = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
                for it in items {
                    let st = it.ServiceStatusProcess.dwCurrentState;
                    let state = match st {
                        SERVICE_RUNNING => "Running",
                        SERVICE_STOPPED => "Stopped",
                        SERVICE_START_PENDING => "Starting",
                        SERVICE_STOP_PENDING => "Stopping",
                        SERVICE_PAUSED => "Paused",
                        _ => "—",
                    };
                    out.push(Service { name: from_wide(it.lpServiceName), display: from_wide(it.lpDisplayName), running: st == SERVICE_RUNNING, state });
                }
            }
        }
        let _ = CloseServiceHandle(scm);
    }
    out
}

/// start / stop / restart a service. Needs admin, so it asks Windows (UAC) once.
pub fn control_service(op: &str, name: &str) -> Result<String, String> {
    let verb = match op {
        "start" => "Start-Service",
        "stop" => "Stop-Service -Force",
        _ => "Restart-Service -Force",
    };
    let safe = name.replace('\'', "''");
    let cmd = format!("-NoProfile -WindowStyle Hidden -Command \"{verb} -Name '{safe}'\"");
    if shell_open("powershell.exe", Some(&cmd), Some("runas")) {
        Ok(format!("{} {name}…", match op {
            "start" => "Starting",
            "stop" => "Stopping",
            _ => "Restarting",
        }))
    } else {
        Err("Cancelled".into())
    }
}

// ---------------------------------------------------------------- processes

#[derive(Clone, Debug, Default)]
pub struct ProcGroup {
    pub exe: String,
    pub pids: Vec<u32>,
    pub mem: u64,
}

const PROTECTED: &[&str] = &[
    "system", "idle", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe",
    "memory compression", "secure system", "lsaiso.exe", "glare.exe", "explorer.exe",
];

pub fn processes() -> Vec<ProcGroup> {
    let mut map: HashMap<String, ProcGroup> = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let exe = from_wide_buf(&e.szExeFile);
            let pid = e.th32ProcessID;
            if pid > 4 {
                let mut mem = 0u64;
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
                    if GetProcessMemoryInfo(h, &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32).is_ok() {
                        mem = pmc.PrivateUsage as u64;
                    }
                    let _ = CloseHandle(h);
                }
                let g = map.entry(exe.to_lowercase()).or_insert_with(|| ProcGroup { exe: exe.clone(), ..Default::default() });
                g.pids.push(pid);
                g.mem += mem;
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    let mut v: Vec<ProcGroup> = map.into_values().collect();
    v.sort_by(|a, b| b.mem.cmp(&a.mem));
    v
}

fn pretty(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn mb(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / 1_073_741_824.0)
    } else {
        format!("{:.0} MB", b as f64 / 1_048_576.0)
    }
}

/// Force-end every process with this exe name (asks for admin only for the ones that need it).
pub fn kill(exe: &str) -> Result<String, String> {
    let l = exe.to_lowercase();
    if PROTECTED.contains(&l.as_str()) {
        return Err(format!("{exe} keeps Windows running — Glare won't end it"));
    }
    let Some(g) = processes().into_iter().find(|g| g.exe.to_lowercase() == l) else { return Err(format!("{exe} isn't running")) };
    let (mut done, mut denied) = (0, 0);
    for pid in &g.pids {
        unsafe {
            match OpenProcess(PROCESS_TERMINATE, false, *pid) {
                Ok(h) => {
                    if TerminateProcess(h, 1).is_ok() {
                        done += 1;
                    } else {
                        denied += 1;
                    }
                    let _ = CloseHandle(h);
                }
                Err(_) => denied += 1,
            }
        }
    }
    if denied > 0 {
        let _ = shell_open("taskkill.exe", Some(&format!("/F /IM \"{}\"", g.exe)), Some("runas"));
        return Ok(format!("Ended {done} of {} — asked for admin for the rest", g.pids.len()));
    }
    Ok(format!("Ended {} ({} process{})", pretty(&g.exe), done, if done == 1 { "" } else { "es" }))
}

/// Ask the app's windows to close (like clicking ×), so it can save first.
pub fn close(exe: &str) -> Result<String, String> {
    let l = exe.to_lowercase();
    let Some(g) = processes().into_iter().find(|g| g.exe.to_lowercase() == l) else { return Err(format!("{exe} isn't running")) };
    struct Ctx {
        pids: Vec<u32>,
        n: u32,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let c = unsafe { &mut *(lp.0 as *mut Ctx) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if c.pids.contains(&pid) && unsafe { IsWindowVisible(h) }.as_bool() && unsafe { GetWindow(h, GW_OWNER) }.map(|o| o.is_invalid()).unwrap_or(true) {
            let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            c.n += 1;
        }
        windows::core::BOOL(1)
    }
    let mut c = Ctx { pids: g.pids.clone(), n: 0 };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut Ctx as isize));
    }
    if c.n == 0 {
        Err(format!("{} has no open windows — use “kill {}” to force it", pretty(&g.exe), pretty(&g.exe).to_lowercase()))
    } else {
        Ok(String::new())
    }
}

/// CPU use per exe over a short sample (percent of the whole machine).
pub fn cpu_sample(ms: u64) -> Vec<(String, f64)> {
    fn times() -> HashMap<u32, (String, u64)> {
        let mut m = HashMap::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return m };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let pid = e.th32ProcessID;
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                    if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
                        m.insert(pid, (from_wide_buf(&e.szExeFile), t(k) + t(u)));
                    }
                    let _ = CloseHandle(h);
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        m
    }
    let a = times();
    let t0 = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(ms));
    let b = times();
    let wall = t0.elapsed().as_nanos() as f64 / 100.0; // 100 ns units
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    let mut per: HashMap<String, f64> = HashMap::new();
    for (pid, (exe, t)) in &b {
        if let Some((_, t0)) = a.get(pid) {
            *per.entry(exe.clone()).or_insert(0.0) += (t.saturating_sub(*t0)) as f64 / wall / cores * 100.0;
        }
    }
    let mut v: Vec<(String, f64)> = per.into_iter().filter(|(_, p)| *p >= 0.1).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v
}

// ---------------------------------------------------------------- provider

pub struct ServicesProvider;

fn verb_and_rest(text: &str) -> Option<(&'static str, &str)> {
    let t = text.trim();
    let l = t.to_lowercase();
    for (p, v) in [
        ("kill ", "kill"),
        ("force quit ", "kill"),
        ("end task ", "kill"),
        ("end ", "kill"),
        ("terminate ", "kill"),
        ("убий ", "kill"),
        ("close ", "close"),
        ("quit ", "close"),
        ("затвори ", "close"),
        ("restart service ", "restart"),
        ("restart ", "restart"),
        ("start service ", "start"),
        ("start ", "start"),
        ("stop service ", "stop"),
        ("stop ", "stop"),
        ("services ", "service"),
        ("service ", "service"),
        ("svc ", "service"),
    ] {
        if l.starts_with(p) {
            return Some((v, t[p.len()..].trim()));
        }
    }
    None
}

impl Provider for ServicesProvider {
    fn name(&self) -> &'static str {
        "services"
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None && q.prefix.is_none() && q.text.chars().count() >= 3
    }
    fn search(&self, q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let l = q.text.trim().to_lowercase();
        // lists
        if ["top ram", "top memory", "memory usage", "ram usage", "what's using memory", "whats using memory", "what's using ram", "processes", "running apps", "памет"].contains(&l.as_str()) {
            for (i, g) in processes().iter().filter(|g| !PROTECTED.contains(&g.exe.to_lowercase().as_str())).take(10).enumerate() {
                let name = pretty(&g.exe);
                out.push(
                    SearchResult::new(format!("proc:{}", g.exe.to_lowercase()), format!("{name} — {}", mb(g.mem)), Category::System)
                        .sub(format!("{} · {} process{} · Enter: end it (asks first)", g.exe, g.pids.len(), if g.pids.len() == 1 { "" } else { "es" }))
                        .score(0.95 - i as f64 * 0.01)
                        .icon(Icon::Glyph('\u{E950}'))
                        .action(Action::SetQuery(format!("kill {}", g.exe.trim_end_matches(".exe"))))
                        .with(format!("Close {name} (lets it save)"), Action::Do { op: "close".into(), arg: g.exe.clone() })
                        .with(format!("End {name} now"), Action::Do { op: "kill".into(), arg: g.exe.clone() })
                        .not_learnable(),
                );
            }
            out.push(task_manager_row());
            return out;
        }
        if l == "services" || l == "service" {
            out.push(
                SearchResult::new("svc:msc", "Services", Category::System)
                    .sub("services.msc · type “service <name>” to start/stop one here")
                    .score(0.9)
                    .icon(Icon::Glyph('\u{E912}'))
                    .action(Action::Run { target: "services.msc".into(), args: None }),
            );
            return out;
        }
        let Some((verb, rest)) = verb_and_rest(&q.text) else { return out };
        if rest.chars().count() < 2 {
            return out;
        }
        let sub_q = Query::parse(rest, Filter::None);
        if verb == "kill" || verb == "close" {
            let mut hits: Vec<(f64, ProcGroup)> = processes()
                .into_iter()
                .filter(|g| !PROTECTED.contains(&g.exe.to_lowercase().as_str()))
                .filter_map(|g| {
                    let s = sub_q.score(&pretty(&g.exe)).max(sub_q.score(&g.exe));
                    (s >= 0.6).then_some((s, g))
                })
                .collect();
            hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.mem.cmp(&a.1.mem)));
            for (s, g) in hits.into_iter().take(4) {
                let name = pretty(&g.exe);
                let n = g.pids.len();
                let r = if verb == "kill" {
                    SearchResult::new(format!("kill:{}", g.exe.to_lowercase()), format!("End {name}"), Category::Actions)
                        .sub(format!("{} · {n} process{} · {} · force-quits, unsaved work is lost · Enter twice", g.exe, if n == 1 { "" } else { "es" }, mb(g.mem)))
                        .action(Action::Do { op: "kill".into(), arg: g.exe.clone() })
                        .confirm()
                        .with(format!("Close {name} (lets it save)"), Action::Do { op: "close".into(), arg: g.exe.clone() })
                } else {
                    SearchResult::new(format!("close:{}", g.exe.to_lowercase()), format!("Close {name}"), Category::Actions)
                        .sub(format!("{} · asks its windows to close, like clicking ×", g.exe))
                        .action(Action::Do { op: "close".into(), arg: g.exe.clone() })
                        .with(format!("End {name} now (force)"), Action::Do { op: "kill".into(), arg: g.exe.clone() })
                };
                // you typed the verb: an explicit command
                out.push(r.score(0.97 + 0.03 * s).icon(Icon::Glyph(if verb == "kill" { '\u{E711}' } else { '\u{E8BB}' })).not_learnable());
            }
            return out;
        }
        // services
        let mut hits: Vec<(f64, Service)> = services()
            .into_iter()
            .filter_map(|s| {
                let sc = sub_q.score(&s.display).max(sub_q.score(&s.name));
                (sc >= 0.6).then_some((sc, s))
            })
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (sc, s) in hits.into_iter().take(5) {
            let op = match verb {
                "start" | "stop" | "restart" => verb,
                _ => {
                    if s.running {
                        "restart"
                    } else {
                        "start"
                    }
                }
            };
            let title = format!("{} {}", capital(op), s.display);
            out.push(
                SearchResult::new(format!("svc:{}:{op}", s.name.to_lowercase()), title, Category::System)
                    .sub(format!("Service {} · {} · asks for admin", s.name, s.state))
                    .score(if verb == "service" { 0.9 * sc } else { 0.97 + 0.03 * sc })
                    .icon(Icon::Glyph('\u{E912}'))
                    .action(Action::Do { op: format!("svc_{op}"), arg: s.name.clone() })
                    .with(format!("Start {}", s.display), Action::Do { op: "svc_start".into(), arg: s.name.clone() })
                    .with(format!("Stop {}", s.display), Action::Do { op: "svc_stop".into(), arg: s.name.clone() })
                    .with(format!("Restart {}", s.display), Action::Do { op: "svc_restart".into(), arg: s.name.clone() })
                    .with("Open Services", Action::Run { target: "services.msc".into(), args: None })
                    .not_learnable(),
            );
        }
        out
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn task_manager_row() -> SearchResult {
    SearchResult::new("proc:taskmgr", "Task Manager", Category::System)
        .sub("Ctrl+Shift+Esc")
        .score(0.3)
        .icon(Icon::Glyph('\u{E9D9}'))
        .action(Action::Run { target: "taskmgr.exe".into(), args: None })
}

/// `top cpu` needs a short measurement, so it runs with the slow providers.
pub struct CpuProvider;

impl Provider for CpuProvider {
    fn name(&self) -> &'static str {
        "cpu"
    }
    fn slow(&self) -> bool {
        true
    }
    fn accepts(&self, q: &Query) -> bool {
        q.filter == Filter::None
            && ["top cpu", "cpu usage", "cpu", "what's using cpu", "whats using cpu", "what's slowing my pc", "процесор"].contains(&q.text.trim().to_lowercase().as_str())
    }
    fn search(&self, _q: &Query, _c: &AtomicBool) -> Vec<SearchResult> {
        let mut out = Vec::new();
        let sample = cpu_sample(400);
        let total: f64 = sample.iter().filter(|(e, _)| !e.eq_ignore_ascii_case("System Idle Process")).map(|(_, p)| p).sum();
        out.push(
            SearchResult::new("cpu:total", format!("CPU {:.0}% busy", total.min(100.0)), Category::System)
                .sub(format!("{} threads", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0)))
                .score(0.99)
                .icon(Icon::Glyph('\u{E950}'))
                .action(Action::Run { target: "taskmgr.exe".into(), args: None })
                .not_learnable(),
        );
        for (i, (exe, p)) in sample.iter().filter(|(e, _)| !e.eq_ignore_ascii_case("System Idle Process")).take(8).enumerate() {
            out.push(
                SearchResult::new(format!("cpu:{}", exe.to_lowercase()), format!("{} — {p:.1}%", pretty(exe)), Category::System)
                    .sub(format!("{exe} · Enter: end it (asks first)"))
                    .score(0.95 - i as f64 * 0.01)
                    .icon(Icon::Glyph('\u{E950}'))
                    .action(Action::SetQuery(format!("kill {}", exe.trim_end_matches(".exe"))))
                    .not_learnable(),
            );
        }
        out.push(task_manager_row());
        out
    }
}

