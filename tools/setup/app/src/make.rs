//! A whole build: unpack, translate the game from the disc image, compile its code library, put it beside the engine
//! (compiled beforehand, see `build_engine`). A folder that already has the right library only gets the new engine.
//! Everything temporary stays in the work folder; the user's own Rust, Cargo or Zig settings are not read.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use sha2::Digest as _;

use crate::{extras, linker, payload, result};

/// Free space asked for a whole build, and when the work folder of a failed one is reused.
const SPACE_NEEDED: u64 = 5_000_000_000;
const SPACE_AGAIN: u64 = 1_500_000_000;
/// When only the engine is replaced.
const SPACE_UPDATE: u64 = 600_000_000;
/// File of the game folder that says what its game code library was built from.
pub const INFO: &str = "game-code.txt";
/// File that says a folder is one of our work folders: nothing else is ever deleted.
const MARKER: &str = "openfayth-work-folder.txt";
const MARKER_TEXT: &str = "Temporary files of OpenFayth Setup. This whole folder can be deleted.\n";
pub const LOG: &str = "setup-log.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Windows,
    Linux,
    Handheld,
    Android,
    /// Apple silicon.
    Mac,
}

impl Target {
    pub fn from_name(name: &str) -> Option<Target> {
        match name {
            "windows" => Some(Target::Windows),
            "linux" => Some(Target::Linux),
            "handheld" => Some(Target::Handheld),
            "android" => Some(Target::Android),
            "macos" => Some(Target::Mac),
            _ => None,
        }
    }

    /// The system of this computer.
    pub fn here() -> Target {
        if cfg!(windows) {
            Target::Windows
        } else if cfg!(target_os = "macos") {
            Target::Mac
        } else if cfg!(target_arch = "aarch64") {
            Target::Handheld
        } else {
            Target::Linux
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Target::Windows => "windows",
            Target::Linux => "linux",
            Target::Handheld => "handheld",
            Target::Android => "android",
            Target::Mac => "macos",
        }
    }

    /// The game code library, built from the player's disc (`program` is the engine).
    pub fn library(self) -> &'static str {
        match self {
            Target::Windows => "game_code.dll",
            Target::Mac => "libgame_code.dylib",
            _ => "libgame_code.so",
        }
    }

    pub fn triple(self) -> &'static str {
        match self {
            Target::Windows => "x86_64-pc-windows-gnu",
            Target::Linux => "x86_64-unknown-linux-gnu",
            Target::Handheld => "aarch64-unknown-linux-gnu",
            Target::Android => "aarch64-linux-android",
            Target::Mac => "aarch64-apple-darwin",
        }
    }

    fn zig(self) -> &'static str {
        match self {
            Target::Windows => "x86_64-windows-gnu",
            Target::Linux => "x86_64-linux-gnu.2.28",
            Target::Handheld => "aarch64-linux-gnu.2.28",
            // Known to the linker mode only (`linker::android_libraries`).
            Target::Android => "aarch64-linux-android",
            Target::Mac => "aarch64-macos.11.0",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Target::Windows => "ffx-play.exe",
            Target::Android => "libmain.so",
            _ => "ffx-play",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    /// None for a test build with empty game code.
    pub iso: Option<PathBuf>,
    pub target: Target,
    pub out: PathBuf,
    pub work: PathBuf,
    pub jobs: usize,
    pub stub: bool,
    pub copy_disc: bool,
    /// Copy the disc image in parts of 2000 MB (FAT32 memory cards).
    pub split: bool,
    /// Disc images the optional files come from: other languages, Japanese voices.
    pub extras: Vec<extras::Disc>,
    /// Only add those files to the game already in `out`.
    pub only_extras: bool,
    /// The player agrees to keep logs (of this build and of the game), to help the project.
    pub keep_logs: bool,
}

impl Job {
    pub fn new(iso: Option<PathBuf>, target: Target, out: PathBuf) -> Job {
        let out = std::path::absolute(&out).unwrap_or(out);
        let work = default_work(&out);
        Job { iso, target, out, work, jobs: default_jobs(), stub: false, copy_disc: false, split: false, extras: Vec::new(), only_extras: false, keep_logs: false }
    }

