//! Language packs: `language-<name>.bin`, extracted by the player from another European disc.
//!
//! The five European discs share the same file numbering; only some files depend on the language. A pack holds those
//! files. When packs are present, `DiscValue` presents ONE virtual disc for all languages: each translated file keeps the
//! room of its longest version, on the disc and (file 15) in memory, so nothing moves when the language changes.
//! `select` then only decides whose bytes are read: it can be called while the game runs.
use std::fs::File;
use std::io::{BufWriter, Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicU8, Ordering::Relaxed}, Arc, Mutex, RwLock};

use crate::disc_image::DiscValue;

const MAGIC: &[u8; 8] = b"FFXLANG1";
const VERSION: u32 = 1;
const SECTOR: u64 = 2048;
/// Sector and size of the file table (`cdrom.mdg`).
const TABLE_SECTOR: u64 = 280;
pub const TABLE_BYTES: usize = 0x20000;
/// Sector right after the table: first file number of each folder (u16, 0xFFFF = no such folder).
pub const FOLDER_SECTOR: u64 = 344;
/// File holding the unpacked size of every file, in units of 8 bytes (three bytes each): the room the game reserves.
const SIZES_FILE: usize = 15;
const SECTOR_MASK: u32 = 0x3f_ffff;
/// Entries below this number (program, system files) are never replaced.
const FIRST_REPLACEABLE: u32 = 13;
const MAX_FILE_SECTORS: u32 = 2048;

