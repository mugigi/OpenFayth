//! Pages of the main menu's Help. The game does not draw them like its other menus: it sends their images straight to the
//! graphics chip, uses the memory again, and then sends one packet per picture, shape and frame.
//! So the images are copied here when the game sends them, and the drawings are noted like those of the other menus.
//! Origin: ref/ffxdecomp/src/game/menu/to/to_1691C8.c.
use crate::interface::{u16_, u32_};
use crate::map::Image;
use crate::menus::{CallMenu, Drawing, Key, Source};
use ffx_assets::texture::{decode_rgba, palette_from_bytes};
use std::sync::Mutex;

/// SaMenu_loadSbinTextures(file): the images of the shapes.
pub const LOAD_SHAPES: u32 = 0x16b5b0;
/// HddKabe_LoadImage(picture, &width, &height).
pub const LOAD_PICTURE: u32 = 0x16aa88;
/// menu_list_drawShape(packet, record, x, y).
pub const SHAPE: u32 = 0x16c328;
/// GsPkt_TexturedSprite(packet, tbp, cbp, x, y, w, h): the picture, whole.
pub const PICTURE: u32 = 0x16c688;
/// HddKabe_FramePacket(packet, x, y, w, h): dark plate under a text.
pub const FRAME: u32 = 0x16c920;

/// `g_SaMenuShapeRects`: {u0, u1, v0, v1, image, -} as s16.
const RECTANGLES: usize = 0x30e0ac;
/// `g_SaMenuValueSlots`.
const VALUES: usize = 0x597e30;

/// Number of the picture among the images; the shapes use those before it.
const N_PICTURE: u8 = 255;
/// No image of these pages is larger than the video memory's widest picture.
const LARGEST: usize = 1024;

struct Sent { number: u8, version: u64, size: [usize; 2], rgba: Vec<u8> }
/// Images sent, and how many were sent since the start.
static SENT: Mutex<(Vec<Sent>, u64)> = Mutex::new((Vec::new(), 0));

fn keep(number: u8, size: [usize; 2], rgba: Vec<u8>) {
    let mut s = SENT.lock().unwrap();
    s.1 += 1;
    let version = s.1;
    s.0.retain(|i| i.number != number);
    s.0.push(Sent { number, version, size, rgba });
}

fn decode(ram: &[u8], palette: usize, pixels: usize, bits: usize, [w, h]: [usize; 2]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > LARGEST || h > LARGEST { return None; }
    // Numbers of the graphics chip's formats.
    let psm = match bits { 4 => ffx_packs::PSM_T4, 8 => ffx_packs::PSM_T8, 16 => 2, 24 => 1, _ => 0 };
    let colors = (bits <= 8).then(|| ram.get(palette..palette + 1024)).flatten().map(|p| palette_from_bytes(p, true));
    if bits <= 8 && colors.is_none() { return None; }
    decode_rgba(ram.get(pixels..pixels + w * h * bits / 8)?, psm as u8, w, h, colors.as_deref())
}

/// The game is about to send the images of the shapes: file {-, count, -, -, then {w, h, bits, palette, pixels}}.
pub fn note_shapes(ram: &[u8], file: u32) {
    let file = crate::place(file);
    if file + 16 > ram.len() { return; }
    for i in 0..(u32_(ram, file + 4) as usize).min(64) {
        let e = file + 16 + 16 * i;
        if e + 16 > ram.len() { return; }
        let size = [u16_(ram, e) as usize, u16_(ram, e + 2) as usize];
        let bits = match ram[e + 4] { b @ (4 | 8 | 16 | 24) => b as usize, _ => 32 };
        if let Some(rgba) = decode(ram, file + u32_(ram, e + 8) as usize, file + u32_(ram, e + 12) as usize, bits, size) { keep(i as u8, size, rgba); }
    }
}

/// The game is about to send the picture of a page: {w, h, -, -, 256 colours, pixels}.
pub fn note_picture(ram: &[u8], picture: u32) {
    let p = crate::place(picture);
    if p + 16 > ram.len() { return; }
    let size = [u32_(ram, p) as usize, u32_(ram, p + 4) as usize];
    if let Some(rgba) = decode(ram, p + 16, p + 16 + 1024, 8, size) { keep(N_PICTURE, size, rgba); }
}

/// Version and size of an image.
pub(crate) fn version(number: u8) -> Option<(u64, [usize; 2])> {
    SENT.lock().unwrap().0.iter().find(|i| i.number == number).map(|i| (i.version, i.size))
}
pub(crate) fn image(number: u8) -> Option<Image> {
    SENT.lock().unwrap().0.iter().find(|i| i.number == number)
        .map(|i| Image { width_value: i.size[0] as u32, height_value: i.size[1] as u32, rgba: i.rgba.clone(), key_value: Default::default(), name_value: None })
}

impl Drawing<'_> {
    /// False if the function is not one of the Help pages.
    pub(crate) fn help_page(&mut self, a: &CallMenu) -> bool {
        let i = a.a.map(|v| v as i32);
        let key = |n: u8| Key { source: Source::Help(n), cbp: 0, csa: 0 };
        match a.function {
            SHAPE => self.help_shape(a),
            PICTURE => {
                let [x, y, w, h] = [i[3], i[4], i[5], i[6]].map(|v| v as f32);
                self.image(key(N_PICTURE), [x, y, x + w, y + h], [0.0, 0.0, w, h], [[128; 4]; 4]);
            }
            FRAME => self.box_value([i[1] - 4, i[2] - 4, i[1] + i[3] + 4, i[2] + i[4] + 6], [[0x20, 0x20, 0x20, 0x40]; 4]),
            _ => return false,
        }
        true
    }

    fn help_shape(&mut self, a: &CallMenu) {
        let r = &a.data_value;
        if r.len() < 48 { return; }
        let s16 = |d: usize| u16_(r, d) as i16 as i32;
        let slot = s16(0x18);
        let shift = if slot < 0 { 0 } else { u32_(self.ram, crate::place(u32_(self.ram, VALUES)) + 4 * slot as usize) as i32 };
        let rectangle = crate::place(u32_(self.ram, RECTANGLES)) as i64 + 12 * (s16(0x16) as i64 + shift as i64);
        if rectangle < 0 || rectangle as usize + 12 > self.ram.len() { return; }
        let [u0, u1, v0, v1, n] = std::array::from_fn(|k| u16_(self.ram, rectangle as usize + 2 * k) as i16);
        let (x, y) = (a.a[2] as i32, a.a[3] as i32);
        let color = [r[44], r[45], r[46], r[47]];
        self.image(Key { source: Source::Help(n as u8), cbp: 0, csa: 0 }, [x, y, x + s16(8), y + s16(10)].map(|v| v as f32), [u0, v0, u1, v1].map(|v| v as f32), [color; 4]);
    }
}
