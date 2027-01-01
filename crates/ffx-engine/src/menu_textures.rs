//! Menu images: each game draw designates an image by its address in graphics memory
//! (`tbp`) and its palette (`cbp`, `csa`). Here `tbp` becomes the RAM source that the game would have copied there
//! (ref/ffxdecomp/src/game/menu/to/to_20C188.c: TOTransTexture*, to_1FA0E8.c: TOMenuTransFace*), and
//! the image + palette pair becomes an ordinary RGBA image, kept from one image to the next.
use crate::map::Image;
use crate::interface::{u16_, u32_, u8_, ElementInterface, Interface};
use crate::Engine;
use std::collections::HashMap;

/// `g_TOClutPackAdrs`: 64x64 CT32 image of all the palettes, loaded at block 0x2EA0.
const PACKET_PALETTES: usize = 0x66b598;
const PACKET_BLOCK: u16 = 0x2ea0;
/// `g_TOFonts[5]`: {pixels, widths, _, width s16, height s16}.
pub(crate) const FONTS: usize = 0x66b530;
/// `g_TOLang`.
const LANGUAGE: usize = 0x68f190;

/// Source of the pixels of a menu image.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    /// `g_TOFonts[i]`, 4 bits.
    FontValue(u8),
    /// Same sheet as `FontValue`, for a text whose scope keeps the game's letters (see `police_nette::scope`).
    OriginalFont(u8),
    /// `g_TOMenuTexAdrs` (tbp 0x3E00) and `TOGetBtlMenuTexAdrs` (0x3F00), 8 bits 256x256.
    Menus,
    Battle,
    /// `g_TOIconTexAdrs` (0x3DC0), 4 bits 256x128.
    Icons,
    /// `g_TOTextureImage` (0x3D80), 4 bits 128x256.
    Symbols,
    /// `g_TOStrTexAdrs` (0x3F00 outside battle), 4 bits 512x128: names of the sphere grid and of the menus.
    Chains,
    /// Fixed addresses: small faces (0x3100), heroes (0x3A00), chimeras (0x3800), full-screen image (0x3800).
    SmallFaces,
    Hero,
    Aeons,
    Illustration,
    /// Sphere grid images, one per palette (`g_AbmapOef`), 8 bits.
    SphereGrid,
    /// Image `n` of the Help pages, kept when the game sends it (see `help_pages`).
    Help(u8),
}

impl Source {
    /// RAM address, width, height, 4 bits per texel.
    fn describe(self, ram: &[u8], cbp: u16) -> (usize, usize, usize, bool) {
        let pointer = |a: usize| u32_(ram, a) as usize & 0x1ff_ffff;
        match self {
            Source::FontValue(i) | Source::OriginalFont(i) => {
                let f = FONTS + 16 * i as usize;
                (pointer(f), u16_(ram, f + 12) as usize, u16_(ram, f + 14) as usize, true)
            }
            Source::Menus => (pointer(0x66b590), 256, 256, false),
            Source::Battle => (pointer(0x66b594), 256, 256, false),
            Source::Icons => (pointer(0x66b588), 256, 128, true),
            Source::Symbols => (pointer(0x66b584), 128, 256, true),
            Source::Chains => (pointer(0x66b58c), 512, 128, true),
            Source::SmallFaces => (0x1cc0000, 256, 128, false),
            Source::Hero => (0x1c80000, 512, 256, false),
            Source::Aeons => (0x1ca0000, 512, 256, false),
            Source::Illustration => (0x80_0000, 512, 416, false),
            Source::Help(_) => (0, 0, 0, false),
            Source::SphereGrid => crate::sphere_grid_2d::image_oef(ram, cbp).map_or((0, 0, 0, false), |i| (i.texels, i.width_value, i.height_value, false)),
        }
    }

    /// Source loaded at `tbp` for the glyphs (`TOGetFontInfo`, to_204080.c).
    pub fn font_value(ram: &[u8], tbp: u16) -> Option<Source> {
        let loaded_value = |i: u8| u32_(ram, FONTS + 16 * i as usize) != 0;
        let i = match tbp {
            0x3c00 => if u32_(ram, LANGUAGE) != 0 { 4 } else { 0 },
            0x3d40 => 4,
            // Only one of the extended fonts is loaded at a time.
            0x3d00 => [3, 2, 1].into_iter().find(|&i| loaded_value(i))?,
            _ => return None,
        };
        loaded_value(i).then_some(Source::FontValue(i))
    }
}