/// Numbers (inclusive ranges) of the files whose content depends on the language, found by comparing the European
/// discs. Battle modules (9072..=9785) only differ by addresses and always come from the base disc.
const FILES: &[(u32, u32)] = &[
    (13, 13), (15, 16), (358, 358), (362, 363), (365, 366), (368, 369), (377, 405), (410, 410),
    (412, 412), (414, 414), (416, 421), (428, 428), (434, 434), (470, 470), (482, 482), (506, 506),
    (513, 513), (531, 531), (567, 567), (570, 570), (801, 801), (819, 819), (837, 837), (855, 855),
    (873, 873), (891, 891), (909, 909), (927, 927), (945, 945), (963, 963), (981, 981), (984, 984),
    (1017, 1017), (1020, 1020), (1251, 1251), (1269, 1269), (1287, 1287), (1305, 1305), (1323, 1323), (1341, 1341),
    (1359, 1359), (1377, 1377), (1395, 1395), (1413, 1413), (1431, 1431), (1449, 1449), (1467, 1467), (1485, 1485),
    (1503, 1503), (1521, 1521), (1539, 1539), (1557, 1557), (1575, 1575), (1593, 1593), (1611, 1611), (1629, 1629),
    (1647, 1647), (1665, 1665), (1683, 1683), (1719, 1719), (1737, 1737), (1755, 1755), (1773, 1773), (1791, 1791),
    (1809, 1809), (1827, 1827), (1845, 1845), (1863, 1863), (1881, 1881), (1899, 1899), (1917, 1917), (1935, 1935),
    (1953, 1953), (1971, 1971), (1989, 1989), (2007, 2007), (2025, 2025), (2043, 2043), (2061, 2061), (2079, 2079),
    (2097, 2097), (2115, 2115), (2133, 2133), (2151, 2151), (2169, 2169), (2187, 2187), (2205, 2205), (2223, 2223),
    (2241, 2241), (2259, 2259), (2277, 2277), (2295, 2295), (2313, 2313), (2349, 2349), (2367, 2367), (2385, 2385),
    (2403, 2403), (2421, 2421), (2439, 2439), (2457, 2457), (2475, 2475), (2493, 2493), (2529, 2529), (2547, 2547),
    (2583, 2583), (2601, 2601), (2619, 2619), (2637, 2637), (2655, 2655), (2673, 2673), (2691, 2691), (2709, 2709),
    (2727, 2727), (2745, 2745), (2763, 2763), (2799, 2799), (2817, 2817), (2835, 2835), (2853, 2853), (2871, 2871),
    (2889, 2889), (2907, 2907), (2925, 2925), (2943, 2943), (2961, 2961), (2979, 2979), (2997, 2997), (3015, 3015),
    (3033, 3033), (3051, 3051), (3069, 3069), (3087, 3087), (3105, 3105), (3123, 3123), (3141, 3141), (3159, 3159),
    (3177, 3177), (3195, 3195), (3213, 3213), (3231, 3231), (3249, 3249), (3267, 3267), (3285, 3285), (3303, 3303),
    (3321, 3321), (3339, 3339), (3357, 3357), (3375, 3375), (3393, 3393), (3411, 3411), (3429, 3429), (3447, 3447),
    (3465, 3465), (3483, 3483), (3501, 3501), (3519, 3519), (3537, 3537), (3555, 3555), (3573, 3573), (3591, 3591),
    (3609, 3609), (3627, 3627), (3645, 3645), (3663, 3663), (3681, 3681), (3699, 3699), (3717, 3717), (3735, 3735),
    (3753, 3753), (3771, 3771), (3789, 3789), (3807, 3807), (3825, 3825), (3843, 3843), (3879, 3879), (3897, 3897),
    (3915, 3915), (3933, 3933), (3951, 3951), (3969, 3969), (3987, 3987), (4005, 4005), (4023, 4023), (4041, 4041),
    (4059, 4059), (4077, 4077), (4095, 4095), (4113, 4113), (4131, 4131), (4149, 4149), (4167, 4167), (4185, 4185),
    (4203, 4203), (4221, 4221), (4239, 4239), (4257, 4257), (4275, 4275), (4293, 4293), (4311, 4311), (4329, 4329),
    (4347, 4347), (4365, 4365), (4383, 4383), (4419, 4419), (4437, 4437), (4455, 4455), (4473, 4473), (4491, 4491),
    (4509, 4509), (4527, 4527), (4545, 4545), (4563, 4563), (4581, 4581), (4599, 4599), (4725, 4725), (4743, 4743),
    (4761, 4761), (4779, 4779), (4797, 4797), (4815, 4815), (4851, 4851), (4869, 4869), (4887, 4887), (4905, 4905),
    (4923, 4923), (4959, 4959), (4977, 4977), (4995, 4995), (5013, 5013), (5049, 5049), (5067, 5067), (5085, 5085),
    (5103, 5103), (5121, 5121), (5139, 5139), (5157, 5157), (5175, 5175), (5193, 5193), (5211, 5211), (5247, 5247),
    (5265, 5265), (5283, 5283), (5301, 5301), (5319, 5319), (5337, 5337), (5355, 5355), (5373, 5373), (5391, 5391),
    (5409, 5409), (5427, 5427), (5445, 5445), (5463, 5463), (5481, 5481), (5499, 5499), (5535, 5535), (5553, 5553),
    (5589, 5589), (5607, 5607), (5625, 5625), (5643, 5643), (5661, 5661), (5679, 5679), (5697, 5697), (5715, 5715),
    (5733, 5733), (5751, 5751), (5769, 5769), (5787, 5787), (5805, 5805), (5823, 5823), (5841, 5841), (5859, 5859),
    (5877, 5877), (5895, 5895), (5931, 5931), (5949, 5949), (5967, 5967), (6003, 6003), (6021, 6021), (6039, 6039),
    (6057, 6057), (6075, 6075), (6093, 6093), (6111, 6111), (6129, 6129), (6147, 6147), (6165, 6165), (6183, 6183),
    (6201, 6201), (6219, 6219), (6237, 6237), (6255, 6255), (6273, 6273), (6309, 6309), (6345, 6345), (6363, 6363),
    (6381, 6381), (6399, 6399), (6417, 6417), (6420, 6420), (6435, 6435), (6453, 6453), (6471, 6471), (6489, 6489),
    (6507, 6507), (6525, 6525), (6543, 6543), (6561, 6561), (6579, 6579), (6597, 6597), (6615, 6615), (6651, 6651),
    (6759, 6759), (6777, 6777), (6795, 6795), (6831, 6831), (6903, 6903), (6921, 6921), (7011, 7011), (7029, 7029),
    (7047, 7047), (7065, 7065), (7083, 7083), (7101, 7101), (7119, 7119), (7137, 7137), (7173, 7173), (7191, 7191),
    (7209, 7209), (7245, 7245), (7263, 7263), (7281, 7281), (7299, 7299), (7353, 7353), (7371, 7371), (7389, 7389),
    (7407, 7407), (7425, 7425), (7443, 7443), (7461, 7461), (7479, 7479), (7497, 7497), (7515, 7515), (7533, 7533),
    (7551, 7551), (7569, 7569), (7750, 7751), (7757, 7758), (7762, 7762), (7766, 7769), (7773, 7773), (7776, 7776),
    (7869, 7870), (7872, 7881), (7894, 8348), (8350, 8355), (8363, 8363), (8365, 8369), (8376, 9071),
];

/// Numbers of the files whose content depends on the language.
pub fn replaceable() -> impl Iterator<Item = u32> { FILES.iter().flat_map(|&(a, b)| a..=b) }

