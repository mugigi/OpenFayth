//! One-click update of the program (Windows, Linux, handheld), on the player's yes only: the archive of the release for this
//! system is downloaded with the system's `curl`, checked, unpacked in memory and written beside the program as `.new`, then
//! swapped with it. The program that installs stays, hidden, until the new one has shown a picture, else puts `.old` back.
//! On the handheld, where `launch.sh` owns the screen, the player starts the game again and the script does the putting back.
use crate::{save_states, ui_text::pick, update};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "../../../tools/setup/generator/src/sha256.rs"]
mod sha256;

const RELEASES: &str = "https://github.com/mugigi/OpenFayth/releases/download/setup-v";
/// Name of the program in the archive of a release.
const MEMBER: &str = if cfg!(windows) { "ffx-play.exe" } else { "ffx-play" };
const INFO: &str = "engine.txt";
const LARGEST: u64 = 256 << 20;
/// How long the previous version waits for the new one.
const PATIENCE: Duration = Duration::from_secs(30);
/// Set for the first start of a new version, and for the previous one put back.
const TRIAL: &str = "FFX_UPDATE_TRIAL";
const FAILED: &str = "FFX_UPDATE_FAILED";
/// The game cannot start itself again: it is installed, and the player starts it.
pub const BY_HAND: bool = cfg!(all(target_os = "linux", target_arch = "aarch64"));

/// Name of this system in the releases; `None` where there is no update from the game.
fn system() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) { Some("windows") }
    else if cfg!(all(target_os = "linux", target_arch = "x86_64")) { Some("linux") }
    else if cfg!(all(target_os = "macos", target_arch = "aarch64")) { Some("macos") }
    else if BY_HAND { Some("handheld") }
    else { None }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Failure { Download, Damaged, Folder }

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Failure::Download => pick(["Téléchargement impossible. Rien n'a été modifié.", "The download failed. Nothing was changed.", "Download fehlgeschlagen. Nichts wurde geändert.", "Download non riuscito. Nulla è stato modificato.", "La descarga ha fallado. No se ha cambiado nada."]),
            Failure::Damaged => pick(["Fichier reçu incorrect. Rien n'a été modifié.", "The file received is wrong. Nothing was changed.", "Fehlerhafte Datei empfangen. Nichts wurde geändert.", "File ricevuto errato. Nulla è stato modificato.", "El archivo recibido es erróneo. No se ha cambiado nada."]),
            Failure::Folder => pick(["Écriture impossible dans le dossier du jeu.", "The game folder cannot be written.", "Der Spielordner ist schreibgeschützt.", "Impossibile scrivere nella cartella del gioco.", "No se puede escribir en la carpeta del juego."]),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Idle, /** Percentage. */ Downloading(u8), /** Written beside the program. */ Ready, Failed(Failure) }

/// The line of `engines.txt` for one system.
#[derive(Clone, PartialEq, Debug)]
struct Entry { size: u64, hash: String }

struct Start { program: Option<PathBuf>, arguments: Vec<OsString>, variables: Vec<(OsString, OsString)>, folder: Option<PathBuf>, trial: bool, failed: bool }

static START: OnceLock<Start> = OnceLock::new();
static OFFER: OnceLock<(&str, Entry)> = OnceLock::new();
static STATE: Mutex<State> = Mutex::new(State::Idle);

/// To call first in `main`, before anything changes the environment or the current folder: the restart uses them.
pub fn startup() {
    let [trial, failed] = [TRIAL, FAILED].map(|name| { let set = std::env::var_os(name).is_some(); std::env::remove_var(name); set });
    let _ = START.set(Start { program: std::env::current_exe().ok(), arguments: std::env::args_os().skip(1).collect(), variables: std::env::vars_os().collect(),
        folder: std::env::current_dir().ok(), trial, failed });
}

fn program() -> Option<&'static Path> { START.get()?.program.as_deref() }

/// First start of a new version: it must end at once if it cannot run.
pub fn on_trial() -> bool { START.get().is_some_and(|s| s.trial) }

/// The newer version that the menu can install.
pub fn offered() -> Option<&'static str> { OFFER.get().map(|o| o.0) }