/// One menu image: pixels and palette.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub source: Source,
    /// Block of the CT32 palette (0x2EA0 to 0x2EDF).
    pub cbp: u16,
    /// Group of 16 colours for a 4-bit image.
    pub csa: u8,
}

/// Colours of a palette of the packet, in index order (CSM1 arrangement).
fn palette(ram: &[u8], cbp: u16, csa: u8, count_data: usize) -> Vec<[u8; 4]> {
    let packet = u32_(ram, PACKET_PALETTES) as usize;
    // Number of the 8x8 block in the CT32 page: even bits in x, odd in y.
    let n = cbp.wrapping_sub(PACKET_BLOCK) as usize;
    let bx = 8 * ((n & 1) | (n >> 1 & 2) | (n >> 2 & 4));
    let by = 8 * ((n >> 1 & 1) | (n >> 2 & 2) | (n >> 3 & 4));
    (0..count_data)
        .map(|i| {
            let e = (16 * csa as usize + i) & 255;
            let j = (e & 0xe7) | (e & 8) << 1 | (e & 16) >> 1;
            let a = packet + 4 * (64 * (by + j / 16) + bx + j % 16);
            std::array::from_fn(|k| u8_(ram, a + k))
        })
        .collect()
}

struct Case {
    key_value: Key,
    fingerprint: u64,
    size_value: (usize, usize),
    /// Number of the last image that verified it.
    view_value: u64,
    atlas: Option<usize>,
    wait_value: Option<Image>,
    /// The sheet holds the shoulder prompts of another controller.
    prompts: bool,
}

/// Name of a whole menu sheet in the player's pack, if it has it.
fn sheet_name(pack: &ffx_packs::Pack, pixels: &[u8], [w, h]: [usize; 2], four_bits: bool, palette: &[[u8; 4]]) -> Option<ffx_packs::Name> {
    let unpacked: Vec<u8>;
    let indices = if four_bits { unpacked = pixels.iter().flat_map(|b| [b & 15, b >> 4]).collect(); &unpacked[..] } else { pixels };
    let psm = if four_bits { ffx_packs::PSM_T4 } else { ffx_packs::PSM_T8 };
    pack.find_value(&ffx_packs::Texture { psm, width_value: w, height_value: h, indices, palette }, &[[0, 0, w, h]]).map(|n| n.0)
}

fn prompt_sheet(pixels: &[u8], size: [usize; 2]) -> bool {
    size == [256, 256] && crate::crisp_words::hash(pixels) == crate::crisp_words::PROMPT_SHEET
}

/// A shoulder prompt is a letter piece followed by a digit piece: the digit one takes the room of both and shows the
/// whole name, the letter one is flattened to nothing.
fn join_prompts(elements: &mut [ElementInterface], prompts: impl Fn(usize) -> bool) {
    // Left and top of a piece in the 256x256 sheet.
    let cell = |e: &ElementInterface| [(e.uv[0].min(e.uv[2]) * 256.0).round() as usize, (e.uv[1].min(e.uv[3]) * 256.0).round() as usize];
    for i in 0..elements.len() {
        let digit = elements[i];
        if !prompts(digit.atlas) { continue; }
        let second = match cell(&digit) { [176, 224] => true, [184, 224] => false, _ => continue };
        let [x, y] = digit.corners[0];
        let Some(j) = elements.iter().position(|e| e.atlas == digit.atlas && matches!(cell(e), [176 | 184, 240])
            && (e.corners[0][1] - y).abs() < 1.0 && (4.0..=20.0).contains(&(x - e.corners[0][0]))) else { continue };
        let right = cell(&elements[j])[0] == 184;
        let left = elements[j].corners[0][0];
        elements[j].corners = [elements[j].corners[0]; 4];
        let [u, v] = crate::crisp_words::prompt_cell(right, second);
        let e = &mut elements[i];
        (e.corners[0][0], e.corners[2][0]) = (left, left);
        e.uv = [u as f32 / 256.0, v as f32 / 256.0, (u + 8) as f32 / 256.0, (v + 16) as f32 / 256.0];
    }
}