/// The English disc (SCES-50490) lacks one folder of `ENGLISH_GAP.1` files, starting at number `ENGLISH_GAP.0`:
/// the later files are numbered that much lower. Packs always use the numbering of the four other discs.
const ENGLISH_GAP: (u32, u32) = (434, 28);

/// Number, on the disc of `language`, of the file that has number `common` on the other European discs.
pub fn source_number(common: u32, language: Language) -> Option<u32> {
    let (first, count) = ENGLISH_GAP;
    if language != Language::English || common < first { Some(common) } else { common.checked_sub(count).filter(|&n| n >= first) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language { French, English, German, Italian, Spanish }

impl Language {
    pub const ALL: [Language; 5] = [Language::French, Language::English, Language::German, Language::Italian, Language::Spanish];

    /// 1 to 5, as stored in packs and settings (0 means "the disc's language").
    pub fn id(self) -> u8 { self as u8 + 1 }
    pub fn from_id(id: u32) -> Option<Language> { Self::ALL.get((id as usize).checked_sub(1)?).copied() }
    pub fn name(self) -> &'static str { ["french", "english", "german", "italian", "spanish"][self as usize] }
    pub fn file_name(self) -> String { format!("language-{}.bin", self.name()) }
    /// German and Spanish data use one more effect (Game Over, 0x2C9).
    pub fn has_extra_effect(self) -> bool { matches!(self, Language::German | Language::Spanish) }
    /// Language word of the program, address 0x567EB0.
    fn word(self) -> u32 { [0x103, 0x106, 0x102, 0x104, 0x105][self as usize] }
    pub fn program(self) -> &'static str { ["SCES_504.91", "SCES_504.90", "SCES_504.92", "SCES_504.93", "SCES_504.94"][self as usize] }
}

fn invalid(m: impl Into<String>) -> Error { Error::new(ErrorKind::InvalidData, m.into()) }

/// Language of a European disc, from the program name in its root directory.
pub fn disc_language(iso: &Path) -> Option<Language> {
    let mut disc = DiscValue::open_raw(iso).ok()?;
    let mut root = vec![0; SECTOR as usize];
    disc.seek(SeekFrom::Start(261 * SECTOR)).ok()?;
    disc.read_exact(&mut root).ok()?;
    Language::ALL.into_iter().find(|l| root.windows(11).any(|w| w == l.program().as_bytes()))
}

/// Language word of the program (entry 0, at `sector`): address 0x567EB0, file offset 0x1000 + 0x467EB0.
fn read_word(disc: &mut DiscValue, sector: u32) -> Result<u32> {
    let mut word = [0; 4];
    disc.seek(SeekFrom::Start(sector as u64 * SECTOR + 0x1000 + 0x46_7eb0))?;
    disc.read_exact(&mut word)?;
    Ok(u32::from_le_bytes(word))
}

/// The disc's file table: raw words, and the number of meaningful ones (the last one bounds the last file).
fn read_table(disc: &mut DiscValue) -> Result<(Vec<u32>, usize)> {
    let mut raw = vec![0; TABLE_BYTES];
    disc.seek(SeekFrom::Start(TABLE_SECTOR * SECTOR))?;
    disc.read_exact(&mut raw)?;
    let words: Vec<u32> = raw.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
    let mut n = 1;
    while n < words.len() && words[n] & SECTOR_MASK >= words[n - 1] & SECTOR_MASK { n += 1; }
    if n < 400 { return Err(invalid("unreadable file table")); }
    Ok((words, n))
}

/// One file of a pack.
#[derive(Clone, Copy, Debug)]
struct PackFile {
    number: u32,
    /// Flags and padding: bits 22..32 of its table word.
    attributes: u32,
    sectors: u32,
    /// Position of its data in the pack.
    offset: u64,
}

struct Header {
    language: Language,
    word: u32,
    /// Number of table words of the source disc.
    entries: u32,
    files: Vec<PackFile>,
}

/// Reads and checks a pack header. The file is untrusted: every number and size is verified.
fn read_header(f: &mut File) -> Result<Header> {
    let length = f.metadata()?.len();
    let mut head = [0u8; 24];
    f.read_exact(&mut head).map_err(|_| invalid("file too short"))?;
    if head[..8] != MAGIC[..] { return Err(invalid("not a language pack")); }
    let w = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    if w(8) != VERSION { return Err(invalid("unsupported pack version")); }
    let language = Language::from_id(w(12) & 0xffff).ok_or_else(|| invalid("unknown language"))?;
    let (word, entries, count) = (w(16), w(12) >> 16, w(20) as usize);
    if count == 0 || count > 8192 { return Err(invalid("damaged pack (file count)")); }
    let mut table = vec![0; 12 * count];
    f.read_exact(&mut table).map_err(|_| invalid("file too short"))?;
    let mut offset = (24 + table.len() as u64).next_multiple_of(SECTOR);
    let mut files: Vec<PackFile> = Vec::with_capacity(count);
    for e in table.chunks_exact(12) {
        let w = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
        let p = PackFile { number: w(0), attributes: w(4), sectors: w(8), offset };
        let ordered = files.last().map_or(p.number >= FIRST_REPLACEABLE, |q| p.number > q.number);
        if !ordered || p.number + 1 >= entries || p.sectors > MAX_FILE_SECTORS || p.attributes & SECTOR_MASK != 0 {
            return Err(invalid("damaged pack (file list)"));
        }
        offset += p.sectors as u64 * SECTOR;
        files.push(p);
    }
    if offset > length { return Err(invalid("file too short")); }
    Ok(Header { language, word, entries, files })
}

/// Where a run of the virtual disc comes from: a byte position in the base disc, in a translated file (its index and the
/// position in it), in the rebuilt table or in the rebuilt file of sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source { Disc(u64), Text(usize, u64), Table(u64), Sizes(u64) }

impl Source {
    fn shifted(self, d: u64) -> Source {
        match self { Source::Disc(p) => Source::Disc(p + d), Source::Text(i, p) => Source::Text(i, p + d), Source::Table(p) => Source::Table(p + d), Source::Sizes(p) => Source::Sizes(p + d) }
    }
}

/// One version of a translated file: byte position and length in the base disc (`pack` = None) or in a pack.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part { pub(crate) pack: Option<usize>, pub(crate) offset: u64, pub(crate) bytes: u64 }

struct Text { number: u32, packed: bool, parts: [Option<Part>; 5] }

/// The virtual disc: contiguous runs `(start, length, source)` in bytes.
pub(crate) struct Virtual {
    runs: Vec<(u64, u64, Source)>,
    /// File table and folders, in the numbering of the four non-English discs.
    pub(crate) table: Vec<u8>,
    pub(crate) sizes: Vec<u8>,
    texts: Vec<Text>,
    pub(crate) packs: Vec<PathBuf>,
    base: PathBuf,
    /// Languages that can be selected, each with its language word (program address 0x567EB0).
    words: [Option<u32>; 5],
    disc: Language,
    pub(crate) length: u64,
}

impl Virtual {
    /// Run containing `position`: its source at that position and the bytes left in it.
    pub(crate) fn at(&self, position: u64) -> Option<(Source, u64)> {
        let i = self.runs.partition_point(|r| r.0 <= position).checked_sub(1)?;
        let (start, length, source) = self.runs[i];
        let d = position - start;
        (d < length).then(|| (source.shifted(d), length - d))
    }

    /// Version of translated file `index` in the selected language.
    pub(crate) fn part(&self, index: usize) -> Option<Part> { self.part_in(index, self.selected()) }
    pub(crate) fn number(&self, index: usize) -> u32 { self.texts[index].number }
    fn part_in(&self, index: usize, language: Language) -> Option<Part> { let p = &self.texts[index].parts; p[language as usize].or(p[self.disc as usize]) }
    fn selected(&self) -> Language { Language::from_id(SELECTED.load(Relaxed) as u32).filter(|&l| self.words[l as usize].is_some()).unwrap_or(self.disc) }

    fn push(&mut self, length: u64, source: Source) {
        if length == 0 { return; }
        if let Some(last) = self.runs.last_mut() {
            if matches!((last.2, source), (Source::Disc(a), Source::Disc(b)) if a + last.1 == b) { last.1 += length; self.length += length; return; }
        }
        self.runs.push((self.length, length, source));
        self.length += length;
    }
}

/// Bytes really used by a file of `sectors` sectors with this table word.
fn used(word: u32, sectors: u64) -> u64 { (sectors * SECTOR).saturating_sub((word >> 24) as u64 * 8) }

/// The base disc and any number of packs (none is useful for an English disc: it gets the common numbering).
fn build(base: &Path, packs: &[PathBuf]) -> Result<Virtual> {
    let own = disc_language(base).ok_or_else(|| invalid("not a European disc"))?;
    let mut disc = DiscValue::open_raw(base)?;
    let disc_length = disc.seek(SeekFrom::End(0))?;
    let (mut words, mut n) = read_table(&mut disc)?;
    let mut folders = vec![0; SECTOR as usize];
    disc.seek(SeekFrom::Start(FOLDER_SECTOR * SECTOR))?;
    disc.read_exact(&mut folders)?;
    let mut selectable = [None; 5];
    selectable[own as usize] = Some(own.word());
    let (gap, count) = (ENGLISH_GAP.0 as usize, ENGLISH_GAP.1 as usize);
    // Sizes in the common numbering: the files that the English disc lacks are empty.
    let common_sizes = |mut v: Vec<u8>, l: Language| { if l == Language::English && v.len() >= 3 * gap { v.splice(3 * gap..3 * gap, std::iter::repeat_n(0, 3 * count)); } v };
    let (at, len) = ((words[SIZES_FILE] & SECTOR_MASK) as u64 * SECTOR, used(words[SIZES_FILE], ((words[SIZES_FILE + 1] & SECTOR_MASK) - (words[SIZES_FILE] & SECTOR_MASK)) as u64));
    let mut sizes = vec![0; len as usize];
    disc.seek(SeekFrom::Start(at))?;
    disc.read_exact(&mut sizes)?;
    let mut sizes = common_sizes(sizes, own);
    if own == Language::English {
        let here = words[gap] & SECTOR_MASK;
        words.splice(gap..gap, std::iter::repeat_n(here, count));
        words.truncate(TABLE_BYTES / 4);
        n += count;
        for f in folders.chunks_exact_mut(2) {
            let v = u16::from_le_bytes([f[0], f[1]]);
            if v != u16::MAX && v as usize >= gap { f.copy_from_slice(&(v + count as u16).to_le_bytes()); }
        }
    }
    sizes.resize((3 * n).next_multiple_of(16).max(sizes.len()), 0);
    let mut headers = Vec::new();
    for p in packs {
        let mut f = File::open(p)?;
        let h = read_header(&mut f)?;
        if h.entries as usize != n { return Err(invalid(format!("{} does not match the disc's file table", p.display()))); }
        if selectable[h.language as usize].is_some() { continue; }
        // Room for the longest version of each translated file.
        let e = h.files.iter().find(|e| e.number as usize == SIZES_FILE).ok_or_else(|| invalid("pack without file sizes"))?;
        let mut theirs = vec![0; used(e.attributes, e.sectors as u64) as usize];
        f.seek(SeekFrom::Start(e.offset))?;
        f.read_exact(&mut theirs)?;
        let theirs = common_sizes(theirs, h.language);
        let value = |t: &[u8], i: usize| t.get(3 * i..3 * i + 3).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], 0]));
        for e in &h.files {
            let i = e.number as usize;
            let v = value(&theirs, i).max(value(&sizes, i));
            if let Some(b) = sizes.get_mut(3 * i..3 * i + 3) { b.copy_from_slice(&v.to_le_bytes()[..3]); }
        }
        selectable[h.language as usize] = Some(h.word);
        headers.push((p.clone(), h));
    }
    let mut v = Virtual { runs: Vec::new(), table: Vec::new(), sizes, texts: Vec::new(), packs: headers.iter().map(|h| h.0.clone()).collect(), base: identity(base), words: selectable, disc: own, length: 0 };
    let first = (words[0] & SECTOR_MASK) as u64;
    let mut new_words = words.clone();
    let mut files: Vec<_> = headers.iter().map(|h| h.1.files.iter().peekable()).collect();
    let mut sector = first;
    // System area before the first file; the table sectors are served from the rebuilt table.
    v.push(first * SECTOR, Source::Disc(0));
    for i in 0..n - 1 {
        let (old, next) = ((words[i] & SECTOR_MASK) as u64, (words[i + 1] & SECTOR_MASK) as u64);
        let mut parts = [None; 5];
        let mut flags = words[i] >> 22 & 3;
        for (k, f) in files.iter_mut().enumerate() {
            let Some(e) = f.next_if(|e| e.number as usize == i) else { continue };
            let bytes = used(e.attributes, e.sectors as u64);
            if next == old { flags = e.attributes >> 22 & 3; }
            if bytes > 0 && e.attributes >> 22 & 3 != flags { return Err(invalid(format!("file {i} is stored differently in {}", headers[k].0.display()))); }
            parts[headers[k].1.language as usize] = Some(Part { pack: Some(k), offset: e.offset, bytes });
        }
        let (sectors, source) = if i == SIZES_FILE {
            let sectors = (v.sizes.len() as u64).div_ceil(SECTOR);
            new_words[i] = ((sectors * SECTOR - v.sizes.len() as u64) / 8 << 24) as u32;
            (sectors, Source::Sizes(0))
        } else if parts.iter().any(Option::is_some) {
            parts[own as usize] = Some(Part { pack: None, offset: old * SECTOR, bytes: used(words[i], next - old) });
            let longest = parts.iter().flatten().map(|p| p.bytes).max().unwrap_or(0);
            let sectors = longest.div_ceil(SECTOR);
            v.texts.push(Text { number: i as u32, packed: flags & 1 != 0, parts });
            new_words[i] = flags << 22 | ((sectors * SECTOR - longest) / 8 << 24) as u32;
            (sectors, Source::Text(v.texts.len() - 1, 0))
        } else { new_words[i] &= !SECTOR_MASK; (next - old, Source::Disc(old * SECTOR)) };
        new_words[i] |= sector as u32;
        v.push(sectors * SECTOR, source);
        sector += sectors;
    }
    if sector >= crate::voices::SECTOR_VOICE as u64 { return Err(invalid("the virtual disc would be too large")); }
    new_words[n - 1] = words[n - 1] & !SECTOR_MASK | sector as u32;
    let end = (words[n - 1] & SECTOR_MASK) as u64 * SECTOR;
    v.push(disc_length.saturating_sub(end), Source::Disc(end));
    v.table = new_words.iter().flat_map(|w| w.to_le_bytes()).collect();
    v.table.extend(folders);
    overlay_table(&mut v);
    Ok(v)
}

