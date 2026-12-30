//! Is a newer OpenFayth available? Asked once at the start, in the background, with the system's own `curl`.
//!
//! This file only reads the address of the latest release: nothing about the player or the game is sent, nothing is installed.
//! Without `curl` or without internet, nothing is shown. OpenFayth Setup uses it too. The update of the game itself, on the
//! player's yes, is in `self_update.rs`.
use std::sync::OnceLock;

/// Version of these sources: the one of OpenFayth Setup (see its test).
pub const VERSION: &str = "1.3.5";
/// Redirects to `.../releases/tag/setup-v<version>`.
pub const PAGE: &str = "https://github.com/mugigi/OpenFayth/releases/latest";

static NEWER: OnceLock<Option<String>> = OnceLock::new();

/// The newer version found, if any.
pub fn newer() -> Option<&'static str> { NEWER.get()?.as_deref() }

/// Asks in the background; `then` is called if there is a newer version.
pub fn ask(then: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        // Trials without internet: the address that GitHub would have given.
        let address = std::env::var("FFX_TEST_UPDATE").ok().or_else(latest);
        let _ = NEWER.set(address.and_then(|a| newer_in(&a, VERSION)));
        if newer().is_some() { then(); }
    });
}

fn latest() -> Option<String> {
    let mut curl = std::process::Command::new("curl");
    certificates(&mut curl);
    curl.args(["-sI", "-m", "10", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }, "-w", "%{redirect_url}", PAGE]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        curl.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    String::from_utf8(curl.output().ok()?.stdout).ok()
}

/// Linux handhelds often have `curl` but no list of certificates, without which it refuses every secure address. They get the
/// usual one (Mozilla's, see `certificates/cacert.pem`), written in the game's folder. Elsewhere, the system's list is used.
pub fn certificates(curl: &mut std::process::Command) {
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        const LIST: &str = include_str!("../certificates/cacert.pem");
        let Some(file) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("cacert.pem"))) else { return };
        // Written again if it is missing, cut short or older.
        if std::fs::read(&file).is_ok_and(|kept| kept == LIST.as_bytes()) || std::fs::write(&file, LIST).is_ok() { curl.arg("--cacert").arg(&file); }
    }
    #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
    let _ = curl;
}

/// "1.2.10" -> [1, 2, 10]; anything else is refused, since this text ends up on the screen.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn newer_in(address: &str, current: &str) -> Option<String> {
    let found = numbers(address.trim().rsplit_once("/setup-v")?.1)?;
    (found > numbers(current)?).then(|| found.map(|n| n.to_string()).join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let page = |v: &str| format!("https://github.com/mugigi/OpenFayth/releases/tag/setup-v{v}");
        assert_eq!(newer_in(&page("1.2.10"), "1.2.9").as_deref(), Some("1.2.10"));
        assert_eq!(newer_in(&page("2.0.0\n"), "1.9.9").as_deref(), Some("2.0.0"));
        for (v, current) in [("1.2.5", "1.2.5"), ("1.2.4", "1.2.5"), ("1.3", "1.2.5"), ("9.9.9-<b>", "1.2.5"), ("", "1.2.5")] { assert_eq!(newer_in(&page(v), current), None); }
        assert_eq!(newer_in("", "1.2.5"), None);
        assert!(numbers(VERSION).is_some());
    }
}