    pub fn log_file(&self) -> PathBuf {
        self.out.join(LOG)
    }
}

/// Inside the output folder; on Windows, at the root of its drive if that would make the paths too long.
fn default_work(out: &Path) -> PathBuf {
    let inside = out.join("work");
    if cfg!(windows) && inside.as_os_str().len() > 80 {
        if let Some(drive) = out.components().next() {
            return PathBuf::from(drive.as_os_str()).join("\\OpenFayth-work");
        }
    }
    inside
}

/// One compilation job for 2 GB of memory, at most one per processor.
fn default_jobs() -> usize {
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let by_memory = total_memory().map_or(2, |m| (m / 1_800_000_000).max(1) as usize);
    processors.min(by_memory)
}

#[cfg(target_os = "linux")]
fn total_memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

#[cfg(windows)]
fn total_memory() -> Option<u64> {
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total: u64,
        rest: [u64; 6],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus { length: std::mem::size_of::<MemoryStatus>() as u32, load: 0, total: 0, rest: [0; 6] };
    // SAFETY: the structure has the documented layout and its length is set.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.total)
}

#[cfg(target_os = "macos")]
fn total_memory() -> Option<u64> {
    extern "C" {
        fn sysctlbyname(name: *const std::ffi::c_char, old: *mut u64, size: *mut usize, new: *mut std::ffi::c_void, new_size: usize) -> i32;
    }
    let (mut bytes, mut size) = (0u64, 8usize);
    // SAFETY: a constant name; the value is written in `bytes`, whose size is given.
    (unsafe { sysctlbyname(c"hw.memsize".as_ptr(), &mut bytes, &mut size, std::ptr::null_mut(), 0) } == 0).then_some(bytes)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn total_memory() -> Option<u64> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Optional files; true if nothing else is to be done.
    Extras(f32, bool),
    Unpacking(f32),
    Translating(f32),
    /// Parts compiled, parts in all.
    Compiling(usize, usize),
    /// Only the engine is replaced.
    Updating(f32),
    Finishing,
}

