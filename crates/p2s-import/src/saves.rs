//! Saves of the game itself (not save states) taken out of whatever holds them: memory cards of PCSX2 and its Android
//! relatives, single save files (.psu, .psv, .xps, .sps), saves of the HD versions (Steam, PS3, PS Vita, Switch) and, as a
//! last resort, the progress found in the memory of a save state of any version and any European disc.
//!
//! All versions share the 25848 bytes of the PlayStation 2 save: a summary of 0x40 bytes, then the progress, with the same
//! CRC in both. The HD versions only add bytes after it. So a file that is not compressed is simply searched.
use crate::archive::Archive;
use std::path::Path;

/// Size of a save.
pub const SIZE: usize = 0x64f8;
const SUMMARY: usize = 0x40;
const CRC_IN_SUMMARY: usize = 0x1a;
const CRC_AT_END: usize = 0x64f4;
/// In the progress: play time, party and gil, characters, names.
const SECONDS: usize = 0xbc;
const GIL: usize = 0x3d48;
const PARTY: usize = 0x3d58;
const CHARACTERS: usize = 0x55cc;
const CHARACTER: usize = 0x94;
const NAMES: usize = 0x634c;
/// Largest file read: a memory card of 64 MB with its error correction.
const LARGEST: u64 = 80 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    Unreadable,
    /// A PlayStation 3, 4 or Vita save still encrypted, or a file with nothing of the game.
    Nothing,
    /// A compressed container that is not known.
    Compressed,
}

fn u16_at(d: &[u8], o: usize) -> u16 { u16::from_le_bytes([d[o], d[o + 1]]) }
fn u32_at(d: &[u8], o: usize) -> u32 { u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) }

/// The game's CRC-16. Its table lacks the last value: every save has been written with that mistake.
fn crc(progress: &[u8]) -> u16 {
    static TABLE: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0; 256];
        for (i, v) in t.iter_mut().enumerate().take(255) {
            *v = (0..8).fold((i as u16) << 8, |c, _| if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 });
        }
        t
    });
    !progress.iter().fold(0xffff, |c: u16, &b| table[(b ^ (c >> 8) as u8) as usize] ^ (c << 8))
}

/// Of a whole save, its own CRC field counted as zero.
fn crc_of(save: &[u8]) -> u16 {
    let mut progress = save[SUMMARY..SIZE].to_vec();
    progress[CRC_AT_END - SUMMARY..].fill(0);
    crc(&progress)
}

/// The three first characters where the progress keeps them: the same in every version.
fn has_characters(progress: &[u8]) -> bool {
    [(0, 0), (1, 6), (2, 11)].iter().all(|&(k, name)| u16_at(progress, CHARACTERS + k * CHARACTER) == name)
}

fn is_save(d: &[u8]) -> bool {
    let sum = u16_at(d, CRC_IN_SUMMARY);
    sum == u16_at(d, CRC_AT_END) && u16_at(d, CRC_AT_END + 2) == 0 && u32_at(d, 0x10) == u32_at(d, SUMMARY + SECONDS)
        && has_characters(&d[SUMMARY..]) && sum == crc_of(d)
}

/// Every save written in one piece in `d`.
fn search(d: &[u8], out: &mut Vec<Vec<u8>>) {
    let mut o = 0;
    while o + SIZE <= d.len() {
        if is_save(&d[o..o + SIZE]) {
            out.push(d[o..o + SIZE].to_vec());
            o += SIZE;
        } else {
            o += 1;
        }
    }
}

/// A memory card image, with or without its error correction. The files of a card are in scattered pieces.
struct Card<'a> { data: &'a [u8], page: usize, stride: usize, pages: usize, first: usize, tables: usize }

const CARD: &[u8] = b"Sony PS2 Memory Card Format ";