pub fn state() -> State { *STATE.lock().unwrap() }

fn set(state: State) { *STATE.lock().unwrap() = state; }

/// Trials: a test can show the line of the menu in each of its states.
#[cfg(test)]
pub fn pretend(state: State) {
    let _ = OFFER.set(("9.99.99", Entry { size: 1, hash: String::new() }));
    set(state);
}

/// Message of the title screen.
pub fn notice() -> Option<String> {
    if START.get().is_some_and(|s| s.failed) {
        return Some(pick(["La mise à jour a échoué : la version précédente a été remise", "The update did not work, the previous version was put back",
            "Update fehlgeschlagen, die vorherige Version wurde wiederhergestellt", "Aggiornamento non riuscito: ripristinata la versione precedente",
            "La actualización falló: se ha restaurado la versión anterior"]).into());
    }
    let text = if offered().is_some() {
        pick(["OpenFayth {v} disponible : à installer depuis le menu", "OpenFayth {v} is available: install it from the menu", "OpenFayth {v} verfügbar: im Menü installieren",
            "OpenFayth {v} disponibile: installalo dal menu", "OpenFayth {v} disponible: instálalo desde el menú"])
    } else {
        pick(["Mise à jour disponible : OpenFayth {v}", "Update available: OpenFayth {v}", "Update verfügbar: OpenFayth {v}", "Aggiornamento disponibile: OpenFayth {v}",
            "Actualización disponible: OpenFayth {v}"])
    };
    Some(text.replace("{v}", offered().or_else(update::newer)?))
}

/// Once a newer version is known (background thread): can this program be replaced, or is the Setup needed?
pub fn look() {
    let (Some(system), Some(version), Some(_)) = (system(), update::newer(), program()) else { return };
    let Some(list) = fetch(version, "engines.txt", 1 << 16, &|_| {}) else { return };
    if let Some(entry) = entry(&String::from_utf8_lossy(&list), system, game_abi::ABI_VERSION) { let _ = OFFER.set((version, entry)); }
}

/// `name interface size sha256`: the line of `system`, if its interface is ours.
fn entry(list: &str, system: &str, interface: u32) -> Option<Entry> {
    let mut fields = list.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.first() == Some(&system))?.into_iter().skip(1);
    let (theirs, size, hash) = (fields.next()?.parse::<u32>().ok()?, fields.next()?.parse::<u64>().ok()?, fields.next()?);
    let valid = theirs == interface && (1..=LARGEST).contains(&size) && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && fields.next().is_none();
    valid.then(|| Entry { size, hash: hash.to_ascii_lowercase() })
}

