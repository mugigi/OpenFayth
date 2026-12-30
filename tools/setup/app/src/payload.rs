//! The payload: a `.tar.xz` appended to the setup program, followed by a trailer of 56 bytes
//! (magic, offset, length, SHA-256 of the archive).
//!
//! Content: first `quick/` (all that replacing the engine needs: `engines/<target>/`, `sdl2/`, `licences/`, `android/`),
//! then `src/` (the sources of the game code library), `rust/`, `zig/`.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"OFPAYLD1";
const TRAILER: u64 = 8 + 8 + 8 + 32;

#[derive(Clone, Copy, Debug)]
pub struct Trailer {
    /// Also the size of the program without its payload.
    pub offset: u64,
    pub length: u64,
    pub sha256: [u8; 32],
}

impl Trailer {
    /// Name of the payload, to know whether a folder already holds it.
    pub fn name(&self) -> String {
        self.sha256.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// The trailer of `program`, if it carries a payload.
pub fn trailer(program: &Path) -> io::Result<Option<Trailer>> {
    let mut file = File::open(program)?;
    let size = file.metadata()?.len();
    if size < TRAILER {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(size - TRAILER))?;
    let mut t = [0; TRAILER as usize];
    file.read_exact(&mut t)?;
    if &t[..8] != MAGIC {
        return Ok(None);
    }
    let number = |at: usize| u64::from_le_bytes(t[at..at + 8].try_into().unwrap());
    let (offset, length) = (number(8), number(16));
    if offset.checked_add(length).and_then(|e| e.checked_add(TRAILER)) != Some(size) {
        return Err(io::Error::other("the program file is damaged: download it again"));
    }
    Ok(Some(Trailer { offset, length, sha256: t[24..].try_into().unwrap() }))
}

/// The file that carries the payload: this program, or on a Mac a file beside it in the application, since anything added
/// to a signed program breaks its signature.
pub fn own_file() -> io::Result<std::path::PathBuf> {
    let program = std::env::current_exe()?;
    if cfg!(target_os = "macos") {
        if let Some(file) = program.parent().and_then(Path::parent).map(|p| p.join("Resources/payload.bin")).filter(|f| f.is_file()) {
            return Ok(file);
        }
    }
    Ok(program)
}

pub fn own_trailer() -> io::Result<Option<Trailer>> {
    trailer(&own_file()?)
}

struct Hashing<W> {
    inner: W,
    hash: Sha256,
    count: u64,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(data)?;
        self.hash.update(&data[..n]);
        self.count += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The folder put first in the archive, so that it can be unpacked alone.
pub const QUICK: &str = "quick";

/// Writes `out`: a copy of `program`, then the folder `content` compressed, then the trailer.
pub fn append(program: &Path, content: &Path, out: &Path, level: u32) -> io::Result<u64> {
    if trailer(program)?.is_some() {
        return Err(io::Error::other("this program already carries a payload"));
    }
    fs::copy(program, out)?; // keeps the permission to run it
    let mut file = fs::OpenOptions::new().append(true).open(out)?;
    let offset = file.metadata()?.len();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) as u32;
    let stream = liblzma::stream::MtStreamBuilder::new().preset(level).threads(threads).check(liblzma::stream::Check::Crc64).encoder().map_err(io::Error::other)?;
    let hashing = Hashing { inner: &mut file, hash: Sha256::new(), count: 0 };
    let mut archive = tar::Builder::new(liblzma::write::XzEncoder::new_stream(hashing, stream));
    archive.follow_symlinks(false);
    let mut names: Vec<_> = fs::read_dir(content)?.map(|e| e.map(|e| e.file_name())).collect::<io::Result<_>>()?;
    names.sort_by_key(|n| (n != QUICK, n.clone()));
    for name in names {
        let path = content.join(&name);
        if path.is_dir() {
            archive.append_dir_all(&name, path)?;
        } else {
            archive.append_path_with_name(path, &name)?;
        }
    }
    let hashing = archive.into_inner()?.finish()?;
    let (length, sha256) = (hashing.count, hashing.hash.finalize());
    file.write_all(MAGIC)?;
    file.write_all(&offset.to_le_bytes())?;
    file.write_all(&length.to_le_bytes())?;
    file.write_all(&sha256)?;
    Ok(length)
}

struct Reading<'a, R> {
    inner: R,
    hash: &'a mut Sha256,
    count: u64,
    total: u64,
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(f32),
}

impl<R: Read> Read for Reading<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buffer)?;
        self.hash.update(&buffer[..n]);
        self.count += n as u64;
        (self.progress)(self.count as f32 / self.total.max(1) as f32);
        Ok(n)
    }
}

