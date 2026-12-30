//! Disc image not found: the player shows where it is, in the file window of the system, and the place is kept in
//! `openfayth.ini`.
use std::path::{Path, PathBuf};

/// Text in the language of the system. `ui_text::pick` would settle the language of the game, that only the disc tells.
fn pick([french, english, german, italian, spanish]: [&'static str; 5]) -> &'static str {
    match system_language().as_str() { "fr" => french, "de" => german, "it" => italian, "es" => spanish, _ => english }
}

#[cfg(windows)]
fn system_language() -> String {
    #[link(name = "kernel32")]
    extern "system" { fn GetUserDefaultUILanguage() -> u16; }
    // SAFETY: no argument. The low ten bits are the language, without the country.
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff { 0x0c => "fr", 0x07 => "de", 0x10 => "it", 0x0a => "es", _ => "en" }.into()
}

/// An application opened from the desktop of a Mac gets no language in its environment.
#[cfg(target_os = "macos")]
fn system_language() -> String {
    let answer = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLocale"]).output();
    answer.map(|a| String::from_utf8_lossy(&a.stdout).chars().take(2).collect()).unwrap_or_default()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_language() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())).unwrap_or_default().chars().take(2).collect()
}

/// The chosen disc image; `None`: the player gave up, or this system has no file window.
pub fn ask() -> Option<PathBuf> {
    let title = pick(["Où est l'image du disque de Final Fantasy X (.iso) ?", "Where is the Final Fantasy X disc image (.iso)?", "Wo ist das Disc-Image von Final Fantasy X (.iso)?",
        "Dov'è l'immagine del disco di Final Fantasy X (.iso)?", "¿Dónde está la imagen del disco de Final Fantasy X (.iso)?"]);
    let again = pick(["Ce fichier n'est pas un disque reconnu. Choisissez l'image de Final Fantasy X (.iso)", "This file is not a known disc. Choose the Final Fantasy X image (.iso)", "Unbekannte Disc. Bitte das Image von Final Fantasy X wählen (.iso)",
        "Disco non riconosciuto. Scegli l'immagine di Final Fantasy X (.iso)", "Disco no reconocido. Elige la imagen de Final Fantasy X (.iso)"]);
    let mut question = title;
    loop {
        let file = window(question, true)?;
        if ffx_assets::language_pack::disc_language(&file).is_some() { return Some(file); }
        question = again;
    }
}

/// Any file, for the import of a save.
pub fn any_file(title: &str) -> Option<PathBuf> { window(title, false) }

/// Whether this system can show a file window: not the handhelds, nor Android from inside the game.
pub fn has_window() -> bool {
    if cfg!(any(windows, target_os = "macos")) { return true; }
    let found = |program: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()));
    !cfg!(target_os = "android") && (found("zenity") || found("kdialog"))
}

/// Text of the settings file with the new place of the disc image; every other line stays.
pub fn with_disc(text: &str, disc: &Path) -> String {
    let line = format!("disc={}", disc.display());
    let mut found = false;
    let mut lines: Vec<&str> = Vec::new();
    for l in text.lines() {
        if l.trim_start_matches('\u{feff}').split_once('=').is_some_and(|(name, _)| name.trim() == "disc") {
            if !std::mem::replace(&mut found, true) { lines.push(&line); }
        } else { lines.push(l); }
    }
    if !found { lines.push(&line); }
    lines.join("\n") + "\n"
}

