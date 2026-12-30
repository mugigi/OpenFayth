//! The setup program as the C compiler and linker of its own build: cargo and rustc start it, with
//! `OPENFAYTH_LINK=<zig target of this computer>`, and it hands over to `zig cc` (or `zig dlltool`), leaving out
//! what Zig does not accept. A build for another system adds `--openfayth-target=<zig target>` to the arguments.
//!
//! The list of arguments to drop or replace for Zig follows what cargo-zigbuild (MIT) documents; the code is ours.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Marker added to the linker arguments of the chosen system.
pub const TARGET_MARKER: &str = "--openfayth-target=";
/// Path of the Zig program.
pub const ZIG_VARIABLE: &str = "OPENFAYTH_ZIG";
/// Longer command lines go through a response file (Windows stops at 32767 characters).
const LONGEST_LINE: usize = 24_000;

pub fn run(default_target: &str, args: Vec<OsString>) -> ExitCode {
    match link(default_target, args) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("openfayth linker: {e}");
            ExitCode::from(1)
        }
    }
}

fn link(default_target: &str, args: Vec<OsString>) -> Result<u8, String> {
    let zig = std::env::var_os(ZIG_VARIABLE).ok_or("OPENFAYTH_ZIG is not set")?;
    let mut all = Vec::new();
    for a in args {
        let a = a.into_string().map_err(|a| format!("argument is not Unicode: {}", a.to_string_lossy()))?;
        match a.strip_prefix('@').map(std::fs::read_to_string) {
            Some(Ok(text)) => all.extend(parse_response(&text)),
            _ => all.push(a),
        }
    }
    let mut command = Command::new(&zig);
    let mut temporary = None;
    if is_dlltool(&all) {
        command.arg("dlltool").args(dlltool_args(&all));
    } else {
        let target = all
            .iter()
            .find_map(|a| a.strip_prefix(TARGET_MARKER).or_else(|| a.strip_prefix("-Wl,").and_then(|a| a.strip_prefix(TARGET_MARKER))))
            .unwrap_or(default_target)
            .to_string();
        // The library's own name: the one of the file written.
        let name = all.iter().position(|a| a == "-o").and_then(|i| all.get(i + 1)).and_then(|f| Path::new(f).file_name()?.to_str());
        let name = name.unwrap_or("libmain.so").to_string();
        let mut args = filter(&target, all);
        if target.contains("android") {
            command.args(["cc", "-target", ANDROID_ZIG]);
            args.extend(android_libraries(&zig, &name)?);
        } else {
            command.args(["cc", "-target", &target]);
        }
        if args.iter().map(|a| a.len() + 3).sum::<usize>() > LONGEST_LINE {
            let file = std::env::temp_dir().join(format!("openfayth-link-{}.rsp", std::process::id()));
            write_response(&file, &args).map_err(|e| format!("{}: {e}", file.display()))?;
            command.arg(format!("@{}", file.display()));
            temporary = Some(file);
        } else {
            command.args(args);
        }
    }
    // This program has no console on Windows: without this, Zig would open one for each link.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // Pipes rather than inherited handles, which a windowless program does not always have.
    let output = command.output().map_err(|e| format!("cannot start zig: {e}"))?;
    let _ = std::io::stdout().write_all(&output.stdout);
    let _ = std::io::stderr().write_all(&output.stderr);
    if let Some(file) = temporary {
        let _ = std::fs::remove_file(file);
    }
    Ok(output.status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

/// Zig has no Android libraries. Nothing of the C library is linked into the game, so any system of the same processor does.
const ANDROID_ZIG: &str = "aarch64-linux-musl";
const ANDROID_SYMBOLS: &str = include_str!("android_symbols.txt");
/// What Android's start files and C library name differently from musl, which Zig builds its unwinder for.
const ANDROID_START: &str = "extern int *__errno(void);\n\
    __attribute__((visibility(\"hidden\"))) int *__errno_location(void) { return __errno(); }\n\
    __attribute__((visibility(\"hidden\"))) void *__dso_handle = &__dso_handle;\n";

/// Stand-ins for the system libraries of the phone: the right names and nothing inside, enough to link.
fn android_libraries(zig: &OsString, soname: &str) -> Result<Vec<String>, String> {
    let folder = std::env::temp_dir().join("openfayth-android");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let write = |name: &str, text: String| {
        let file = folder.join(name);
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok::<_, String>(file.to_string_lossy().into_owned())
    };
    let mut args = vec![write("start.c", ANDROID_START.into())?];
    for library in ["android", "dl", "m", "c"] {
        let names = ANDROID_SYMBOLS.lines().filter_map(|l| l.split_once(' ')).filter(|l| l.0 == library);
        let mut text: String = names.map(|(_, name)| format!("void {name}(void) {{}}\n")).collect();
        if library == "c" {
            text += "void *stderr;\nchar __sF[456];\n";
        }
        let source = write(&format!("{library}.c"), text)?;
        let file = folder.join(format!("lib{library}.so")).to_string_lossy().into_owned();
        let mut command = Command::new(zig);
        command.args(["cc", "-target", ANDROID_ZIG, "-shared", "-nostdlib", "-fno-builtin", "-w"]);
        command.args([&format!("-Wl,-soname,lib{library}.so"), "-o", &file, &source]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let output = command.output().map_err(|e| format!("cannot start zig: {e}"))?;
        if !output.status.success() {
            return Err(format!("lib{library}.so: {}", String::from_utf8_lossy(&output.stderr)));
        }
        args.push(file);
    }
    args.extend(["-nostdlib", "-Wl,-z,max-page-size=16384"].map(String::from));
    args.push(format!("-Wl,-soname,{soname}"));
    Ok(args)
}

/// A response file as rustc and the `cc` crate write them: arguments separated by blanks or line ends, `\`
/// escaping the next character, quotes grouping.
fn parse_response(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let (mut current, mut started, mut quote) = (String::new(), false, None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    started = true;
                }
            }
            '"' | '\'' if quote.is_none() => (quote, started) = (Some(c), true),
            _ if quote == Some(c) => quote = None,
            _ if c.is_whitespace() && quote.is_none() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            _ => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// A response file as Zig reads them, which is not how GCC does: a backslash escapes nothing but a double quote.
fn write_response(file: &Path, args: &[String]) -> std::io::Result<()> {
    std::fs::write(file, args.iter().map(|a| quoted(a) + "\n").collect::<String>())
}

fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '#')) {
        return arg.to_string();
    }
    let (mut text, mut backslashes) = (String::from("\""), 0);
    for c in arg.chars() {
        if c == '"' {
            text.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        text.push(c);
    }
    text.extend(std::iter::repeat_n('\\', backslashes));
    text.push('"');
    text
}

/// Arguments Zig accepts for `target`, from those of a GCC command line.
fn filter(target: &str, args: Vec<String>) -> Vec<String> {
    let windows = target.contains("windows");
    let mut out = Vec::with_capacity(args.len());
    let android = target.contains("android");
    let folders = library_folders(&args);
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let plain = a.strip_prefix("-Wl,").unwrap_or(&a);
        // The system is already given; Rust's own copy of the LLVM linker is not used.
        if a == "-target" {
            args.next();
            continue;
        }
        if a.starts_with("--target=")
            || plain.starts_with(TARGET_MARKER)
            || a.starts_with("-fuse-ld=")
            || (a.starts_with("-B") && a.ends_with("gcc-ld"))
            || a.starts_with("-mcpu=")
            || a == "-lgcc"
            || plain == "--fix-cortex-a53-843419"
            // Ignored by Zig, with a warning.
            || plain == "-O1"
        {
            continue;
        }
        if target.contains("macos") {
            // Given by the target, or a library of Apple's tools that Rust names without using it.
            if matches!(a.as_str(), "-arch" | "-isysroot") {
                args.next();
                continue;
            }
            if a.starts_with("-mmacosx-version-min=") || a == "-liconv" {
                continue;
            }
            // The list of exported symbols: Zig does not know this option, and exports what is public.
            if plain == "-exported_symbols_list" || plain.starts_with("-exported_symbols_list,") {
                if !plain.contains(',') {
                    args.next();
                }
                continue;
            }
        }
        if a == "-lgcc_s" || a == "-lgcc_eh" {
            out.push("-lunwind".into());
            continue;
        }
        // Given by `android_libraries`; the log library is not used.
        if android && matches!(a.as_str(), "-landroid" | "-ldl" | "-llog" | "-lm" | "-lc" | "-nodefaultlibs") {
            continue;
        }
        if windows {
            // Options of GNU ld that Zig's linker lacks, and libraries it has no use for: Zig brings its own start
            // files and C library, and Rust does not call the threads library of MinGW.
            let dropped = matches!(
                plain,
                "--dynamicbase"
                    | "--disable-auto-image-base"
                    | "--large-address-aware"
                    | "--high-entropy-va"
                    | "--nxcompat"
                    | "--enable-long-section-names"
                    | "-lmsvcrt"
                    | "-lwindows"
                    | "-l:libpthread.a"
                    | "-nostdlib"
                    | "-nodefaultlibs"
            );
            // Also Rust's `compiler_builtins`: Zig's own library defines the same symbols, and a double is an error.
            let file = Path::new(&a).file_name().and_then(|n| n.to_str()).unwrap_or("");
            let replaced = file == "crt2.o" || file == "dllcrt2.o" || file.starts_with("libcompiler_builtins-");
            if dropped || replaced {
                continue;
            }
            // Zig looks for `libNAME.a` only among static libraries, but the import libraries of the `windows` crates are named so.
            if let Some(file) = a.strip_prefix("-l").and_then(|name| folders.iter().map(|d| d.join(format!("lib{name}.a"))).find(|f| f.is_file())) {
                out.push(file.to_string_lossy().into_owned());
                continue;
            }
            // The list of exported symbols of a library: Zig wants the file itself.
            if plain.ends_with(".def") {
                out.push(plain.to_string());
                continue;
            }
        }
        out.push(a);
    }
    out
}