/// Splits the runs covering the table sectors so that they read the rebuilt table.
fn overlay_table(v: &mut Virtual) {
    let (a, b) = (TABLE_SECTOR * SECTOR, TABLE_SECTOR * SECTOR + v.table.len() as u64);
    let runs = std::mem::take(&mut v.runs);
    for (start, length, source) in runs {
        let end = start + length;
        if end <= a || start >= b { v.runs.push((start, length, source)); continue; }
        if start < a { v.runs.push((start, a - start, source)); }
        let (s, e) = (start.max(a), end.min(b));
        v.runs.push((s, e - s, Source::Table(s - a)));
        if end > b { v.runs.push((b, end - b, source.shifted(b - start))); }
    }
}

/// Canonical name of a disc image (or of its first part).
fn identity(p: &Path) -> PathBuf {
    let mut part = p.as_os_str().to_owned();
    part.push(".001");
    p.canonicalize().or_else(|_| Path::new(&part).canonicalize()).unwrap_or_else(|_| p.into())
}

static ACTIVE: RwLock<Option<Arc<Virtual>>> = RwLock::new(None);
/// Identifier of the selected language; 0: the disc's.
static SELECTED: AtomicU8 = AtomicU8::new(0);
/// Translated files last read by the game, the most recent at the end.
static RECENT: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn get() -> Option<Arc<Virtual>> { ACTIVE.read().unwrap_or_else(|e| e.into_inner()).clone() }

