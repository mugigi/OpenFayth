//! Start by a double-click on the program, without any script: the place of the disc image and the choice
//! about logs are read from `openfayth.ini`, beside the program (written by OpenFayth Setup).
use std::path::{Path, PathBuf};

pub const FILE: &str = "openfayth.ini";

#[derive(Debug, Default, PartialEq)]
struct Start { disc: Option<PathBuf>, keep_logs: bool }

fn parse(text: &str) -> Start {
    let mut start = Start::default();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim().trim_matches('"');
        match name.trim() {
            "disc" if !value.is_empty() => start.disc = Some(value.into()),
            "keep_logs" => start.keep_logs = value == "1",
            _ => {}
        }
    }
    start
}

/// The path to give to the game, if the image is there, whole or in parts (`game.iso.001`...).
fn present(path: PathBuf) -> Option<PathBuf> {
    let mut first_part = path.clone().into_os_string();
    first_part.push(".001");
    (path.is_file() || Path::new(&first_part).is_file()).then_some(path)
}

/// The disc image of the settings, or game.iso, or any .iso file of the folder.
fn find_disc(folder: &Path, chosen: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = chosen.and_then(|p| present(folder.join(p))).or_else(|| present(folder.join("game.iso"))) { return Some(p); }
    let mut images: Vec<_> = std::fs::read_dir(folder).ok()?.flatten().map(|f| f.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso"))).collect();
    images.sort();
    images.into_iter().next()
}

/// The folder of the game: that of the program, or on a Mac the one where the application is.
pub fn folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let inside = program.parent()?;
    if cfg!(target_os = "macos") && inside.ends_with("Contents/MacOS") { return inside.ancestors().nth(3).map(Path::to_path_buf); }
    Some(inside.to_path_buf())
}

/// To call first in `main`. Does nothing when a script, a test or the Android application already gave the disc image.
pub fn prepare() -> Result<(), String> {
    if cfg!(target_os = "android") || std::env::var_os("FFX_ISO").is_some() || std::env::args_os().len() > 1 { return Ok(()); }
    let Some(folder) = folder() else { return Ok(()) };
    let start = parse(&std::fs::read_to_string(folder.join(FILE)).unwrap_or_default());
    // Saves, settings and SDL2 are in the folder of the game.
    std::env::set_current_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let sdl = folder.join(if cfg!(target_os = "macos") { "libSDL2.dylib" } else { "libSDL2-2.0.so.0" });
    if std::env::var_os("FFX_PLAY_SDL").is_none() && sdl.is_file() { std::env::set_var("FFX_PLAY_SDL", sdl); }
    let disc = match find_disc(&folder, start.disc) {
        Some(disc) => disc,
        None => {
            let disc = crate::disc_choice::ask().ok_or_else(|| format!("Disc image not found. Copy it into this folder, named game.iso:\n{}", folder.display()))?;
            // Not kept (folder that cannot be written): the game starts all the same, and asks again next time.
            let text = std::fs::read_to_string(folder.join(FILE)).unwrap_or_default();
            if let Err(e) = std::fs::write(folder.join(FILE), crate::disc_choice::with_disc(&text, &disc)) { eprintln!("PLAY {FILE}: {e}"); }
            disc
        }
    };
    std::env::set_var("FFX_ISO", disc);
    std::env::set_var("FFX_KEEP_LOGS", if start.keep_logs { "1" } else { "0" });
    // Same first picture size as the scripts (then the menu of the game decides).
    for (name, value) in [("FFX_NATIVE_SCALE", "720"), ("FFX_PLAY_STATS_STDOUT", "1")] {
        if std::env::var_os(name).is_none() { std::env::set_var(name, value); }
    }
    output(start.keep_logs);
    Ok(())
}

/// Messages go to a dated file if the player agreed, else nowhere.
fn output(keep_logs: bool) {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let nowhere = if cfg!(windows) { "NUL".to_string() } else { "/dev/null".to_string() };
    let name = if keep_logs { format!("log_{seconds}.txt") } else { nowhere };
    if let Ok(file) = std::fs::OpenOptions::new().write(true).create(true).truncate(keep_logs).open(name) { redirect(file); }
}

#[cfg(unix)]
fn redirect(file: std::fs::File) {
    use std::os::fd::IntoRawFd as _;
    extern "C" { fn dup2(from: i32, to: i32) -> i32; }
    let fd = file.into_raw_fd();
    // SAFETY: `fd` was just opened and stays open for the whole life of the process.
    unsafe { dup2(fd, 1); dup2(fd, 2); }
}

#[cfg(windows)]
fn redirect(file: std::fs::File) {
    use std::os::windows::io::IntoRawHandle as _;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetStdHandle(which: u32, handle: *mut std::ffi::c_void) -> i32;
        fn FreeConsole() -> i32;
    }
    let handle = file.into_raw_handle();
    // SAFETY: the handle was just opened and is never closed. -11 and -12: standard output and errors.
    // The console window that Windows opened for the double-click has nothing left to show.
    unsafe { SetStdHandle(-11i32 as u32, handle.cast()); SetStdHandle(-12i32 as u32, handle.cast()); FreeConsole(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_disc() {
        let s = parse("\u{feff}# comment\r\ndisc = C:\\My games\\é = 1.iso\r\nkeep_logs=1\r\n");
        assert_eq!(s, Start { disc: Some("C:\\My games\\é = 1.iso".into()), keep_logs: true });
        assert_eq!(parse("disc=\n"), Start::default());
        let d = std::env::temp_dir().join(format!("openfayth_direct_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(find_disc(&d, None), None);
        std::fs::write(d.join("other.ISO"), "").unwrap();
        assert_eq!(find_disc(&d, Some("missing.iso".into())), Some(d.join("other.ISO")));
        std::fs::write(d.join("game.iso.001"), "").unwrap();
        assert_eq!(find_disc(&d, None), Some(d.join("game.iso")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