/// The folders given with `-L`.
fn library_folders(args: &[String]) -> Vec<PathBuf> {
    let after = |i: usize| args.get(i + 1).map(String::as_str);
    args.iter().enumerate().filter_map(|(i, a)| a.strip_prefix("-L").and_then(|d| if d.is_empty() { after(i) } else { Some(d) })).map(PathBuf::from).collect()
}

/// rustc asks for an import library with the command line of GNU `dlltool`.
fn is_dlltool(args: &[String]) -> bool {
    let has = |f: &str| args.iter().any(|a| a == f);
    has("-d") && has("-l") && has("-m") && !has("-o")
}

/// Only what `zig dlltool` knows.
fn dlltool_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-d" | "-D" | "-l" | "-m" => {
                out.push(a.clone());
                out.extend(args.next().cloned());
            }
            "-f" | "--temp-prefix" => {
                args.next();
            }
            _ => {}
        }
    }
    out
}

/// Where the linker is copied, so that the build never starts the large program that holds the payload.
pub fn copy_of_self(folder: &Path, length: Option<u64>) -> std::io::Result<PathBuf> {
    use std::io::Read as _;
    let own = std::env::current_exe()?;
    std::fs::create_dir_all(folder)?;
    let copy = folder.join(if cfg!(windows) { "openfayth-link.exe" } else { "openfayth-link" });
    let mut source = std::fs::File::open(own)?.take(length.unwrap_or(u64::MAX));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o755);
    }
    std::io::copy(&mut source, &mut options.open(&copy)?)?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn response_files() {
        assert_eq!(parse_response("a\nb\\ c\r\nC:\\\\x \"d e\"\n"), ["a", "b c", "C:\\x", "d e"]);
    }

    #[test]
    fn response_files_for_zig() {
        assert_eq!(quoted("/plain/x.o"), "/plain/x.o");
        assert_eq!(quoted("C:\\plain\\x.o"), "C:\\plain\\x.o");
        assert_eq!(quoted("/My game/x.o"), "\"/My game/x.o\"");
        assert_eq!(quoted("C:\\My game\\"), "\"C:\\My game\\\\\"");
        assert_eq!(quoted("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn android_arguments() {
        let args = filter("aarch64-linux-android", strings(&["x.o", "-landroid", "-llog", "-ldl", "-lm", "-lc", "-nodefaultlibs", "-lunwind", "-shared"]));
        assert_eq!(args, ["x.o", "-lunwind", "-shared"]);
        assert!(ANDROID_SYMBOLS.lines().skip(1).all(|l| matches!(l.split_once(' '), Some(("android" | "dl" | "m" | "c", _)))));
    }

    #[test]
    fn mac_arguments() {
        let args = filter("aarch64-macos.11.0", strings(&["-Wl,-exported_symbols_list", "-Wl,/t/list", "-Wl,-exported_symbols_list,/t/list", "-arch", "arm64", "-mmacosx-version-min=11.0.0", "x.o", "-liconv", "-lSystem", "-dynamiclib"]));
        assert_eq!(args, ["x.o", "-lSystem", "-dynamiclib"]);
    }

    #[test]
    fn arguments_zig_refuses_are_removed() {
        let linux = filter("aarch64-linux-gnu.2.28", strings(&["--openfayth-target=aarch64-linux-gnu.2.28", "-Wl,--fix-cortex-a53-843419", "-lgcc_s", "-fuse-ld=lld", "x.o"]));
        assert_eq!(linux, ["-lunwind", "x.o"]);
        let windows = filter("x86_64-windows-gnu", strings(&["/a b/self-contained/crt2.o", "-Wl,--dynamicbase", "-lmsvcrt", "-l:libpthread.a", "/r/libcompiler_builtins-1.rlib", "-Wl,/t/list.def", "-lkernel32"]));
        assert_eq!(windows, ["/t/list.def", "-lkernel32"]);
    }

    #[test]
    fn an_import_library_is_given_by_its_file() {
        let folder = std::env::temp_dir().join(format!("openfayth libraries {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (path, file) = (folder.to_string_lossy().into_owned(), folder.join("libwindows.0.52.0.a"));
        std::fs::write(&file, b"").unwrap();
        let args = filter("x86_64-windows-gnu", strings(&["-L", &path, "-lwindows.0.52.0", "-lkernel32"]));
        assert_eq!(args, ["-L", &path, &file.to_string_lossy(), "-lkernel32"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn dlltool_is_recognised() {
        let args = strings(&["-d", "a.def", "-D", "a.dll", "-l", "a.lib", "-m", "i386:x86-64", "-f", "--64", "--temp-prefix", "p"]);
        assert!(is_dlltool(&args));
        assert_eq!(dlltool_args(&args), ["-d", "a.def", "-D", "a.dll", "-l", "a.lib", "-m", "i386:x86-64"]);
    }
}