/// Unpacks only the folder `QUICK`, without reading the rest of the payload: the xz checksums of the blocks read
/// stand for the SHA-256 of the whole.
pub fn extract_quick(program: &Path, t: &Trailer, folder: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f32)) -> io::Result<()> {
    let mut file = File::open(program)?;
    file.seek(SeekFrom::Start(t.offset))?;
    let mut hash = Sha256::new();
    let reading = Reading { inner: file.take(t.length), hash: &mut hash, count: 0, total: t.length, cancel, progress };
    let mut archive = tar::Archive::new(liblzma::read::XzDecoder::new(reading));
    fs::create_dir_all(folder)?;
    let mut found = false;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.path()?.starts_with(QUICK) {
            break;
        }
        entry.unpack_in(folder)?;
        found = true;
    }
    if !found {
        return Err(io::Error::other("the program file is damaged: download it again"));
    }
    Ok(())
}

/// Unpacks the payload of `program` into `folder`, checking its SHA-256.
pub fn extract(program: &Path, t: &Trailer, folder: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f32)) -> io::Result<()> {
    let mut file = File::open(program)?;
    file.seek(SeekFrom::Start(t.offset))?;
    let mut hash = Sha256::new();
    let reading = Reading { inner: file.take(t.length), hash: &mut hash, count: 0, total: t.length, cancel, progress };
    let mut archive = tar::Archive::new(liblzma::read::XzDecoder::new(reading));
    archive.set_preserve_mtime(true);
    archive.unpack(folder)?;
    // The end of the compressed stream may not have been read by the archive reader.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink())?;
    io::copy(&mut rest.into_inner(), &mut io::sink())?;
    if hash.finalize()[..] != t.sha256 {
        return Err(io::Error::other("the program file is damaged: download it again"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_comes_back_and_damage_is_seen() {
        let root = std::env::temp_dir().join(format!("openfayth payload é {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("content/sub folder")).unwrap();
        fs::write(root.join("content/sub folder/a"), vec![7; 100_000]).unwrap();
        fs::create_dir_all(root.join("content/quick")).unwrap();
        fs::write(root.join("content/quick/q"), b"q").unwrap();
        fs::write(root.join("program"), b"program").unwrap();
        append(&root.join("program"), &root.join("content"), &root.join("packed"), 1).unwrap();
        assert!(trailer(&root.join("program")).unwrap().is_none());
        let t = trailer(&root.join("packed")).unwrap().unwrap();
        assert_eq!(t.offset, 7);
        let no = AtomicBool::new(false);
        extract(&root.join("packed"), &t, &root.join("out"), &no, &mut |_| {}).unwrap();
        assert_eq!(fs::read(root.join("out/sub folder/a")).unwrap(), vec![7; 100_000]);
        extract_quick(&root.join("packed"), &t, &root.join("quickly"), &no, &mut |_| {}).unwrap();
        assert_eq!(fs::read(root.join("quickly/quick/q")).unwrap(), b"q");
        assert!(!root.join("quickly/sub folder").exists());
        let mut bad = t;
        bad.sha256[0] ^= 1;
        assert!(extract(&root.join("packed"), &bad, &root.join("out2"), &no, &mut |_| {}).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
