//! Puts everything a build needs after a copy of the setup program. Run by the release workflow, not by players;
//! the downloads happen here. Needs `git`, `cargo` (for `cargo vendor`, which finds the licences) and `curl`.
//!
//! openfayth-pack --repo <folder> --setup <openfayth-setup> --host <linux-x86_64|windows-x86_64|macos-aarch64> --out <file>
//!                --engines <folder with <target>/<program>> --shell <apk> [--work <folder>] [--level 0-9]

use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use openfayth_setup::make::Target;
use openfayth_setup::payload;
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const RUST: &str = "1.99.1";
const RUST_MANIFEST: &str = "https://static.rust-lang.org/dist/channel-rust-1.99.1.toml";
const TARGETS: [&str; 5] = ["aarch64-apple-darwin", "x86_64-pc-windows-gnu", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-linux-android"];
const SDL_WINDOWS: (&str, &str) = (
    "https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/SDL2-2.32.10-win32-x64.zip",
    "6cf9706eefd0a4a06dc764007934d428afaf029fabdd408a9e646048c91e18fb",
);
/// SDL2 for Linux, built for glibc 2.28, from the pysdl2-dll package (the official sources, compiled).
const SDL_LINUX: (&str, &str) = (
    "https://files.pythonhosted.org/packages/2b/1c/91fb667c3968b420de5dd76e840259b44b876b6fc84c5889151633fcc06e/pysdl2_dll-2.32.10-py2.py3-none-manylinux_2_28_x86_64.whl",
    "1e6139e3ce832d95d8376b77f4c9288bef34d6b131f844f2a5fcc8873ce8e6da",
);
/// SDL2 for macOS 11 and later, from the same package.
const SDL_MAC: (&str, &str) = (
    "https://files.pythonhosted.org/packages/5e/cb/356315a7a30dff1d6b155d70c5293043fa683c52aae2eda236bab163081f/pysdl2_dll-2.32.10-py2.py3-none-macosx_11_0_universal2.whl",
    "5ccbd89cd2a032f4ac890606dfe5c33874c0e5e909b2e667438ad7d7fc7fcc5d",
);
const SDL_LICENCE: (&str, &str) = (
    "https://raw.githubusercontent.com/libsdl-org/SDL/release-2.32.10/LICENSE.txt",
    "97f35b302b361680ec1e891e95d2d52097bb95abff361434916d99dc1305f127",
);

struct Host {
    rust: &'static str,
    zig_url: &'static str,
    zig_sha256: &'static str,
}

fn host(name: &str) -> Option<Host> {
    match name {
        "linux-x86_64" => Some(Host {
            rust: "x86_64-unknown-linux-gnu",
            zig_url: "https://ziglang.org/download/0.13.0/zig-linux-x86_64-0.13.0.tar.xz",
            zig_sha256: "d45312e61ebcc48032b77bc4cf7fd6915c11fa16e4aad116b66c9468211230ea",
        }),
        // The GNU flavour of Rust: no Microsoft linker is needed.
        "windows-x86_64" => Some(Host {
            rust: "x86_64-pc-windows-gnu",
            zig_url: "https://ziglang.org/download/0.13.0/zig-windows-x86_64-0.13.0.zip",
            zig_sha256: "d859994725ef9402381e557c60bb57497215682e355204d754ee3df75ee3c158",
        }),
        "macos-aarch64" => Some(Host {
            rust: "aarch64-apple-darwin",
            zig_url: "https://ziglang.org/download/0.13.0/zig-macos-aarch64-0.13.0.tar.xz",
            zig_sha256: "46fae219656545dfaf4dce12fb4e8685cec5b51d721beee9389ab4194d43394c",
        }),
        _ => None,
    }
}

fn sha256(file: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(file)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn run(command: &mut Command) -> Result<()> {
    println!("==> {command:?}");
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{command:?}: {status}").into());
    }
    Ok(())
}

/// Downloads `url` into `folder` and checks its SHA-256.
fn download(folder: &Path, url: &str, expected: &str) -> Result<PathBuf> {
    let file = folder.join(url.rsplit('/').next().unwrap_or("download"));
    if !file.is_file() {
        run(Command::new("curl").args(["-sSfL", "--retry", "3", "-o"]).arg(&file).arg(url))?;
    }
    let got = sha256(&file)?;
    if got != expected {
        fs::remove_file(&file)?;
        return Err(format!("{url}: SHA-256 is {got}, expected {expected}").into());
    }
    Ok(file)
}

/// `url` and `hash` of a package of the Rust release manifest.
fn component(manifest: &str, package: &str, target: &str) -> Result<(String, String)> {
    let header = format!("[pkg.{package}.target.{target}]");
    let mut lines = manifest.lines().skip_while(|l| *l != header).skip(1).take_while(|l| !l.starts_with('['));
    let section: Vec<&str> = lines.by_ref().collect();
    let value = |key: &str| {
        let prefix = format!("{key} = \"");
        section.iter().find_map(|l| l.strip_prefix(&prefix)?.strip_suffix('"')).map(str::to_string)
    };
    match (value("url"), value("hash")) {
        (Some(url), Some(hash)) => Ok((url, hash)),
        _ => Err(format!("{package} for {target} is not in the manifest").into()),
    }
}

/// Unpacks a `.tar.gz` or `.tar.xz` into `out`, without its first `skip` folders.
fn untar(archive: &Path, out: &Path, skip: usize) -> Result<()> {
    let file = File::open(archive)?;
    let reader: Box<dyn Read> = if archive.extension().is_some_and(|e| e == "xz") {
        Box::new(liblzma::read::XzDecoder::new(file))
    } else {
        Box::new(flate2::read::GzDecoder::new(file))
    };
    let mut tar = tar::Archive::new(reader);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let kept: PathBuf = path.components().skip(skip).collect();
        // Folders above the files, and the lists of the Rust installer.
        if kept.as_os_str().is_empty() || kept == Path::new("manifest.in") {
            continue;
        }
        if kept.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("{}: unexpected path {}", archive.display(), path.display()).into());
        }
        let target = out.join(kept);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        entry.unpack(&target)?;
    }
    Ok(())
}