/// From now on `DiscValue::open_data(base)` reads the virtual disc made of `base` and these packs. On error nothing changes.
/// Nothing to do for a non-English disc without packs.
pub fn prepare(base: &Path, packs: &[PathBuf]) -> Result<()> {
    if packs.is_empty() && disc_language(base) != Some(Language::English) { return Ok(()); }
    let v = build(base, packs)?;
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(v));
    Ok(())
}

/// Language whose files are read from now on; false (and nothing changes) if no pack holds it.
pub fn select(language: Language) -> bool {
    let known = get().is_some_and(|v| v.words[language as usize].is_some());
    if known { SELECTED.store(language.id(), Relaxed); }
    known
}

/// `prepare` with a single pack, then `select` its language.
pub fn activate(base: &Path, pack: &Path) -> Result<Language> {
    let language = read_header(&mut File::open(pack)?)?.language;
    prepare(base, &[pack.into()])?;
    if select(language) { Ok(language) } else { Err(invalid("nothing to do with this pack")) }
}

pub fn deactivate() { *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = None; SELECTED.store(0, Relaxed); }

/// The virtual disc to use for this image, if there is one.
pub(crate) fn virtual_for(path: &Path) -> Option<Arc<Virtual>> { get().filter(|v| identity(path) == v.base) }

