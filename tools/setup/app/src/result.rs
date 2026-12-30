//! The folder of the game: engine, game code library, SDL2, launcher, licences, and the disc image if asked.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::make::{self, Job, Target};

const LAUNCH_SH: &str = include_str!("../launchers/launch.sh");
/// Size of one part of a split disc image, the same as `split -b 2000M`.
const PART: u64 = 2000 << 20;

/// The application for Android, and the key that signs it.
pub const APK: &str = "OpenFayth.apk";
const APK_KEY: &str = "android-signing.key";

pub fn launcher_name(target: Target) -> &'static str {
    match target {
        Target::Windows => "OpenFayth.exe",
        Target::Linux => "OpenFayth",
        Target::Handheld => "launch.sh",
        Target::Android => APK,
        Target::Mac => "OpenFayth.app",
    }
}

/// The program inside the application of a Mac.
const MAC_PROGRAM: &str = "OpenFayth.app/Contents/MacOS/OpenFayth";
const MAC_INFO: &str = include_str!("../launchers/Info.plist");

/// The start script of the handhelds. On a computer, the program is started by itself.
fn handheld_launcher(keep_logs: bool) -> String {
    LAUNCH_SH.replace("\r\n", "\n").replace("@LOGS@", if keep_logs { "1" } else { "0" })
}

/// `openfayth.ini`: what the program reads when it is started by itself (game/ffx-play/src/direct_start.rs).
fn start_settings(iso: Option<&Path>, keep_logs: bool) -> String {
    let disc = iso.and_then(Path::to_str).unwrap_or("game.iso");
    format!("# OpenFayth. Your disc image:\ndisc={disc}\n# 1: keep a log of each run in this folder, to help the project. 0: write none.\nkeep_logs={}\n", u8::from(keep_logs))
}

