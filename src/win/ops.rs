//! Runs `Action::Do { op, arg }` on a background thread. Returns a message for a notification
//! (empty = nothing worth saying) or an error.

use super::*;

pub fn run(op: &str, arg: &str) -> Result<String, String> {
    util::com_init_mta();
    match op {
        "everything" => {
            everything::open_search(arg);
            Ok(String::new())
        }
        "wiztree" => tools::open_wiztree(arg),
        "geek" => tools::open_geek(arg == "store"),
        "uninstall" => programs::uninstall(arg),
        "svc_start" => services::control_service("start", arg),
        "svc_stop" => services::control_service("stop", arg),
        "svc_restart" => services::control_service("restart", arg),
        "kill" => services::kill(arg),
        "close" => services::close(arg),
        "restart_explorer" => {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill.exe").args(["/F", "/IM", "explorer.exe"]).creation_flags(0x0800_0000).status();
            std::thread::sleep(std::time::Duration::from_millis(600));
            // the new Explorer hands its environment to everything the Start menu opens
            environ::refresh();
            let _ = std::process::Command::new("explorer.exe").spawn();
            Ok("Windows Explorer restarted".into())
        }
        "audio" => devices::set_output(arg),
        "volume" => devices::set_volume(arg),
        "brightness" => devices::set_brightness(arg),
        "plan" => devices::set_plan(arg),
        "wifi_connect" => sysinfo::wifi_connect(arg),
        "startup" => terminal::set_startup(arg),
        "public_ip" => sysinfo::public_ip(),
        "save_key" => {
            let k = arg.trim();
            if !(k.starts_with("sk-") && k.len() > 20) {
                return Err("That doesn't look like an OpenRouter key (they start with sk-or-)".into());
            }
            creds::save(creds::OPENROUTER, k)?;
            Ok("OpenRouter key saved in Windows Credential Manager. Type “use openrouter” to answer ai: with it.".into())
        }
        "forget_key" => Ok(if creds::delete(creds::OPENROUTER) { "OpenRouter key removed".into() } else { "There was no OpenRouter key".into() }),
        "reveal" => {
            actions::reveal_path(arg);
            Ok(String::new())
        }
        "admin" => {
            if util::shell_open(arg, None, Some("runas")) {
                Ok(String::new())
            } else {
                Err("Cancelled".into())
            }
        }
        "copy" => {
            util::set_clipboard_text(arg);
            Ok(String::new())
        }
        _ => Err(format!("unknown operation {op}")),
    }
}