/// A file of the release, `largest` bytes at most. Trials without internet: `FFX_TEST_UPDATE_FROM` is a folder that holds them.
fn fetch(version: &str, file: &str, largest: u64, progress: &dyn Fn(u64)) -> Option<Vec<u8>> {
    if let Some(folder) = std::env::var_os("FFX_TEST_UPDATE_FROM") {
        return read_within(std::fs::File::open(Path::new(&folder).join(file)).ok()?, largest, progress);
    }
    let mut curl = Command::new("curl");
    crate::update::certificates(&mut curl);
    curl.args(["--proto", "=https", "--proto-redir", "=https", "-sSfL", "--connect-timeout", "20", "--speed-limit", "1", "--speed-time", "60", "--max-filesize", &largest.to_string()])
        .arg(format!("{RELEASES}{version}/{file}")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        curl.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = curl.spawn().ok()?;
    let data = read_within(child.stdout.take()?, largest, progress);
    if data.is_none() { let _ = child.kill(); }
    child.wait().ok()?.success().then_some(data?)
}

fn read_within(mut from: impl Read, largest: u64, progress: &dyn Fn(u64)) -> Option<Vec<u8>> {
    let (mut data, mut piece) = (Vec::new(), [0; 1 << 16]);
    loop {
        match from.read(&mut piece) {
            Ok(0) => return Some(data),
            Ok(n) if (data.len() + n) as u64 <= largest => data.extend_from_slice(&piece[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            _ => return None,
        }
        progress(data.len() as u64);
    }
}

/// The two files of an archive: plain files with exactly these names, once each, and nothing else.
fn untar(tar: &[u8], names: [&str; 2]) -> Option<[Vec<u8>; 2]> {
    let mut found: [Option<Vec<u8>>; 2] = [None, None];
    let mut at = 0;
    loop {
        let header = tar.get(at..at + 512)?;
        if header.iter().all(|&b| b == 0) { break; }
        let name = header[..100].split(|&b| b == 0).next()?;
        let slot = names.iter().position(|n| n.as_bytes() == name)?;
        // A regular file, without the folder prefix of the longer names.
        if !matches!(header[156], 0 | b'0') || &header[257..262] == b"ustar" && header[262] == 0 && header[345] != 0 || found[slot].is_some() { return None; }
        let size = std::str::from_utf8(&header[124..136]).ok()?;
        let size = usize::try_from(u64::from_str_radix(size.trim_matches(|c| c == ' ' || c == '\0'), 8).ok()?).ok()?;
        let data = tar.get(at + 512..(at + 512).checked_add(size)?)?;
        found[slot] = Some(data.to_vec());
        at += 512 + size.next_multiple_of(512);
    }
    let [a, b] = found;
    Some([a?, b?])
}

fn hex(data: &[u8]) -> String { sha256::sha256(data).iter().map(|b| format!("{b:02x}")).collect() }

/// The new program, if the archive is the one announced and holds what was announced.
fn unpack(archive: &[u8], entry: &Entry, version: &str, interface: u32) -> Option<Vec<u8>> {
    if archive.len() as u64 != entry.size || hex(archive) != entry.hash { return None; }
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(archive).take(LARGEST + 1).read_to_end(&mut tar).ok()?;
    if tar.len() as u64 > LARGEST { return None; }
    let [program, info] = untar(&tar, [MEMBER, INFO])?;
    let info = std::str::from_utf8(&info).ok()?;
    let value = |name: &str| info.lines().find_map(|l| l.split_once('=').filter(|p| p.0 == name).map(|p| p.1.trim()));
    let right = value("version") == Some(version) && value("interface") == Some(&interface.to_string()) && value("sha256") == Some(&hex(&program));
    right.then_some(program)
}

/// `<program>.<end>`, beside it.
fn beside(program: &Path, end: &str) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(".");
    name.push(end);
    name.into()
}

/// Writes `<program>.new`, with the permissions of the program, down to the disc.
fn stage(program: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = beside(program, "new");
    let written = (|| {
        let permissions = std::fs::metadata(program)?.permissions();
        let mut file = std::fs::File::create(&new)?;
        file.write_all(bytes)?;
        // A FAT32 card has no permissions: not an error.
        let _ = file.set_permissions(permissions);
        file.sync_all()
    })();
    if written.is_err() { let _ = std::fs::remove_file(&new); }
    written
}

/// `.new` takes the place of the program, which becomes `.old` (Windows allows that for a running program).
fn swap(program: &Path) -> io::Result<()> {
    let (new, old) = (beside(program, "new"), beside(program, "old"));
    std::fs::metadata(&new)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old)?;
    std::fs::rename(&new, program).inspect_err(|_| { let _ = std::fs::rename(&old, program); })
}

/// The player said yes: downloads and writes `.new`, in the background.
pub fn download() {
    let (Some(&(version, ref entry)), Some(system), Some(program)) = (OFFER.get(), system(), program()) else { return };
    {
        let mut state = STATE.lock().unwrap();
        if matches!(*state, State::Downloading(_) | State::Ready) { return; }
        *state = State::Downloading(0);
    }
    std::thread::spawn(move || {
        let percent = |n: u64| set(State::Downloading((n * 100 / entry.size).min(99) as u8));
        let done = fetch(version, &format!("engine-{system}.tar.gz"), entry.size, &percent).ok_or(Failure::Download)
            .and_then(|a| unpack(&a, entry, version, game_abi::ABI_VERSION).ok_or(Failure::Damaged))
            .and_then(|bytes| stage(program, &bytes).map_err(|e| { eprintln!("UPDATE: {e}"); Failure::Folder }));
        match done {
            Ok(()) => {
                eprintln!("UPDATE: {version} downloaded");
                set(State::Ready);
                save_states::announce(pick(["Mise à jour prête : voir le menu", "Update ready: see the menu", "Update bereit: siehe Menü", "Aggiornamento pronto: vedi il menu", "Actualización lista: ver el menú"]));
            }
            Err(f) => {
                eprintln!("UPDATE: {f:?}");
                set(State::Failed(f));
                save_states::announce(pick(["Échec de la mise à jour", "Update failed", "Update fehlgeschlagen", "Aggiornamento fallito", "La actualización falló"]));
            }
        }
    });
}

/// Puts the downloaded program in place. `false`: nothing changed, the state says why.
pub fn install() -> bool {
    let Some(program) = program() else { return false };
    // Read by launch.sh if the new version cannot start.
    let done = if BY_HAND { std::fs::write(beside(program, "trial"), "").and_then(|()| swap(program)) } else { swap(program) };
    if let Err(e) = &done {
        eprintln!("UPDATE: not installed: {e}");
        set(State::Failed(Failure::Folder));
    }
    done.is_ok()
}

/// After `install`, the game closed: starts the new version and waits until it shows a picture; if it fails before, puts the
/// previous one back and starts it.
pub fn restart() {
    let (Some(start), Some(program)) = (START.get(), program()) else { return };
    let command = |variable: &str| {
        let mut c = Command::new(program);
        c.args(&start.arguments).env_clear().envs(start.variables.iter().map(|(n, v)| (n, v))).env_remove("FFX_SNAPSHOT_LOAD").env_remove("FFX_ENGINE_NORMALS_RAM").env(variable, "1");
        if let Some(folder) = &start.folder { c.current_dir(folder); }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console; the game has its own window.
        }
        c
    };
    watch(program, command(TRIAL), command(FAILED), PATIENCE);
}