/// Copies from a zip the files that `keep` names (their path below `out`).
fn unzip(archive: &Path, out: &Path, keep: impl Fn(&Path) -> Option<PathBuf>) -> Result<usize> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    let mut count = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(path) = entry.enclosed_name() else { return Err(format!("{}: unexpected path", archive.display()).into()) };
        let Some(kept) = keep(&path).filter(|_| entry.is_file()) else { continue };
        let target = out.join(kept);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        io::copy(&mut entry, &mut File::create(target)?)?;
        count += 1;
    }
    Ok(count)
}

/// The sources the game is built from: only files that git knows.
fn copy_sources(repo: &Path, out: &Path) -> Result<()> {
    let list = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "-z", "--", "Cargo.toml", "crates", "data", "tools/templates", "LICENSE", "LICENSES", "CREDITS.md"])
        .output()?;
    if !list.status.success() {
        return Err("git ls-files failed".into());
    }
    let mut count = 0;
    for name in list.stdout.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        let name = std::str::from_utf8(name)?;
        let target = out.join(name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(repo.join(name), target).map_err(|e| format!("{name}: {e}"))?;
        count += 1;
    }
    if count == 0 {
        return Err("no source file found: is --repo the OpenFayth repository?".into());
    }
    Ok(())
}

/// `cargo vendor` of the libraries of the engine, for their licences.
fn vendor(repo: &Path, folder: &Path) -> Result<()> {
    run(Command::new("cargo")
        .args(["vendor", "--locked", "--versioned-dirs", "--manifest-path"])
        .arg(repo.join("game").join("Cargo.toml"))
        .arg(folder))
}