fn readme(job: &Job) -> String {
    let start = match job.target {
        Target::Windows => "Double-click OpenFayth.exe.\r\nA graphics card with a Vulkan driver is required.",
        Target::Mac => "Double-click OpenFayth. Keep it in this folder: its files are beside it.",
        Target::Linux => "Double-click OpenFayth, or run ./OpenFayth in a terminal.",
        Target::Handheld => {
            "Copy this folder to your handheld and start launch.sh from it.\nThe handheld needs a 64-bit ARM Linux with \
             SDL2 and OpenGL ES.\nHold Select to open the menu, where you can also quit."
        }
        Target::Android => {
            "Copy OpenFayth.apk and your disc image to your phone or tablet (64-bit ARM, Android 8 or later), then open\n\
             OpenFayth.apk there. Android asks to allow the installation. In the application, choose your disc image, then Play.\n\
             Files language-*.bin and japanese-voices.bin, if any, are copied to the phone too and added in Settings.\n\
             Keep android-signing.key: with it, a game built again in this folder installs over this one and keeps your saves."
        }
    };
    let disc = if job.target == Target::Android {
        "The application copies the disc image into its own folder: about 4.5 GB must be free for that copy."
    } else if job.copy_disc {
        "The disc image is in this folder."
    } else if job.target == Target::here() && job.target != Target::Handheld {
        "The game remembers where your disc image is (openfayth.ini). If you move it, copy it here."
    } else {
        "Copy your disc image into this folder, named game.iso (on a FAT32 card, in parts game.iso.001, game.iso.002...)."
    };
    format!(
        "OpenFayth\n=========\n\n{start}\n\n{disc}\n\nSaves are written in this folder.\n\n\
         This game was built from your own disc: keep it to yourself, never share this folder.\n\
         The licences of OpenFayth and of the libraries it uses are in the folder \"licences\".\n"
    )
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copies the disc image to `game.iso`, or to `game.iso.001`... in parts of `part` bytes.
fn copy_disc(iso: &Path, out: &Path, part: Option<u64>, cancel: &AtomicBool) -> io::Result<()> {
    let mut source = File::open(iso)?;
    let size = source.metadata()?.len();
    let whole = out.join("game.iso");
    // Already the file in place (the game folder holds the disc image itself): copying would empty it.
    if part.is_none() && fs::canonicalize(&whole).ok().is_some_and(|w| Some(w) == fs::canonicalize(iso).ok()) {
        return Ok(());
    }
    // Parts left by an earlier copy would be read after the new ones.
    for n in 1..100 {
        let _ = fs::remove_file(out.join(format!("game.iso.{n:03}")));
    }
    let part = part.filter(|&p| size > p);
    if part.is_some() {
        let _ = fs::remove_file(&whole);
    }
    let mut buffer = vec![0; 4 << 20];
    let count = part.map_or(1, |p| size.div_ceil(p));
    for n in 1..=count {
        let path = match part {
            Some(_) => out.join(format!("game.iso.{n:03}")),
            None => whole.clone(),
        };
        let mut file = File::create(&path)?;
        let mut left = part.unwrap_or(size);
        while left > 0 {
            if cancel.load(Ordering::Relaxed) {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(io::Error::other("cancelled"));
            }
            let want = left.min(buffer.len() as u64) as usize;
            let read = source.read(&mut buffer[..want])?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
            left -= read as u64;
        }
    }
    Ok(())
}

/// `library`: the game code library to put beside the engine, None to keep the one already there (never on Android,
/// where both are inside the application). `disc`: identity of the disc it was built from.
pub fn assemble(job: &Job, payload: &Path, library: Option<&Path>, disc: &str, cancel: &AtomicBool) -> io::Result<()> {
    let out = &job.out;
    let quick = payload.join(crate::payload::QUICK);
    let engine = quick.join("engines").join(job.target.name()).join(job.target.program());
    // Written again last: a folder left half done is built again.
    match fs::remove_file(out.join(make::INFO)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if let Some(library) = library.filter(|_| job.target != Target::Android) {
        fs::copy(library, out.join(job.target.library()))?;
    }
    match job.target {
        Target::Android => {
            let library = library.ok_or_else(|| io::Error::other("no game code library"))?;
            crate::apk::build(&quick.join("android/shell.apk"), &engine, library, job.keep_logs, &out.join(APK_KEY), &out.join(APK))?
        }
        Target::Handheld => drop(fs::copy(engine, out.join(job.target.program()))?),
        Target::Mac => {
            let program = out.join(MAC_PROGRAM);
            fs::create_dir_all(program.parent().expect("a folder"))?;
            // Never written in place: macOS remembers the signature of the file it has already run.
            match fs::remove_file(&program) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            fs::copy(engine, program)?;
            fs::write(out.join("OpenFayth.app/Contents/Info.plist"), MAC_INFO.replace("@VERSION@", env!("CARGO_PKG_VERSION")))?;
        }
        Target::Windows | Target::Linux => {
            fs::copy(engine, out.join(launcher_name(job.target)))?;
            // What the versions before 1.2.2 wrote for the same purpose.
            for old in [job.target.program(), "play.bat", "play.sh"] {
                let _ = fs::remove_file(out.join(old));
            }
        }
    }
    match job.target {
        Target::Windows => drop(fs::copy(quick.join("sdl2/windows/SDL2.dll"), out.join("SDL2.dll"))?),
        Target::Linux => drop(fs::copy(quick.join("sdl2/linux/libSDL2-2.0.so.0"), out.join("libSDL2-2.0.so.0"))?),
        Target::Mac => drop(fs::copy(quick.join("sdl2/macos/libSDL2.dylib"), out.join("libSDL2.dylib"))?),
        // The handheld has its own SDL2, and the application shell holds one.
        Target::Handheld | Target::Android => {}
    }
    copy_folder(&quick.join("licences"), &out.join("licences"))?;
    let remembered = job.iso.as_deref().filter(|_| job.target == Target::here() && !job.copy_disc);
    let remembered = remembered.map(std::path::absolute).transpose()?;
    let script = out.join(if job.target == Target::Mac { MAC_PROGRAM } else { launcher_name(job.target) });
    if matches!(job.target, Target::Windows | Target::Linux | Target::Mac) {
        fs::write(out.join("openfayth.ini"), start_settings(remembered.as_deref(), job.keep_logs))?;
    }
    if job.target == Target::Handheld {
        fs::write(&script, handheld_launcher(job.keep_logs))?;
    }
    #[cfg(unix)]
    if job.target != Target::Android {
        use std::os::unix::fs::PermissionsExt as _;
        for file in [script, out.join(job.target.program())] {
            // A FAT32 card has no permissions: not an error.
            let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o755));
        }
    }
    let mut readme = readme(job);
    if job.target == Target::Windows {
        readme = readme.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    fs::write(out.join("README.txt"), readme)?;
    if let Some(iso) = job.iso.as_deref().filter(|_| job.copy_disc) {
        copy_disc(iso, out, job.split.then_some(PART), cancel)?;
    }
    fs::write(out.join(make::INFO), make::game_info(job.target, disc))
}

/// Starts the game built for this computer.
pub fn play(out: &Path, target: Target) -> io::Result<Child> {
    let mut command = if target == Target::Handheld {
        let mut c = Command::new("/bin/sh");
        c.arg(out.join(launcher_name(target)));
        c
    } else if target == Target::Mac {
        let mut c = Command::new("/usr/bin/open");
        c.arg(out.join(launcher_name(target)));
        c
    } else {
        Command::new(out.join(launcher_name(target)))
    };
    command.current_dir(out);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE: the program closes its own console
    }
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_decides_about_logs() {
        for keep in [true, false] {
            let n = if keep { "1" } else { "0" };
            assert!(handheld_launcher(keep).contains(&format!("KEEP_LOGS={n}")) && !handheld_launcher(keep).contains("@LOGS@"));
            assert!(start_settings(None, keep).ends_with(&format!("keep_logs={n}\n")));
        }
        assert!(start_settings(Some(Path::new("C:\\100%\\é.iso")), false).contains("\ndisc=C:\\100%\\é.iso\n"));
    }

    #[test]
    fn a_disc_image_is_split() {
        let out = std::env::temp_dir().join(format!("openfayth split {}", std::process::id()));
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("in"), b"0123456789").unwrap();
        copy_disc(&out.join("in"), &out, Some(4), &AtomicBool::new(false)).unwrap();
        for (n, text) in [(1, "0123"), (2, "4567"), (3, "89")] {
            assert_eq!(fs::read_to_string(out.join(format!("game.iso.{n:03}"))).unwrap(), text);
        }
        assert!(!out.join("game.iso").exists());
        fs::remove_dir_all(out).unwrap();
    }
}