fn watch(program: &Path, mut new: Command, mut previous: Command, patience: Duration) {
    let started = beside(program, "started");
    let _ = std::fs::remove_file(&started);
    let failed = match new.spawn() {
        Err(e) => { eprintln!("UPDATE: the new version cannot be started: {e}"); true }
        Ok(mut child) => {
            let since = Instant::now();
            loop {
                if started.exists() || since.elapsed() >= patience { break false; }
                if let Ok(Some(end)) = child.try_wait() { break !end.success() && !started.exists(); }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    if !failed { return; }
    eprintln!("UPDATE: the new version failed, the previous one is put back");
    if let Err(e) = std::fs::rename(beside(program, "old"), program).and_then(|()| previous.spawn().map(drop)) { eprintln!("UPDATE: {e}"); }
}

/// The first picture is on screen: says so to the previous version if it waits, then removes what an update left.
pub fn started() {
    let Some(program) = program() else { return };
    let trial = on_trial();
    let _ = std::fs::remove_file(beside(program, "trial"));
    if trial { let _ = std::fs::write(beside(program, "started"), ""); }
    std::thread::spawn(move || {
        // Time for the previous version to read the signal and end: Windows keeps the file of a running program.
        if trial { std::thread::sleep(Duration::from_secs(3)); }
        for _ in 0..60 {
            match std::fs::remove_file(beside(program, "old")) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_secs(1)),
                _ => break,
            }
        }
        let _ = std::fs::remove_file(beside(program, "started"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Under the build folder, not the system's temporary one.
    fn folder(name: &str) -> PathBuf {
        let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../target"), PathBuf::from);
        let d = target.join(format!("update-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn tar(files: &[(&str, &[u8], u8)]) -> Vec<u8> {
        let mut t = Vec::new();
        for (name, data, kind) in files {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
            h[156] = *kind;
            h[257..265].copy_from_slice(b"ustar  \0");
            t.extend_from_slice(&h);
            t.extend_from_slice(data);
            t.resize(t.len().next_multiple_of(512), 0);
        }
        t.resize(t.len() + 1024, 0);
        t
    }

    fn archive(files: &[(&str, &[u8], u8)]) -> (Vec<u8>, Entry) {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&tar(files)).unwrap();
        let a = gz.finish().unwrap();
        let entry = Entry { size: a.len() as u64, hash: hex(&a) };
        (a, entry)
    }

    #[test]
    fn only_the_two_expected_files() {
        let names = ["ffx-play", INFO];
        let good: [(&str, &[u8], u8); 2] = [("ffx-play", b"program", b'0'), (INFO, b"text", b'0')];
        assert_eq!(untar(&tar(&good), names), Some([b"program".to_vec(), b"text".to_vec()]));
        for name in ["other", "../ffx-play", "./ffx-play", "/ffx-play", "a/../ffx-play"] {
            assert_eq!(untar(&tar(&[(name, b"x", b'0'), good[1]]), names), None, "{name}");
        }
        assert_eq!(untar(&tar(&[good[0]]), names), None);
        assert_eq!(untar(&tar(&[good[0], good[0], good[1]]), names), None);
        assert_eq!(untar(&tar(&[("ffx-play", b"", b'2'), good[1]]), names), None);
        assert_eq!(untar(&tar(&good)[..600], names), None);
    }

    #[test]
    fn the_list_of_engines() {
        let h = "a".repeat(64);
        let list = format!("windows 1 20 {h}\r\nlinux 2 30 {h}\nhandheld 1 0 {h}\nandroid 1 5 abc\n");
        assert_eq!(entry(&list, "windows", 1), Some(Entry { size: 20, hash: h.clone() }));
        assert_eq!(entry(&list, "linux", 2), Some(Entry { size: 30, hash: h }));
        for (system, interface) in [("linux", 1), ("handheld", 1), ("android", 1), ("other", 1)] { assert_eq!(entry(&list, system, interface), None, "{system}"); }
    }

    #[test]
    fn a_wrong_archive_is_refused() {
        let info = format!("version=9.0.0\ninterface=7\nsha256={}\n", hex(b"program"));
        let (a, e) = archive(&[(MEMBER, b"program", b'0'), (INFO, info.as_bytes(), b'0')]);
        assert_eq!(unpack(&a, &e, "9.0.0", 7).as_deref(), Some(&b"program"[..]));
        assert_eq!(unpack(&a, &e, "9.0.1", 7), None);
        assert_eq!(unpack(&a, &e, "9.0.0", 8), None);
        assert_eq!(unpack(&a, &Entry { hash: "0".repeat(64), ..e.clone() }, "9.0.0", 7), None);
        assert_eq!(unpack(&a, &Entry { size: e.size + 1, ..e }, "9.0.0", 7), None);
        let (a, e) = archive(&[(MEMBER, b"changed", b'0'), (INFO, info.as_bytes(), b'0')]);
        assert_eq!(unpack(&a, &e, "9.0.0", 7), None);
        assert_eq!(read_within(&b"12345"[..], 4, &|_| {}), None);
    }

    #[cfg(unix)]
    #[test]
    fn install_then_start_or_put_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = folder("install");
        let program = d.join("game");
        let previous = "#!/bin/sh\necho back > back\n";
        let run = |new: &str| {
            std::fs::write(&program, previous).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            stage(&program, new.as_bytes()).unwrap();
            swap(&program).unwrap();
            assert_eq!(std::fs::read_to_string(beside(&program, "old")).unwrap(), previous);
            assert_eq!(std::fs::metadata(&program).unwrap().permissions().mode() & 0o777, 0o755);
            // Through the shell: another test forking while the script is written would make it busy.
            let command = || { let mut c = Command::new("/bin/sh"); c.arg(&program).current_dir(&d); c };
            watch(&program, command(), command(), Duration::from_secs(20));
            std::fs::read_to_string(&program).unwrap()
        };
        assert!(run("#!/bin/sh\n: > game.started\nexit 1\n").contains("started"), "started well: kept");
        assert!(run("#!/bin/sh\nexit 0\n").contains("exit 0"), "closed without error: kept");
        assert_eq!(run("#!/bin/sh\nexit 3\n"), previous);
        for _ in 0..100 {
            if d.join("back").exists() { break; }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(d.join("back").exists() && !beside(&program, "old").exists());
        // Nothing downloaded: the program stays.
        assert!(swap(&program).is_err() && program.exists());
        assert!(stage(&d.join("missing/game"), b"x").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
