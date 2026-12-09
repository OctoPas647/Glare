//! Installing updates (decisions 155–157). `update::check` finds a newer GitHub release; with
//! "Install updates automatically" on (default) Glare installs it once the bar has been closed for
//! a minute and nothing of yours is running in it; otherwise (and always from the tray) it's one
//! click. `update::install` downloads + checks + swaps by renaming; the new Glare starts with
//! `--updated=<old pid>`, waits for this process to exit, removes `Glare.old.exe` and says so.

use super::*;

/// every 20 s while an update waits for Glare to be idle
pub(super) const T_AUTOUPDATE: usize = 15;
/// the bar has to have been closed this long before an automatic install
const IDLE: Duration = Duration::from_secs(60);

static UPDATING: AtomicBool = AtomicBool::new(false);

impl App {
    /// `WM_APP_UPDATE` found a newer version. `asked` = "Check for updates" was clicked.
    pub(super) fn on_update_found(&mut self, u: update::Update, asked: bool) {
        log(&format!("update: {} is out (this is {})", u.name, update::version()));
        let auto = crate::switches::with(|s| s.auto_update);
        self.update = Some(u.clone());
        if auto {
            // quietly, once Glare is idle (decision 156)
            unsafe {
                SetTimer(Some(self.hwnd), T_AUTOUPDATE, 20_000, None);
            }
        }
        if !auto || asked {
            let when = if auto { "click to install now, or it installs itself when Glare is idle" } else { "click to install, or use the tray menu" };
            system::notify(self.hwnd, "Glare update available", &format!("{} — {when}.", u.name));
            self.balloon = Balloon::Update;
        }
    }

    /// `T_AUTOUPDATE`: install now if the bar has been closed a minute and nothing of yours runs.
    pub(super) fn auto_update_tick(&mut self) {
        if self.update.is_none() || !crate::switches::with(|s| s.auto_update) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_AUTOUPDATE);
            }
            return;
        }
        let busy = self.visible
            || self.closing.is_some()
            || self.settings.is_some()
            || self.runner.running()
            || self.stream.as_ref().map(|s| s.running).unwrap_or(false)
            || self.last_closed.elapsed() < IDLE;
        if !busy {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_AUTOUPDATE);
            }
            self.install_update(false);
        }
    }

    /// Download, swap, start the new version, quit. `manual` = you asked (tray, notice, bar).
    pub(super) fn install_update(&mut self, manual: bool) {
        let Some(u) = self.update.clone() else { return };
        if UPDATING.swap(true, Ordering::AcqRel) {
            return;
        }
        if manual {
            self.hide();
            system::notify(self.hwnd, "Updating Glare", &format!("Downloading {}…", u.name));
        }
        log(&format!("update: installing {} ({})", u.name, if manual { "asked" } else { "automatically, Glare was idle" }));
        let hv = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new().name("glare-update".into()).spawn(move || {
            if !manual {
                qos::background();
            }
            let fail = |why: String| {
                log(&format!("update failed: {why}"));
                system::notify(HWND(hv as _), "Glare couldn't update", &why);
                UPDATING.store(false, Ordering::Release);
            };
            let target = match crate::catch::guarded("update", || update::install(&u, &log)) {
                Some(Ok(t)) => t,
                Some(Err(e)) => return fail(e),
                None => return fail("a bug in the updater (report saved)".into()),
            };
            match std::process::Command::new(&target).arg(format!("--updated={}", std::process::id())).spawn() {
                Ok(_) => {
                    log("update: started the new version; this one quits");
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hv as _)), WM_APP_QUIT, WPARAM(0), LPARAM(0));
                    }
                }
                Err(e) => {
                    let back = update::rollback();
                    fail(format!("the new version wouldn't start ({e}); {}", if back { "kept the current one" } else { "and the old one couldn't be restored" }));
                }
            }
        });
        if spawned.is_err() {
            UPDATING.store(false, Ordering::Release);
        }
    }
}

/// Start of a process launched by the updater: the old Glare is quitting. Wait for it (and end it
/// if it hangs on the way out), so this one gets the single-instance lock.
pub(super) fn wait_for_old(pid: u32) {
    wait_for_exit(pid, 15_000);
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
            if WaitForSingleObject(p, 0) != WAIT_OBJECT_0 {
                log(&format!("update: the old Glare (pid {pid}) didn't exit in 15 s; ending it"));
                let _ = TerminateProcess(p, 0);
                let _ = WaitForSingleObject(p, 3000);
            }
            let _ = CloseHandle(p);
        }
    }
}

/// After an update: say so, and remove the previous version in the background.
pub(super) fn finish_update(hwnd: HWND) {
    log(&format!("update: now running {}", update::version()));
    system::notify(hwnd, "Glare updated", &format!("You're on {} now.", update::version()));
    let _ = std::thread::Builder::new().name("glare-update".into()).spawn(|| {
        qos::background();
        update::remove_old();
    });
}