impl<'a> Card<'a> {
    fn open(data: &'a [u8]) -> Option<Card<'a>> {
        if data.len() < 512 || !data.starts_with(CARD) { return None; }
        let (page, pages, clusters) = (u16_at(data, 0x28) as usize, u16_at(data, 0x2a) as usize, u32_at(data, 0x30) as usize);
        if page != 512 || !(1..=8).contains(&pages) || clusters == 0 { return None; }
        let stride = if data.len() >= clusters.checked_mul(pages)?.checked_mul(528)? { 528 } else { 512 };
        Some(Card { data, page, stride, pages, first: u32_at(data, 0x34) as usize, tables: 0x50 })
    }

    fn cluster(&self, n: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(self.page * self.pages);
        for k in 0..self.pages {
            let at = n.checked_mul(self.pages)?.checked_add(k)?.checked_mul(self.stride)?;
            out.extend_from_slice(self.data.get(at..at.checked_add(self.page)?)?);
        }
        Some(out)
    }

    /// The piece after `n`, `None` at the end of the file.
    fn next(&self, n: usize) -> Option<usize> {
        let words = self.page * self.pages / 4;
        let table = u32_at(self.data, self.tables + 4 * (n / words / words).min(31)) as usize;
        let list = u32_at(&self.cluster(table)?, 4 * (n / words % words)) as usize;
        let value = u32_at(&self.cluster(list)?, 4 * (n % words));
        (value & 0x8000_0000 != 0 && value != 0xffff_ffff).then_some((value & 0x7fff_ffff) as usize)
    }

    fn file(&self, first: usize, size: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut piece = Some(first);
        while out.len() < size {
            out.extend(self.cluster(self.first.checked_add(piece?)?)?);
            piece = self.next(piece?);
        }
        out.truncate(size);
        Some(out)
    }

    /// The entries of a folder: (is a folder, size or number of entries, first piece).
    fn folder(&self, first: usize, entries: usize) -> Vec<(bool, usize, usize)> {
        let Some(d) = self.file(first, entries.min(4096) * 512) else { return Vec::new() };
        d.chunks_exact(512).filter(|e| u16_at(e, 0) & 0x8000 != 0 && !e[0x40..].starts_with(b".\0") && !e[0x40..].starts_with(b"..\0"))
            .map(|e| (u16_at(e, 0) & 0x20 != 0, u32_at(e, 4) as usize, u32_at(e, 0x10) as usize)).collect()
    }

    fn search(&self, out: &mut Vec<Vec<u8>>) {
        let root = u32_at(self.data, 0x3c) as usize;
        // The first entry of the root says how many there are.
        let Some(own) = self.file(root, 512) else { return };
        for (_, entries, first) in self.folder(root, u32_at(&own, 4) as usize).into_iter().filter(|e| e.0) {
            for (_, size, start) in self.folder(first, entries).into_iter().filter(|e| !e.0 && (SIZE..1 << 20).contains(&e.1)) {
                if let Some(d) = self.file(start, size) { search(&d, out); }
            }
        }
    }
}

/// The progress as the game holds it in memory while it runs, with a new summary. Its address depends on the disc.
fn from_memory(memory: &[u8]) -> Option<Vec<u8>> {
    let body = SIZE - SUMMARY;
    let at = (0x30_0000..0x38_0000).step_by(4).find(|&o| {
        memory.get(o..o + body).is_some_and(|p| has_characters(p) && u32_at(p, CHARACTERS + 4) == 520 && u32_at(p, SECONDS) > 0 && p[PARTY] < 18)
    })?;
    let progress = &memory[at..at + body];
    let mut save = vec![0; SIZE];
    save[SUMMARY..].copy_from_slice(progress);
    save[0] = 1;
    let mut party: Vec<u8> = progress[PARTY..PARTY + 20].iter().copied().filter(|&p| p < 8).collect();
    party.resize(7, 0xff);
    save[5..12].copy_from_slice(&party);
    save[0x10..0x14].copy_from_slice(&progress[SECONDS..SECONDS + 4]);
    save[0x14..0x18].copy_from_slice(&progress[GIL..GIL + 4]);
    save[0x18..0x1a].copy_from_slice(&progress[0xe..0x10]);
    save[0x1d] = 1;
    save[0x20..0x34].copy_from_slice(&progress[NAMES..NAMES + 0x14]);
    seal(&mut save);
    Some(save)
}

fn seal(save: &mut [u8]) {
    let sum = crc_of(save).to_le_bytes();
    save[CRC_AT_END..SIZE].copy_from_slice(&[sum[0], sum[1], 0, 0]);
    save[CRC_IN_SUMMARY..CRC_IN_SUMMARY + 2].copy_from_slice(&sum);
}

/// Every save of the game in this file.
pub fn read(path: &Path) -> Result<Vec<Vec<u8>>, Refusal> {
    let size = std::fs::metadata(path).map_err(|_| Refusal::Unreadable)?.len();
    let mut found = Vec::new();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("p2s")) {
        let memory = Archive::open_data(path).and_then(|a| a.read_data("eeMemory.bin")).map_err(|_| Refusal::Unreadable)?;
        found.extend(memory.and_then(|m| from_memory(&m)));
    } else {
        if size > LARGEST { return Err(Refusal::Nothing); }
        let data = std::fs::read(path).map_err(|_| Refusal::Unreadable)?;
        match Card::open(&data) {
            Some(card) => card.search(&mut found),
            None => search(&data, &mut found),
        }
        if found.is_empty() && (data.starts_with(b"Ps2PowerSave") || data.starts_with(b"CFU\0") || data.starts_with(b"PK")) { return Err(Refusal::Compressed); }
    }
    if found.is_empty() { Err(Refusal::Nothing) } else { Ok(found) }
}