/// Menu images already decoded. `index_value` uses the RAM only (game thread), `send_value` the GPU only.
#[derive(Default)]
pub struct Textures {
    cases: Vec<Case>,
    index: HashMap<Key, usize>,
    image: u64,
}

impl Textures {
    /// Start of an image: the animated palettes and the reloads will be checked again.
    pub fn new_image(&mut self) {
        self.image += 1;
    }

    /// Provisional index (> 0) to put in `ElementInterface::atlas`, and size of the image.
    /// `None` if the game has not loaded the source.
    pub fn index_value(&mut self, ram: &[u8], key_value: Key) -> Option<(usize, [f32; 2])> {
        let n_case = match self.index.get(&key_value) {
            Some(&n) => n,
            None => {
                self.cases.push(Case { key_value, fingerprint: 0, size_value: (0, 0), view_value: u64::MAX, atlas: None, wait_value: None, prompts: false });
                self.index.insert(key_value, self.cases.len() - 1);
                self.cases.len() - 1
            }
        };
        let image = self.image;
        let c = &mut self.cases[n_case];
        if c.view_value != image {
            c.view_value = image;
            if let Source::Help(n) = c.key_value.source {
                let (version, [l, h]) = crate::help_pages::version(n)?;
                if version != c.fingerprint { c.wait_value = crate::help_pages::image(n); }
                c.fingerprint = version;
                c.size_value = (l, h);
                return Some((n_case + 1, [l as f32, h as f32]));
            }
            let (a, l, h, four) = c.key_value.source.describe(ram, c.key_value.cbp);
            let bytes_value = if four { l * h / 2 } else { l * h };
            let pixels = (a != 0 && bytes_value != 0 && u32_(ram, PACKET_PALETTES) != 0).then(|| ram.get(a..a + bytes_value)).flatten();
            let Some(pixels) = pixels else {
                c.size_value = (0, 0);
                c.fingerprint = 0;
                return None;
            };
            let colors = if c.key_value.source == Source::SphereGrid {
                let p = crate::sphere_grid_2d::image_oef(ram, c.key_value.cbp).map_or(0, |i| i.palette);
                ffx_assets::texture::palette_from_bytes(ram.get(p..p + 1024).unwrap_or(&[]), true)
            } else { palette(ram, c.key_value.cbp, c.key_value.csa, if four { 16 } else { 256 }) };
            let blend_value = |h: u64, v: u64| (h ^ v).wrapping_mul(0x100_0000_01b3);
            let e = colors.iter().fold(0xcbf2_9ce4_8422_2325, |h, c| blend_value(h, u32::from_le_bytes(*c) as u64));
            let e = (0..pixels.len() / 4).step_by(8).fold(blend_value(e, a as u64), |h, i| blend_value(h, u32_(pixels, 4 * i) as u64));
            let lettered = match c.key_value.source {
                Source::FontValue(_) => crate::sharp_font::subtitles() || crate::sharp_font::menus(),
                _ => crate::sharp_font::menus(),
            };
            let sharp = lettered && crate::sharp_font::known_value(c.key_value.source, l, h);
            // Sheets that carry words (see `crisp_words`).
            let words = crate::sharp_font::icons() && matches!(c.key_value.source, Source::Menus | Source::Battle | Source::Icons | Source::Chains);
            let e = if sharp || words { blend_value(e, crate::sharp_font::choice() as u64) } else { e };
            // The icon sheet also holds the controller buttons.
            let style = crate::button_style::style();
            let pad = style != crate::button_style::Style::PlayStation && matches!(c.key_value.source, Source::Menus | Source::Battle | Source::Icons | Source::Chains);
            let e = if pad { blend_value(e, 0x100 + style as u64) } else { e };
            // Turning a texture pack on or off rebuilds the sheet, with or without its pack name.
            let pack = ffx_packs::active_value();
            let e = pack.as_ref().map_or(e, |p| blend_value(e, std::sync::Arc::as_ptr(p) as usize as u64));
            if e != c.fingerprint || c.size_value != (l, h) {
                c.fingerprint = e;
                c.size_value = (l, h);
                if sharp {
                    let p = (0..pixels.len() / 4).step_by(8).fold(a as u64, |h, i| blend_value(h, u32_(pixels, 4 * i) as u64));
                    c.wait_value = Some(crate::sharp_font::image(c.key_value.source, pixels, p, l, h, &colors, c.key_value.csa));
                    return Some((n_case + 1, [l as f32, h as f32]));
                }
                if let Some(sheet) = if words { crate::crisp_words::find(pixels).filter(|s| s.size == [l, h]) } else { None } {
                    let mut image = crate::crisp_words::image(sheet, pixels, &colors);
                    c.prompts = pad && prompt_sheet(pixels, [l, h]);
                    if c.prompts { crate::crisp_words::prompts(&mut image, pixels, &colors, [l, h]); }
                    c.wait_value = Some(image);
                    return Some((n_case + 1, [l as f32, h as f32]));
                }
                if pad && crate::crisp_words::find(pixels).is_some_and(|s| s.file == 420 && s.size == [l, h]) {
                    c.wait_value = Some(crate::crisp_words::image_buttons(pixels, &colors, [l, h]));
                    return Some((n_case + 1, [l as f32, h as f32]));
                }
                let mut rgba = Vec::with_capacity(l * h * 4);
                if four {
                    for n in 0..l * h {
                        rgba.extend_from_slice(&colors[(pixels[n / 2] >> (4 * (n & 1)) & 15) as usize]);
                    }
                } else {
                    for &i in pixels {
                        rgba.extend_from_slice(&colors[i as usize]);
                    }
                }
                let name_value = pack.as_ref().and_then(|p| sheet_name(p, pixels, [l, h], four, &colors));
                let mut image = Image { width_value: l as u32, height_value: h as u32, rgba, key_value: Default::default(), name_value };
                c.prompts = pad && prompt_sheet(pixels, [l, h]);
                if c.prompts { crate::crisp_words::prompts(&mut image, pixels, &colors, [l, h]); }
                c.wait_value = Some(image);
            }
        }
        (c.size_value.0 != 0).then(|| (n_case + 1, [c.size_value.0 as f32, c.size_value.1 as f32]))
    }