struct Options {
    repo: PathBuf,
    setup: PathBuf,
    host: String,
    out: PathBuf,
    work: PathBuf,
    level: u32,
    /// Application shell for Android (`android/build_apk.sh --shell`).
    shell: PathBuf,
    /// The engines compiled beforehand (`openfayth-setup --engine`): `<target>/<program>`.
    engines: PathBuf,
}

fn options() -> Option<Options> {
    let (mut repo, mut setup, mut host, mut out, mut work, mut shell, mut engines, mut level) = (None, None, None, None, None, None, None, 6);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let value = args.next()?;
        match a.as_str() {
            "--repo" => repo = Some(PathBuf::from(value)),
            "--setup" => setup = Some(PathBuf::from(value)),
            "--host" => host = Some(value),
            "--out" => out = Some(PathBuf::from(value)),
            "--shell" => shell = Some(PathBuf::from(value)),
            "--engines" => engines = Some(PathBuf::from(value)),
            "--work" => work = Some(PathBuf::from(value)),
            "--level" => level = value.parse().ok().filter(|&l| l <= 9)?,
            _ => return None,
        }
    }
    let out = out?;
    let work = work.unwrap_or_else(|| out.with_extension("pack"));
    Some(Options { repo: repo?, setup: setup?, host: host?, out, work, level, shell: shell?, engines: engines? })
}