impl Stage {
    /// Position on the whole bar.
    pub fn fraction(self) -> f32 {
        match self {
            Stage::Extras(f, true) => f,
            Stage::Extras(f, false) => 0.02 * f,
            Stage::Unpacking(f) => 0.02 + 0.08 * f,
            Stage::Translating(f) => 0.10 + 0.08 * f,
            Stage::Compiling(n, total) => 0.18 + 0.80 * n.min(total) as f32 / total.max(1) as f32,
            Stage::Updating(f) => 0.02 + 0.96 * f,
            Stage::Finishing => 0.99,
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Cancelled,
    /// Bytes needed, bytes free.
    NoSpace(u64, u64),
    NotWritable(String),
    /// The work folder holds files that are not ours.
    WorkNotEmpty(PathBuf),
    /// This program has no payload: it was not downloaded from a release.
    NotPacked,
    Unpack(String),
    Translate(String),
    Compile(String),
    Finish(String),
    Extras(extras::Failure),
}

/// Free bytes on the drive of `folder`, which may not exist yet.
pub fn free_space(folder: &Path) -> Option<u64> {
    folder.ancestors().find(|p| p.is_dir()).and_then(|p| fs4::available_space(p).ok())
}

pub fn game_info(target: Target, disc: &str) -> String {
    format!("interface={}\ntarget={}\ndisc={disc}\n", game_abi::ABI_VERSION, target.name())
}

/// The folder holds a library of this interface version for this system, from the disc `disc` (any disc if None).
fn has_library(job: &Job, disc: Option<&str>) -> bool {
    let info = fs::read_to_string(job.out.join(INFO)).unwrap_or_default();
    let matches = match disc {
        Some(disc) => info == game_info(job.target, disc),
        None => info.starts_with(&game_info(job.target, "").replace("disc=\n", "disc=")),
    };
    matches
        && match job.target {
            Target::Android => crate::apk::has_library(&job.out.join(result::APK)),
            _ => job.out.join(job.target.library()).is_file(),
        }
}

/// Cheap enough for each frame of the window: the disc is only compared when the build starts.
pub fn space_needed(job: &Job) -> u64 {
    space_for(job, !job.only_extras && has_library(job, None))
}

fn space_for(job: &Job, update: bool) -> u64 {
    let extras = job.extras.iter().map(|d| d.size).sum::<u64>();
    if job.only_extras {
        return extras + (64 << 20);
    }
    // Less is needed once the payload is unpacked (`OPENFAYTH_PAYLOAD_DIR`: see `unpack`).
    let unpacked = job.work.join(MARKER).is_file() || std::env::var_os("OPENFAYTH_PAYLOAD_DIR").is_some();
    let base = if update { SPACE_UPDATE } else if unpacked { SPACE_AGAIN } else { SPACE_NEEDED };
    let disc = job.iso.as_ref().filter(|_| job.copy_disc).and_then(|i| fs::metadata(i).ok()).map_or(0, |m| m.len());
    base + disc + extras
}

/// What tells the disc of a library again.
fn disc_identity(job: &Job) -> Result<String, Failure> {
    let Some(iso) = &job.iso else { return Ok("stub".into()) };
    let disc = openfayth_generator::check_disc(iso).map_err(|e| Failure::Translate(e.to_string()))?;
    Ok(format!("{} {}", disc.serial, disc.sha256))
}

/// Removes a work folder, only if it is one of ours.
pub fn remove_work(work: &Path) -> io::Result<()> {
    if !work.join(MARKER).is_file() {
        return Ok(());
    }
    fs::remove_dir_all(work)
}

fn prepare_work(job: &Job) -> Result<(), Failure> {
    let not_writable = |e: io::Error| Failure::NotWritable(e.to_string());
    let used = fs::read_dir(&job.work).map(|mut d| d.next().is_some()).unwrap_or(false);
    if (used && !job.work.join(MARKER).is_file()) || job.out.starts_with(&job.work) {
        return Err(Failure::WorkNotEmpty(job.work.clone()));
    }
    fs::create_dir_all(&job.work).map_err(not_writable)?;
    fs::write(job.work.join(MARKER), MARKER_TEXT).map_err(not_writable)
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    Ok(())
}

/// Does the whole job; returns the folder of the game. The work folder is removed on success and on
/// cancellation, kept after a failure so that trying again goes faster.
pub fn run(job: &Job, cancel: &AtomicBool, progress: &mut dyn FnMut(Stage)) -> Result<PathBuf, Failure> {
    let free = free_space(&job.out);
    // A disc that cannot be read is reported by the build itself.
    let update = !job.only_extras && disc_identity(job).is_ok_and(|disc| has_library(job, Some(&disc)));
    let need = space_for(job, update);
    if let Some(free) = free.filter(|&f| f < need) {
        return Err(Failure::NoSpace(need, free));
    }
    fs::create_dir_all(&job.out).map_err(|e| Failure::NotWritable(e.to_string()))?;
    let mut log = File::create(job.log_file()).map_err(|e| Failure::NotWritable(e.to_string()))?;
    // First: a problem with these discs shows before the long compilation.
    let done = extras::add(&job.extras, &job.out, cancel, &mut log, &mut |f| progress(Stage::Extras(f, job.only_extras)));
    let done = done.map_err(Failure::Extras);
    if job.only_extras {
        if let Err(f) = &done {
            let _ = writeln!(log, "FAILED: {f:?}");
        }
        if done.is_ok() {
            finish_log(job, log);
        }
        return done.map_err(|f| if cancel.load(Ordering::Relaxed) { Failure::Cancelled } else { f }).map(|()| job.out.clone());
    }
    let done = done.and_then(|()| prepare_work(job)).and_then(|()| build(job, update, cancel, &mut log, progress));
    let done = match done {
        Err(_) if cancel.load(Ordering::Relaxed) => Err(Failure::Cancelled),
        other => other,
    };
    match &done {
        Ok(_) | Err(Failure::Cancelled) => {
            if let Err(e) = remove_work(&job.work) {
                let _ = writeln!(log, "the temporary files could not be removed: {e}");
            }
        }
        Err(f) => {
            let _ = writeln!(log, "FAILED: {f:?}");
        }
    }
    if matches!(done, Ok(()) | Err(Failure::Cancelled)) {
        finish_log(job, log);
    }
    done.map(|()| job.out.clone())
}

/// Without the player's agreement the log of the build only stays if it failed, to show the cause.
fn finish_log(job: &Job, log: File) {
    drop(log);
    if !job.keep_logs {
        let _ = fs::remove_file(job.log_file());
    }
}

/// The unpacked payload, or with `quick` only what replacing the engine needs.
/// `OPENFAYTH_PAYLOAD_DIR` (development only) gives one already unpacked.
fn unpack(job: &Job, quick: bool, cancel: &AtomicBool, progress: &mut dyn FnMut(Stage)) -> Result<(PathBuf, Option<u64>), Failure> {
    let fail = |e: io::Error| Failure::Unpack(e.to_string());
    if let Some(folder) = std::env::var_os("OPENFAYTH_PAYLOAD_DIR") {
        return Ok((std::path::absolute(folder).map_err(fail)?, None));
    }
    let program = payload::own_file().map_err(fail)?;
    let trailer = payload::trailer(&program).map_err(fail)?.ok_or(Failure::NotPacked)?;
    let folder = job.work.join(if quick { "q" } else { "p" });
    let stamp = job.work.join("unpacked.txt");
    if quick || fs::read_to_string(&stamp).ok() != Some(trailer.name()) {
        if !quick {
            let _ = fs::remove_file(&stamp);
        }
        if folder.exists() {
            fs::remove_dir_all(&folder).map_err(fail)?;
        }
        let mut last = -1.0;
        let mut shown = |f: f32| {
            if f - last >= 0.005 {
                last = f;
                progress(if quick { Stage::Updating(f) } else { Stage::Unpacking(f) });
            }
        };
        if quick {
            payload::extract_quick(&program, &trailer, &folder, cancel, &mut shown).map_err(fail)?;
        } else {
            payload::extract(&program, &trailer, &folder, cancel, &mut shown).map_err(fail)?;
            fs::write(&stamp, trailer.name()).map_err(fail)?;
        }
    }
    // On a Mac the payload is a file of its own: the program is whole.
    Ok((folder, Some(trailer.offset).filter(|&size| size > 0)))
}

fn translate(job: &Job, source: &Path, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let generated = source.join("game").join("generated");
    let stamp = fs::read_to_string(generated.join("GENERATED.json")).unwrap_or_default();
    progress(Stage::Translating(0.0));
    let done = match &job.iso {
        Some(iso) => {
            let disc = openfayth_generator::check_disc(iso).map_err(|e| Failure::Translate(e.to_string()))?;
            // Writing the code again would make cargo compile everything again.
            if stamp.contains("\"kind\": \"game\"") && stamp.contains(&disc.serial) {
                return Ok(());
            }
            let _ = writeln!(log, "translating the game of disc {}", disc.serial);
            openfayth_generator::generate(source, iso, &generated, &mut |_, f| progress(Stage::Translating(f)))
        }
        None if stamp.contains("\"kind\": \"stub\"") => return Ok(()),
        None => openfayth_generator::stub(source, &generated),
    };
    done.map_err(|e| {
        let _ = writeln!(log, "{e}");
        Failure::Translate(e.to_string())
    })
}

struct Tools {
    rust: PathBuf,
    cargo_home: PathBuf,
    linker: PathBuf,
    zig: PathBuf,
    /// The engine for a Mac uses Apple's own libraries (Metal), which only Apple's tools can link: releases are made with them.
    apple: bool,
}

/// Cargo with nothing of the user's environment or configuration.
fn cargo(job: &Job, tools: &Tools, manifest: &Path, what: &[&str]) -> Command {
    let exe = |name: &str| tools.rust.join("bin").join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() });
    let mut c = Command::new(exe("cargo"));
    c.env_clear();
    // What Windows and the system libraries need to run at all.
    for name in ["SystemRoot", "SystemDrive", "windir", "ComSpec", "PATHEXT", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"] {
        if let Some(v) = std::env::var_os(name) {
            c.env(name, v);
        }
    }
    let mut path = vec![tools.rust.join("bin")];
    if let Some(root) = std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        path.push(Path::new(&root).join("System32"));
    }
    if tools.apple {
        path.push("/usr/bin".into());
    }
    c.env("PATH", std::env::join_paths(path).unwrap_or_default());
    let folder = |name: &str| job.work.join(name);
    for name in ["TMPDIR", "TEMP", "TMP"] {
        c.env(name, folder("tmp"));
    }
    for name in ["HOME", "USERPROFILE"] {
        c.env(name, folder("home"));
    }
    c.env("CARGO_HOME", &tools.cargo_home)
        .env("CARGO_TARGET_DIR", folder("target"))
        .env("RUSTC", exe("rustc"))
        .env("RUSTDOC", exe("rustdoc"))
        .env("ZIG_GLOBAL_CACHE_DIR", folder("zig-cache"))
        .env("ZIG_LOCAL_CACHE_DIR", folder("zig-local"))
        .env(linker::ZIG_VARIABLE, &tools.zig);
    let host = Target::here();
    c.env("OPENFAYTH_LINK", host.zig());
    for target in [host, job.target] {
        let name = target.triple().to_uppercase().replace('-', "_");
        c.env(format!("CARGO_TARGET_{name}_LINKER"), &tools.linker);
    }
    // These flags reach the chosen system only, never the programs that run during the build (`--target` is given).
    let mut flags = if tools.apple { Vec::new() } else { vec![format!("-Clink-arg={}{}", linker::TARGET_MARKER, job.target.zig())] };
    match job.target {
        Target::Handheld => flags.push("-Ctarget-cpu=cortex-a53".into()),
        Target::Windows => flags.push(format!("-Cdlltool={}", tools.linker.display())),
        Target::Linux => {}
        Target::Android => flags.push("-Clinker-flavor=gcc".into()),
        Target::Mac => {}
    }
    if job.target == Target::Mac {
        // The signature that the linker writes must stay the last thing done to the file.
        c.env("CARGO_PROFILE_RELEASE_STRIP", "none");
    }
    if host == Target::Mac || job.target == Target::Mac {
        // Zig brings what it links with. Without this, rustc looks for Apple's developer tools, and macOS offers to install them.
        c.env("MACOSX_DEPLOYMENT_TARGET", "11.0");
        if !tools.apple {
            c.env("SDKROOT", folder("home"));
        }
    }
    c.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
    // Started from the root of the drive: a configuration file in a folder above the work folder is not read.
    let root = job.work.ancestors().last().unwrap_or(&job.work);
    c.current_dir(root);
    c.args(["build", "--release", "--offline"]).args(what).args(["--target", job.target.triple(), "-j"])
        .arg(job.jobs.to_string())
        .arg("--manifest-path")
        .arg(manifest)
        .stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Stops cargo and everything it started.