/// Writes `save` in the first free place of the game's card. `code`: that of the disc played, such as `SCES-50491`.
/// `false`: this very save is already there.
pub fn write(card: &Path, code: &str, mut save: Vec<u8>) -> std::io::Result<bool> {
    let name = |n: usize| format!("BE{code}FF0906{n:02}");
    let mut free = None;
    let mut pictures = None;
    for n in 0..99 {
        let folder = card.join(name(n));
        match std::fs::read(folder.join(name(n))) {
            Ok(there) if there.get(SUMMARY..) == save.get(SUMMARY..) => return Ok(false),
            Ok(_) => pictures = pictures.or(Some(folder)),
            Err(_) if !folder.exists() => free = free.or(Some(n)),
            Err(_) => {}
        }
    }
    let n = free.ok_or_else(|| std::io::Error::other("no free place"))?;
    save[4] = n as u8;
    // As the PlayStation 2 game writes it, whatever the version it comes from.
    (save[0x1c], save[0x1d], save[0x1f]) = (0, 1, 0);
    let folder = card.join(name(n));
    std::fs::create_dir_all(&folder)?;
    // The pictures for the console's own browser: those of another save, if there is one.
    for file in pictures.and_then(|p| std::fs::read_dir(p).ok()).into_iter().flatten().flatten() {
        if file.path().extension().is_some_and(|e| e == "ico" || e == "sys") { let _ = std::fs::copy(file.path(), folder.join(file.file_name())); }
    }
    std::fs::write(folder.join(name(n)), save)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seconds: u32) -> Vec<u8> {
        let mut s = vec![0; SIZE];
        for (k, name) in [(1, 6u8), (2, 11)] { s[SUMMARY + CHARACTERS + k * CHARACTER] = name; }
        s[SUMMARY + CHARACTERS + 4..][..4].copy_from_slice(&520u32.to_le_bytes());
        s[0x10..0x14].copy_from_slice(&seconds.to_le_bytes());
        s[SUMMARY + SECONDS..][..4].copy_from_slice(&seconds.to_le_bytes());
        s[SUMMARY + PARTY..][..20].fill(0xff);
        s[SUMMARY + PARTY] = 0;
        s[0x1d] = 1;
        s[1000] = 255;
        seal(&mut s);
        s
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("openfayth-saves-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn alone_or_among_other_files() {
        let d = folder("search");
        let (a, b) = (sample(60), sample(61));
        // Steam and Switch add bytes after; other containers put several files in a row.
        std::fs::write(d.join("ffx_000"), [&a[..], &[0; 1032]].concat()).unwrap();
        std::fs::write(d.join("two.psu"), [&[7; 1536][..], &a, &[0; 776], &b, &[0; 3]].concat()).unwrap();
        let mut damaged = a.clone();
        damaged[3000] ^= 1;
        std::fs::write(d.join("damaged"), damaged).unwrap();
        std::fs::write(d.join("short"), &a[..100]).unwrap();
        assert_eq!(read(&d.join("ffx_000")), Ok(vec![a.clone()]));
        assert_eq!(read(&d.join("two.psu")), Ok(vec![a, b]));
        for name in ["damaged", "short"] { assert_eq!(read(&d.join(name)), Err(Refusal::Nothing), "{name}"); }
        assert_eq!(read(&d.join("absent")), Err(Refusal::Unreadable));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn progress_in_memory() {
        let mut s = sample(90);
        let mut memory = vec![0; 32 << 20];
        memory[0x31_9500..][..SIZE - SUMMARY].copy_from_slice(&s[SUMMARY..]);
        let found = from_memory(&memory).unwrap();
        assert!(is_save(&found));
        (s[0], s[5]) = (1, 0);
        s[6..12].fill(0xff);
        assert_eq!(found, s);
        assert_eq!(from_memory(&vec![0; 32 << 20]), None);
    }

    #[test]
    fn in_the_first_free_place() {
        let d = folder("write");
        assert!(write(&d, "SCES-50491", sample(1)).unwrap());
        assert!(!write(&d, "SCES-50491", sample(1)).unwrap());
        std::fs::write(d.join("BESCES-50491FF090600/x.ico"), "i").unwrap();
        assert!(write(&d, "SCES-50491", sample(2)).unwrap());
        let second = d.join("BESCES-50491FF090601");
        let there = std::fs::read(second.join("BESCES-50491FF090601")).unwrap();
        assert!(is_save(&there) && there[4] == 1 && second.join("x.ico").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// `SAVES_TRIAL=<files separated by :>` with real files; `SAVES_OUT`: folder where a card is made of each.
    #[test]
    fn real_files() {
        for f in std::env::var("SAVES_TRIAL").unwrap_or_default().split(':').filter(|f| !f.is_empty()) {
            let r = read(Path::new(f)).map(|l| l.iter().map(|s| (u32_at(s, 0x10), u32_at(s, 0x14), u16_at(s, 0x18), u16_at(s, SUMMARY + 4), u16_at(s, SUMMARY + 0xbec))).collect::<Vec<_>>());
            if let (Some(out), Ok(l)) = (std::env::var_os("SAVES_OUT"), read(Path::new(f))) {
                let card = Path::new(&out).join(Path::new(f).file_stem().unwrap());
                for s in l { write(&card, "SCES-50491", s).unwrap(); }
            }
            println!("{f}: (seconds, gil, area, map, story) {r:?}");
        }
    }
}