fn pack(o: &Options) -> Result<()> {
    let host = host(&o.host).ok_or("unknown --host")?;
    let (downloads, content) = (o.work.join("downloads"), o.work.join("content"));
    if content.exists() {
        fs::remove_dir_all(&content)?;
    }
    fs::create_dir_all(&downloads)?;
    fs::create_dir_all(&content)?;

    let source = content.join("src");
    copy_sources(&o.repo, &source)?;
    let quick = content.join(payload::QUICK);
    for target in [Target::Windows, Target::Linux, Target::Handheld, Target::Android, Target::Mac] {
        // A game for a Mac is only made on a Mac.
        if target == Target::Mac && !o.host.starts_with("macos") {
            continue;
        }
        let folder = quick.join("engines").join(target.name());
        fs::create_dir_all(&folder)?;
        let engine = o.engines.join(target.name()).join(target.program());
        fs::copy(&engine, folder.join(target.program())).map_err(|e| format!("{}: {e}", engine.display()))?;
    }
    let libraries = o.work.join("vendor");
    if libraries.exists() {
        fs::remove_dir_all(&libraries)?;
    }
    vendor(&o.repo, &libraries)?;

    // Rust: the compiler and Cargo of this computer, the standard library of every system.
    let manifest = downloads.join(format!("channel-rust-{RUST}.toml"));
    let sum = downloads.join(format!("channel-rust-{RUST}.toml.sha256"));
    run(Command::new("curl").args(["-sSfL", "--retry", "3", "-o"]).arg(&manifest).arg(RUST_MANIFEST))?;
    run(Command::new("curl").args(["-sSfL", "--retry", "3", "-o"]).arg(&sum).arg(format!("{RUST_MANIFEST}.sha256")))?;
    if !fs::read_to_string(&sum)?.starts_with(&sha256(&manifest)?) {
        return Err("the Rust release manifest does not match its SHA-256".into());
    }
    let manifest = fs::read_to_string(manifest)?;
    let mut parts = vec![("rustc", host.rust), ("cargo", host.rust), ("rust-std", host.rust)];
    parts.extend(TARGETS.iter().filter(|&&t| t != host.rust).map(|&t| ("rust-std", t)));
    for (package, target) in parts {
        let (url, hash) = component(&manifest, package, target)?;
        let archive = download(&downloads, &url, &hash)?;
        // <package>-<version>-<target>/<component>/<files>
        untar(&archive, &content.join("rust"), 2)?;
        fs::remove_file(archive)?;
    }

    let archive = download(&downloads, host.zig_url, host.zig_sha256)?;
    let zig = content.join("zig");
    if archive.extension().is_some_and(|e| e == "zip") {
        unzip(&archive, &zig, |p| Some(p.components().skip(1).collect()))?;
    } else {
        untar(&archive, &zig, 1)?;
    }
    fs::remove_file(archive)?;

    // The SDL2 libraries: a computer of one system can build the game of the other.
    let licences = quick.join("licences");
    let archive = download(&downloads, SDL_WINDOWS.0, SDL_WINDOWS.1)?;
    let n = unzip(&archive, &quick, |p| (p == Path::new("SDL2.dll")).then(|| PathBuf::from("sdl2/windows/SDL2.dll")))?;
    let archive = download(&downloads, SDL_LINUX.0, SDL_LINUX.1)?;
    let m = unzip(&archive, &quick, |p| {
        (p == Path::new("sdl2dll/dll/libSDL2-2.0.so")).then(|| PathBuf::from("sdl2/linux/libSDL2-2.0.so.0"))
    })?;
    let archive = download(&downloads, SDL_MAC.0, SDL_MAC.1)?;
    let k = unzip(&archive, &quick, |p| {
        (p == Path::new("sdl2dll/dll/SDL2.framework/Versions/A/SDL2")).then(|| PathBuf::from("sdl2/macos/libSDL2.dylib"))
    })?;
    if (n, m, k) != (1, 1, 1) {
        return Err("SDL2 was not found in its archives".into());
    }
    let licence = download(&downloads, SDL_LICENCE.0, SDL_LICENCE.1)?;
    fs::create_dir_all(&licences)?;
    fs::copy(licence, licences.join("SDL2-zlib.txt"))?;
    fs::copy(zig.join("LICENSE"), licences.join("Zig-MIT.txt"))?;
    for name in ["LICENSE", "CREDITS.md"] {
        fs::copy(source.join(name), licences.join(name))?;
    }
    for entry in fs::read_dir(source.join("LICENSES"))? {
        let entry = entry?;
        fs::copy(entry.path(), licences.join(entry.file_name()))?;
    }
    // The licences of the Rust libraries of the engine go with the game.
    for entry in fs::read_dir(&libraries)? {
        let entry = entry?;
        for file in fs::read_dir(entry.path())? {
            let file = file?;
            let name = file.file_name().to_string_lossy().to_ascii_uppercase();
            if ["LICENSE", "LICENCE", "COPYING", "NOTICE"].iter().any(|p| name.starts_with(p)) && file.file_type()?.is_file() {
                let folder = licences.join("libraries").join(entry.file_name());
                fs::create_dir_all(&folder)?;
                fs::copy(file.path(), folder.join(file.file_name()))?;
            }
        }
    }

    fs::remove_dir_all(libraries)?;

    fs::create_dir_all(quick.join("android"))?;
    fs::copy(&o.shell, quick.join("android/shell.apk"))?;

    println!("==> compressing");
    let length = payload::append(&o.setup, &content, &o.out, o.level)?;
    println!("{}: payload of {} MB", o.out.display(), length / 1_000_000);
    fs::remove_dir_all(content)?;
    Ok(())
}

fn main() -> ExitCode {
    let Some(options) = options() else {
        eprintln!("usage: openfayth-pack --repo <folder> --setup <program> --host <linux-x86_64|windows-x86_64|macos-aarch64> --shell <apk> --engines <folder> --out <file> [--work <folder>] [--level 0-9]");
        return ExitCode::from(1);
    };
    match pack(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_entries() {
        let manifest = "[pkg.cargo.target.t]\navailable = true\nurl = \"u\"\nhash = \"h\"\nxz_url = \"x\"\n\n[pkg.rustc.target.t]\nurl = \"v\"\n";
        assert_eq!(component(manifest, "cargo", "t").unwrap(), ("u".into(), "h".into()));
        assert!(component(manifest, "rustc", "t").is_err());
    }
}