/// Selected language and its language word (program address 0x567EB0); None without a virtual disc.
pub fn active() -> Option<(Language, u32)> { let v = get()?; let l = v.selected(); Some((l, v.words[l as usize]?)) }

/// Language whose language word this is, among those that can be selected.
pub fn of_word(word: u32) -> Option<Language> { let v = get()?; Language::ALL.into_iter().find(|&l| v.words[l as usize] == Some(word)) }

/// The rebuilt file of sizes (file 15): a game started with another one reserved other rooms.
pub fn sizes() -> Option<Vec<u8>> { get().map(|v| v.sizes.clone()) }

/// The game has just read translated file `number`.
pub(crate) fn note_read(number: u32) {
    let mut r = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    if r.last() == Some(&number) { return; }
    r.retain(|&n| n != number);
    r.push(number);
    if r.len() > 64 { r.remove(0); }
}
pub fn recent() -> Vec<u32> { RECENT.lock().unwrap_or_else(|e| e.into_inner()).clone() }

/// Unpacked contents of these translated files in `language` (missing or unreadable ones are left out).
pub fn contents(numbers: &[u32], language: Language) -> Vec<(u32, Vec<u8>)> {
    let Some(v) = get() else { return Vec::new() };
    let Ok(mut disc) = DiscValue::open_raw(&v.base).or_else(|_| DiscValue::open_raw(v.base.with_extension(""))) else { return Vec::new() };
    let mut packs: Vec<Option<File>> = v.packs.iter().map(|p| File::open(p).ok()).collect();
    numbers.iter().filter_map(|&number| {
        let i = v.texts.binary_search_by_key(&number, |t| t.number).ok()?;
        let p = v.part_in(i, language)?;
        let mut b = vec![0; p.bytes as usize];
        match p.pack {
            None => { disc.seek(SeekFrom::Start(p.offset)).ok()?; disc.read_exact(&mut b).ok()?; }
            Some(k) => { let f = packs[k].as_mut()?; f.seek(SeekFrom::Start(p.offset)).ok()?; f.read_exact(&mut b).ok()?; }
        }
        Some((number, if v.texts[i].packed { crate::lz::decompress(&b).ok()? } else { b }))
    }).collect()
}