    /// Sends the new or changed images to the GPU and replaces the provisional indices of the `elements`.
    pub fn send_value(&mut self, m: &Engine, interface: &mut Interface, elements: &mut [ElementInterface]) {
        self.resolve(elements, |place, image| match place {
            Some(a) => { interface.replace_atlas(m, a, &image); a }
            None => interface.add_atlas(m, &image),
        });
    }

    /// Like `send_value`, when the GPU is on another thread: `place(old slot, image)` returns the slot.
    pub fn resolve(&mut self, elements: &mut [ElementInterface], mut place: impl FnMut(Option<usize>, Image) -> usize) {
        for c in &mut self.cases {
            if let Some(image) = c.wait_value.take() { c.atlas = Some(place(c.atlas, image)); }
        }
        join_prompts(elements, |atlas| atlas > 0 && self.cases[atlas - 1].prompts);
        for e in elements {
            if e.atlas > 0 { e.atlas = self.cases[e.atlas - 1].atlas.unwrap_or(0); }
        }
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn letter_and_digit_become_one_piece() {
        let piece = |x: f32, u: f32, v: f32| {
            let mut e = ElementInterface::flat_area([x, 220.0, x + 8.0, 236.0], [[128; 4]; 4]);
            (e.atlas, e.uv) = (1, [u / 256.0, v / 256.0, (u + 8.0) / 256.0, (v + 16.0) / 256.0]);
            e
        };
        // "R" then "2".
        let mut f = [piece(469.0, 184.0, 240.0), piece(481.0, 176.0, 224.0)];
        join_prompts(&mut f, |_| true);
        assert_eq!(f[0].corners, [[469.0, 220.0]; 4]);
        assert_eq!([f[1].corners[0][0], f[1].corners[1][0], f[1].corners[2][0]], [469.0, 489.0, 469.0]);
        assert_eq!(f[1].uv[0], 176.0 / 256.0);
    }
}