fn kill(child: &mut Child) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(process: i32, signal: i32) -> i32;
        }
        // SAFETY: no pointer; the negative number is the process group created for this child.
        unsafe { kill(-(child.id() as i32), 9) };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).creation_flags(0x0800_0000).status();
    }
    let _ = child.kill();
}

/// Number of compilations cargo is going to do, to show "n of N". Zero if it cannot tell.
fn count_units(job: &Job, tools: &Tools, manifest: &Path, what: &[&str]) -> usize {
    let mut c = cargo(job, tools, manifest, what);
    c.args(["-Z", "unstable-options", "--unit-graph"]).env("RUSTC_BOOTSTRAP", "1");
    c.output().ok().filter(|o| o.status.success()).map_or(0, |o| String::from_utf8_lossy(&o.stdout).matches("\"mode\":").count())
}

/// The line that says why a build failed: the last error that is not just a consequence of another one.
fn cause(errors: &str) -> Option<String> {
    let line = errors.lines().rev().map(|l| l.trim().trim_start_matches("= note: ").trim())
        .find(|l| l.starts_with("error") && !l.contains("could not compile") && !l.contains("linking with"))?;
    Some(line.chars().take(300).collect())
}

#[test]
fn a_failed_build_tells_its_cause() {
    let log = "warning: x\nerror: linking with `F:\\a b\\openfayth-link.exe` failed: exit code: 1\n  |\n  = note: \"F:\\a\" \"-lgcc\"\n  = note: error: FileNotFound\n\n\
               error: could not compile `ffx-play` (bin \"ffx-play\") due to 1 previous error\n";
    assert_eq!(cause(log).as_deref(), Some("error: FileNotFound"));
    assert_eq!(cause("warning: nothing\n"), None);
}