/// The file window of the system; `discs`: shows the disc images only.
#[cfg(windows)]
fn window(title: &str, discs: bool) -> Option<PathBuf> {
    use std::{ffi::{c_void, OsString}, os::windows::ffi::OsStringExt as _};
    /// `OPENFILENAMEW`.
    #[repr(C)]
    struct Request {
        size: u32, owner: *mut c_void, instance: *mut c_void, filter: *const u16, custom_filter: *mut u16, custom_filter_size: u32, filter_index: u32,
        file: *mut u16, file_size: u32, file_title: *mut u16, file_title_size: u32, first_folder: *const u16, title: *const u16, flags: u32,
        file_offset: u16, extension_offset: u16, extension: *const u16, custom: isize, hook: *const c_void, template: *const u16, reserved: *mut c_void, reserved_2: u32, flags_2: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" { fn GetOpenFileNameW(request: *mut Request) -> i32; }
    const EXPLORER: u32 = 0x8_0000;
    const FILE_MUST_EXIST: u32 = 0x1000;
    const PATH_MUST_EXIST: u32 = 0x800;
    const KEEP_CURRENT_FOLDER: u32 = 8;
    const HIDE_READ_ONLY: u32 = 4;
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (title, filter) = (wide(title), wide(if discs { "Final Fantasy X (*.iso)\0*.iso;*.ISO;*.001\0*.*\0*.*\0" } else { "*.*\0*.*\0" }));
    let mut file = vec![0u16; 4096];
    let null = std::ptr::null_mut::<c_void>();
    let mut request = Request { size: std::mem::size_of::<Request>() as u32, owner: null, instance: null, filter: filter.as_ptr(), custom_filter: std::ptr::null_mut(), custom_filter_size: 0, filter_index: 1,
        file: file.as_mut_ptr(), file_size: file.len() as u32, file_title: std::ptr::null_mut(), file_title_size: 0, first_folder: std::ptr::null(), title: title.as_ptr(),
        flags: EXPLORER | FILE_MUST_EXIST | PATH_MUST_EXIST | KEEP_CURRENT_FOLDER | HIDE_READ_ONLY,
        file_offset: 0, extension_offset: 0, extension: std::ptr::null(), custom: 0, hook: std::ptr::null(), template: std::ptr::null(), reserved: null, reserved_2: 0, flags_2: 0 };
    // SAFETY: every pointer is null or stays valid during the call; the sizes are those of the buffers.
    if unsafe { GetOpenFileNameW(&mut request) } == 0 { return None; }
    let n = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    let file = PathBuf::from(OsString::from_wide(&file[..n]));
    Some(if discs { whole(file) } else { file })
}

#[cfg(target_os = "macos")]
fn window(title: &str, discs: bool) -> Option<PathBuf> {
    // The title is given as an argument: nothing in it is read as a script.
    let script = "on run argv\nactivate\nPOSIX path of (choose file with prompt (item 1 of argv))\nend run";
    let answer = std::process::Command::new("/usr/bin/osascript").args(["-e", script, title]).output().ok()?;
    let file = String::from_utf8(answer.stdout).ok()?;
    let file = file.trim_end_matches('\n');
    (answer.status.success() && !file.is_empty()).then(|| if discs { whole(file.into()) } else { file.into() })
}

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
fn window(title: &str, discs: bool) -> Option<PathBuf> {
    // The file window of the desktop: GNOME and most others, then KDE.
    let kinds = if discs { "*.iso *.ISO *.001" } else { "*" };
    let filter = format!("--file-filter={kinds}");
    let windows: [(&str, &[&str]); 2] = [("zenity", &["--file-selection", "--title", title, &filter]), ("kdialog", &["--title", title, "--getopenfilename", ".", kinds])];
    for (program, arguments) in windows {
        let Ok(answer) = std::process::Command::new(program).args(arguments).stderr(std::process::Stdio::null()).output() else { continue };
        let file = String::from_utf8(answer.stdout).unwrap_or_default();
        let file = file.trim_end_matches('\n');
        return (answer.status.success() && !file.is_empty()).then(|| if discs { whole(file.into()) } else { file.into() });
    }
    None
}

#[cfg(target_os = "android")]
fn window(_: &str, _: bool) -> Option<PathBuf> { None }

/// Image in parts (`game.iso.001`...): the game takes the name without the number.
#[cfg(not(target_os = "android"))]
fn whole(file: PathBuf) -> PathBuf {
    if file.extension().is_some_and(|e| e == "001") { file.with_extension("") } else { file }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_kept_in_the_settings() {
        let disc = Path::new("D:\\My games\\é.iso");
        assert_eq!(with_disc("\u{feff}disc=old.iso\r\nkeep_logs=1\r\n", disc), "disc=D:\\My games\\é.iso\nkeep_logs=1\n");
        assert_eq!(with_disc("# note\nkeep_logs=0", disc), "# note\nkeep_logs=0\ndisc=D:\\My games\\é.iso\n");
        assert_eq!(with_disc("", disc), "disc=D:\\My games\\é.iso\n");
        #[cfg(not(target_os = "android"))]
        assert_eq!((whole("a/game.iso.001".into()), whole("a/b.iso".into())), ("a/game.iso".into(), "a/b.iso".into()));
    }
}