/// Where packs are looked for: next to the game, then next to the disc image (`FFX_ISO`).
pub fn directories() -> Vec<PathBuf> {
    let mut d = vec![PathBuf::from(".")];
    let beside = std::env::var_os("FFX_ISO").and_then(|i| Path::new(&i).parent().map(Path::to_path_buf));
    d.extend(beside.filter(|p| !p.as_os_str().is_empty()));
    d
}

/// Path of the pack of `language` in the first of these directories that holds a readable one, even under another name.
pub fn find(language: Language, directories: &[PathBuf]) -> Option<PathBuf> {
    directories.iter().map(|d| d.join(language.file_name())).chain(crate::files_with(directories, "bin"))
        .find(|p| File::open(p).ok().and_then(|mut f| read_header(&mut f).ok()).is_some_and(|h| h.language == language))
}

/// Writes the language pack of `iso` to `out` (under a temporary name first). `base`, if given, is the disc it will be
/// used with: its table must have the same numbering. `progress` receives 0 to 1.
pub fn extract(iso: &Path, base: Option<&Path>, out: &Path, mut progress: impl FnMut(f32)) -> Result<Language> {
    let language = disc_language(iso).ok_or_else(|| invalid("not a European Final Fantasy X disc (SCES-50490 to 50494)"))?;
    let mut disc = DiscValue::open_raw(iso)?;
    let (words, n) = read_table(&mut disc)?;
    // Table size in the common numbering.
    let common = if language == Language::English { n + ENGLISH_GAP.1 as usize } else { n };
    if let Some(b) = base {
        if read_table(&mut DiscValue::open_raw(b)?)?.1 != common { return Err(invalid("the two discs do not number their files alike")); }
    }
    let span = |i: usize| ((words[i] & SECTOR_MASK) as u64, ((words[i + 1] & SECTOR_MASK) - (words[i] & SECTOR_MASK)) as u64);
    let word = read_word(&mut disc, words[0] & SECTOR_MASK)?.to_le_bytes();
    // (common number, number on the source disc)
    let numbers: Vec<(u32, usize)> = FILES.iter().flat_map(|&(a, b)| a..=b)
        .filter_map(|c| source_number(c, language).map(|s| (c, s as usize))).filter(|&(_, s)| s + 1 < n).collect();
    let mut head = MAGIC.to_vec();
    for v in [VERSION, language.id() as u32 | (common as u32) << 16] { head.extend(v.to_le_bytes()); }
    head.extend(word);
    head.extend((numbers.len() as u32).to_le_bytes());
    let mut total = 0;
    for &(number, i) in &numbers {
        let sectors = span(i).1;
        if sectors > MAX_FILE_SECTORS as u64 { return Err(invalid(format!("file {i} is unexpectedly large"))); }
        total += sectors;
        for v in [number, words[i] & !SECTOR_MASK, sectors as u32] { head.extend(v.to_le_bytes()); }
    }
    head.resize(head.len().next_multiple_of(SECTOR as usize), 0);
    let temporary = out.with_extension("tmp");
    let written = (|| -> Result<()> {
        let mut s = BufWriter::with_capacity(1 << 20, File::create(&temporary)?);
        s.write_all(&head)?;
        let mut done = 0;
        let mut data = Vec::new();
        for &(_, i) in &numbers {
            let (start, sectors) = span(i);
            data.resize((sectors * SECTOR) as usize, 0);
            disc.seek(SeekFrom::Start(start * SECTOR))?;
            disc.read_exact(&mut data)?;
            s.write_all(&data)?;
            done += sectors;
            progress(done as f32 / total.max(1) as f32);
        }
        s.into_inner().map_err(|e| e.into_error())?.sync_all()
    })();
    if let Err(e) = written.and_then(|_| std::fs::rename(&temporary, out)) {
        let _ = std::fs::remove_file(&temporary);
        return Err(e);
    }
    Ok(language)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRIES: usize = 500;

    /// A tiny disc: file `i` starts at sector 400 + i, one sector filled with `fill`.
    fn disc(path: &Path, fill: u8) {
        let mut bytes = vec![0u8; (400 + ENTRIES + 2) * SECTOR as usize];
        for i in 0..ENTRIES {
            let p = (TABLE_SECTOR * SECTOR) as usize + 4 * i;
            bytes[p..p + 4].copy_from_slice(&(400 + i as u32).to_le_bytes());
            if i + 1 < ENTRIES { bytes[(400 + i) * 2048..][..2048].fill(fill ^ i as u8); }
        }
        let root = 261 * SECTOR as usize;
        bytes[root..root + 11].copy_from_slice(b"SCES_504.91");
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn virtual_disc() {
        let dir = std::env::temp_dir().join(format!("ffx_lang_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (base, pack) = (dir.join("base.iso"), dir.join("language-german.bin"));
        disc(&base, 0);
        // A pack with the sizes, replacing file 20 by two sectors and emptying file 22.
        let mut p = MAGIC.to_vec();
        for v in [VERSION, 3 | (ENTRIES as u32) << 16, 0x102, 3, 15, 0, 1, 20, 0, 2, 22, 0, 0] { p.extend(v.to_le_bytes()); }
        p.resize(4096, 0);
        p.extend([0xaa; 4096]);
        std::fs::write(&pack, &p[..p.len() - 1]).unwrap();
        assert!(activate(&base, &pack).is_err());
        std::fs::write(&pack, b"garbage").unwrap();
        assert!(activate(&base, &pack).is_err());
        std::fs::write(&pack, &p).unwrap();
        assert_eq!(activate(&base, &pack).unwrap(), Language::German);
        assert_eq!(find(Language::German, &[dir.clone()]), Some(pack.clone()));
        let mut iso = crate::iso::Iso::open_data(&base).unwrap();
        assert_eq!(iso.read_data(20).unwrap(), vec![0xaa; 4096]);
        assert_eq!(iso.read_data(21).unwrap(), vec![21; 2048]);
        assert_eq!(iso.read_data(23).unwrap(), vec![23; 2048]);
        // The same disc, without reopening anything, in the disc's language: same places, other bytes.
        assert_eq!((iso.inputs[21].sector_value, iso.inputs[23].sector_value), (422, 424));
        assert!(select(Language::French) && !select(Language::Spanish));
        assert_eq!(iso.read_data(20).unwrap(), [vec![20; 2048], vec![0; 2048]].concat());
        assert_eq!(iso.read_data(22).unwrap(), vec![22; 2048]);
        select(Language::German);
        assert_eq!(iso.read_data(22).unwrap(), vec![0; 2048]);
        // A read across a disc file, the pack and the next file.
        let mut d = DiscValue::open_data(&base).unwrap();
        d.seek(SeekFrom::Start(419 * SECTOR)).unwrap();
        let mut b = vec![0; 4 * 2048];
        d.read_exact(&mut b).unwrap();
        assert_eq!((b[0], b[2048], b[3 * 2048 - 1], b[3 * 2048]), (19, 0xaa, 0xaa, 21));
        assert_eq!(contents(&[20, 21], Language::German), vec![(20, vec![0xaa; 4096])]);
        deactivate();
        assert_eq!(crate::iso::Iso::open_data(&base).unwrap().read_data(20).unwrap(), vec![20; 2048]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_list() {
        assert!(FILES.windows(2).all(|w| w[0].1 < w[1].0));
        assert!(FILES[0].0 >= FIRST_REPLACEABLE && FILES.iter().all(|r| r.0 <= r.1 && (r.1 < 9072 || r.0 > 9785)));
    }
}