fn compile(job: &Job, tools: &Tools, manifest: &Path, what: &[&str], cancel: &AtomicBool, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let fail = |e: io::Error| Failure::Compile(e.to_string());
    let total = count_units(job, tools, manifest, what);
    let mut command = cargo(job, tools, manifest, what);
    command.arg("--message-format=json-render-diagnostics").stdout(Stdio::piped()).stderr(Stdio::piped());
    let _ = writeln!(log, "compiling for {} ({total} parts, {} jobs)", job.target.triple(), job.jobs);
    let mut child = command.spawn().map_err(fail)?;
    let errors = child.stderr.take().expect("piped");
    let mut errors_log = log.try_clone().map_err(fail)?;
    let copy_value = std::thread::spawn(move || {
        let mut errors = errors;
        let mut buffer = [0; 4096];
        let mut end = Vec::new();
        while let Ok(n @ 1..) = errors.read(&mut buffer) {
            let _ = errors_log.write_all(&buffer[..n]);
            end.extend_from_slice(&buffer[..n]);
            if end.len() > 1 << 17 { end.drain(..end.len() - (1 << 16)); }
        }
        cause(&String::from_utf8_lossy(&end))
    });
    let messages = BufReader::new(child.stdout.take().expect("piped"));
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in messages.split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if (line.contains("\"reason\":\"compiler-artifact\"") || line.contains("\"reason\":\"build-script-executed\"")) && send.send(()).is_err() {
                break;
            }
        }
    });
    let mut done = 0;
    progress(Stage::Compiling(0, total));
    loop {
        if cancel.load(Ordering::Relaxed) {
            kill(&mut child);
            let _ = child.wait();
            return Err(Failure::Cancelled);
        }
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => {
                done += 1;
                progress(Stage::Compiling(done, total.max(done)));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().map_err(fail)?;
    let _ = reader.join();
    let cause = copy_value.join().ok().flatten();
    if !status.success() {
        return Err(Failure::Compile(cause.unwrap_or_else(|| status.to_string())));
    }
    Ok(())
}

/// Cargo's build folder for the chosen system.
fn built(job: &Job) -> PathBuf {
    job.work.join("target").join(job.target.triple()).join("release")
}

/// The folders of a build. Zig writes a command line too long for Windows in `tmp` of its local cache, without creating
/// that folder: with a long work path the last link failed with "FileNotFound".
fn work_folders(work: &Path) -> io::Result<()> {
    for folder in ["cargo", "tmp", "home", "zig-local/tmp", "zig-cache/tmp"] {
        fs::create_dir_all(work.join(folder))?;
    }
    Ok(())
}

/// Translates the disc and compiles its code library; returns where the library is.
fn build_library(job: &Job, payload: &Path, program_size: Option<u64>, cancel: &AtomicBool, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<PathBuf, Failure> {
    let source = payload.join("src");
    translate(job, &source, log, progress)?;
    check_cancel(cancel)?;

    let fail = |e: io::Error| Failure::Compile(e.to_string());
    work_folders(&job.work).map_err(fail)?;
    let tools = Tools {
        rust: payload.join("rust"),
        cargo_home: job.work.join("cargo"),
        linker: linker::copy_of_self(&job.work.join("link"), program_size).map_err(fail)?,
        apple: false,
        zig: payload.join("zig").join(if cfg!(windows) { "zig.exe" } else { "zig" }),
    };
    // Only local crates: nothing to download.
    let manifest = source.join("game").join("generated").join("Cargo.toml");
    compile(job, &tools, &manifest, &["-p", "game-code"], cancel, log, progress)?;
    Ok(built(job).join(job.target.library()))
}

fn build(job: &Job, update: bool, cancel: &AtomicBool, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let _ = writeln!(log, "OpenFayth Setup {} - {:?} - work folder {}", env!("CARGO_PKG_VERSION"), job.target, job.work.display());
    let disc = disc_identity(job).inspect_err(|e| {
        let _ = writeln!(log, "{e:?}");
    })?;
    progress(if update { Stage::Updating(0.0) } else { Stage::Unpacking(0.0) });
    let (payload, program_size) = unpack(job, update, cancel, progress)?;
    check_cancel(cancel)?;
    let library = if !update {
        Some(build_library(job, &payload, program_size, cancel, log, progress)?)
    } else {
        let _ = writeln!(log, "the game code library of this folder is kept: only the engine is replaced");
        // On Android it is inside the application, which is made again.
        if job.target == Target::Android {
            let file = job.work.join(job.target.library());
            crate::apk::take_library(&job.out.join(result::APK), &file).map_err(|e| Failure::Finish(e.to_string()))?;
            Some(file)
        } else {
            None
        }
    };
    check_cancel(cancel)?;

    progress(Stage::Finishing);
    result::assemble(job, &payload, library.as_deref(), &disc, cancel).map_err(|e| Failure::Finish(e.to_string()))
}

/// Where the tools of an engine build are: those of the machine that builds releases, not of a payload.
pub struct Toolchain {
    /// Sysroot of the Rust toolchain.
    pub rust: PathBuf,
    /// A Cargo home that already holds the libraries of the game (`cargo fetch`).
    pub cargo_home: PathBuf,
    pub zig: PathBuf,
}

/// Compiles the engine of `job.target` from the public sources in `source`, exactly as the game code library is
/// compiled, and writes it with `engine.txt` into `job.out`.
pub fn build_engine(job: &Job, source: &Path, toolchain: Toolchain, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let fail = |e: io::Error| Failure::Compile(e.to_string());
    prepare_work(job)?;
    work_folders(&job.work).map_err(fail)?;
    let apple = job.target == Target::Mac;
    let tools = Tools {
        rust: toolchain.rust,
        cargo_home: toolchain.cargo_home,
        linker: if apple { "/usr/bin/cc".into() } else { linker::copy_of_self(&job.work.join("link"), None).map_err(fail)? },
        zig: toolchain.zig,
        apple,
    };
    let what: &[&str] = if job.target == Target::Android { &["--locked", "--lib", "-p", "ffx-play"] } else { &["--locked", "--bin", "ffx-play"] };
    let manifest = source.join("game").join("Cargo.toml");
    compile(job, &tools, &manifest, what, &AtomicBool::new(false), log, progress)?;

    let done = |e: io::Error| Failure::Finish(e.to_string());
    fs::create_dir_all(&job.out).map_err(done)?;
    let program = job.out.join(job.target.program());
    fs::copy(built(job).join(job.target.program()), &program).map_err(done)?;
    let mut hash = sha2::Sha256::new();
    io::copy(&mut File::open(&program).map_err(done)?, &mut hash).map_err(done)?;
    let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let info = format!("version={}\ninterface={}\nsha256={sha256}\n", env!("CARGO_PKG_VERSION"), game_abi::ABI_VERSION);
    fs::write(job.out.join("engine.txt"), info).map_err(done)
}
