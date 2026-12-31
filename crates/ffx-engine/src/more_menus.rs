//! Menus: portraits, images, bars, main menu sprites and untextured primitives.
//! Origin: ref/ffxdecomp/src/game/menu/tk/tk_2454C0.c (MenuDraw_Sp3*), to/to_1FA0E8.c (faces, sequences),
//! to/to_1F8418.c (bars, cursor), menu_201760.c (name cells), to/to_1F1EB8.c (polygons).
use crate::interface::{u16_, u32_, u8_, ElementInterface};
use crate::menus::{left_right, rgba, CallMenu, Key, Color, Drawing, Source, LEAF_BATTLE, LEAF_MENUS};

/// MenuDraw_Sp3Body, Sp3RBody (mirror in x), Sp3UBody (mirror in y): (q, -, x, y, number, dx/16, dy/16, alpha).
pub const SPRITE3: u32 = 0x247f70;
pub const SPRITE3_R: u32 = 0x248168;
pub const SPRITE3_U: u32 = 0x248350;
/// TOAdpFaceSprite(list, number, x, y, r, v, b, a).
pub const SMALL_FACE: u32 = 0x1ffe50;
/// TOAdpFacePlySmnSprite(list, number, x, y, r, v, b, a).
pub const PORTRAIT: u32 = 0x200040;
/// TODrawUIPicture(list, x, y, left colour, right colour).
pub const ILLUSTRATION: u32 = 0x200318;
/// TOAdpMenuSheetCell(list, number, x, y, colour).
pub const CASE_NAME: u32 = 0x201760;
/// TOAdpThreePartBarH14(list, x, y, l) and H18RGBA(list, x, y, l, r, g, b, a).
pub const BAR_H14: u32 = 0x1f8bd8;
pub const BAR_H18: u32 = 0x1f9378;
/// TOAdpCursorFlipRGBA(list, x, y, direction, r, v, b, a).
pub const RETURN_IT_CURSOR: u32 = 0x1f8418;
/// TOAdpBoxXY2RGBA(list, x0, y0, x1, y1, r, g, b, a on the stack).
pub const BOX_LIST: u32 = 0x1efce0;
/// TOMkpUiPrimLine, TOSeqDrawRect, TOMakePktSeqPrimLayout (a0 = `UiPrim`).
pub const TRAIT: u32 = 0x1fcf88;
pub const RECTANGLE_SEQUENCE: u32 = 0x1fd0a0;
pub const SHAPE_SEQUENCE: u32 = 0x1fd260;
/// TODrawPolyG4A (a0 = `R4Quad`).
pub const QUAD: u32 = 0x1f26b0;
/// TOMkpActiveChrCursor(x0, y0, x1, y1, x2, y2, c1, c0).
pub const ACTOR_CURSOR: u32 = 0x1fac60;

/// TkMenuDrawEndCapBarR and L(q, x, y, id, l, flag): end `id`, stretched middle, end `id + 1`.
pub const TIPS_R: u32 = 0x248910;
pub const TIPS_L: u32 = 0x248b30;
/// MenuDraw_BarV(q, n, sprite, x, y), MenuDraw_Bar(idem), MenuDraw_Bar2(q, l, n, sprite, x, y).
pub const STRETCH_V: u32 = 0x248d50;
pub const STRETCH: u32 = 0x248e18;
pub const STRETCH_2: u32 = 0x248ed8;
/// TkMenuDrawThreeSegmentBar(q, x, y, l1, l2).
pub const THREE_SEGMENTS: u32 = 0x248f98;

/// `g_TkMenuSpriteTable`: count then offsets; a sprite = number of pieces then pieces of 12 bytes.
const TABLE_SPRITES3: usize = 0x3264a0;
/// `g_TOShapeBank0` and `1` (sequence planes).
const PLANS: [usize; 2] = [0x321328, 0x322190];

impl Drawing<'_> {
    /// Rectangle x, y, l, h, texels u0, v0, u1, v1, plain colour.
    fn sprite(&mut self, key_value: Key, [x, y, l, h]: [i32; 4], uv: [i32; 4], c: Color) {
        self.image(key_value, [x, y, x + l, y + h].map(|v| v as f32), uv.map(|v| v as f32), [c; 4]);
    }

    /// Pieces of a main menu sprite; `mirror`: 0 none, 1 in x, 2 in y.
    fn sprite3(&mut self, a: &CallMenu, mirror: u8) {
        let i = a.a.map(|v| v as i32);
        let (x, y, n, dx, dy) = (i[2] as f32, i[3] as f32, a.a[4], i[5] as f32 / 16.0, i[6] as f32 / 16.0);
        if n >= u32_(self.ram, TABLE_SPRITES3) {
            return;
        }
        let sprite = TABLE_SPRITES3 + u32_(self.ram, TABLE_SPRITES3 + 4 + 4 * n as usize) as usize;
        let c: Color = [128, 128, 128, a.a[7] as u8];
        for k in 0..u32_(self.ram, sprite).min(64) as usize {
            let p = sprite + 4 + 12 * k;
            let (u, v) = (u8_(self.ram, p) as f32, u8_(self.ram, p + 1) as f32);
            let (px, py) = (u8_(self.ram, p + 2) as i8 as f32, u8_(self.ram, p + 3) as i8 as f32);
            let [tl, th, mut l, h]: [f32; 4] = std::array::from_fn(|j| u16_(self.ram, p + 4 + 2 * j) as f32);
            let y0 = y + py + dy;
            // Game UVs minus half a texel (GS pixels centred on integers).
            let (mut x0, mut uv) = (x + px + dx, [u, v, u + tl, v + th]);
            match mirror {
                1 => {
                    x0 = x - px + dx - l;
                    uv = [u + tl, v, u, v + th];
                }
                2 => {
                    uv = [u, v + th, u + tl, v];
                }
                _ => {}
            }
            // The game does not read beyond texel 255.
            const LAST: f32 = 254.5;
            if mirror != 1 && uv[2] > LAST {
                l -= uv[2] - LAST;
                uv[2] = LAST;
            }
            self.image(LEAF_MENUS, [x0, y0, x0 + l, y0 + h], uv, [c; 4]);
        }
    }

    /// Address of sprite `n` of the main menu table (`TkMenuGetTableEntry`).
    fn sprite3_address(&self, n: u32) -> Option<usize> {
        (n < u32_(self.ram, TABLE_SPRITES3)).then(|| TABLE_SPRITES3 + u32_(self.ram, TABLE_SPRITES3 + 4 + 4 * n as usize) as usize)
    }

    /// First piece of a sprite: u, v, width and height in texels, then on the screen.
    fn piece3(&self, sprite: usize) -> [i32; 6] {
        let p = sprite + 4;
        let word_value = |d: usize| u16_(self.ram, p + d) as i32;
        [u8_(self.ram, p) as i32, u8_(self.ram, p + 1) as i32, word_value(4), word_value(6), word_value(8), word_value(10)]
    }

    /// Whole bar end, like `MenuDraw_SpriteP` (mirror 0) and `MenuDraw_Sprite` (mirror 1).
    fn tip(&mut self, x: i32, y: i32, id: u32, mirror: u8) {
        self.sprite3(&CallMenu { function: SPRITE3, a: [0, 0, x as u32, y as u32, id, 0, 0, 0x80], ..Default::default() }, mirror);
    }

    /// Band of the menu sheet. A texel axis only one texel wide is constant (the game stretches a
    /// column or a row): `sharp_edges` limits the filtering to its centre.
    fn strip_value(&mut self, r: [i32; 4], uv: [i32; 4]) {
        self.sprite(LEAF_MENUS, r, uv, [128; 4]);
    }

    fn bar_tips(&mut self, a: &CallMenu, left_value: bool) {
        let i = a.a.map(|v| v as i32);
        let (x, y, id, flag) = (i[1], i[2], a.a[3], i[5]);
        let l = (if flag == 0 || flag == 1 { i[4] - 0x24 } else { i[4] }).max(0);
        let Some(sprite) = self.sprite3_address(id) else { return };
        let [u, v, _, th, w, h] = self.piece3(sprite);
        let column = u + w - 1;
        let shift_value = if flag != 0 { 6 } else { 0 };
        if l > 0 {
            if left_value {
                self.strip_value([x - w - shift_value - l, y, l, h], [column - 1, v, column, v + th]);
            } else {
                self.strip_value([x + w + shift_value, y, l, h], [column, v, column + 1, v + th]);
            }
        }
        let (direction_value, mirror) = if left_value { (-1, 1) } else { (1, 0) };
        self.tip(x, y, id, mirror);
        let gap = if flag != 0 { 8 } else { 0 };
        self.tip(x + direction_value * (w + l + gap), y, id + 1, mirror);
    }

    /// `MenuDraw_BarV`: the last column of the sprite stretched over n pixels.
    fn stretch_v(&mut self, sprite: usize, n: i32, x: i32, y: i32) {
        let [u, v, _, th, w, h] = self.piece3(sprite);
        if n > 0 { self.strip_value([x, y, n, h], [u + w - 1, v, u + w, v + th]); }
    }

    /// `MenuDraw_Bar` and `Bar2`: the last row of the sprite stretched over n pixels, width l.
    fn stretch(&mut self, sprite: usize, l: Option<i32>, n: i32, x: i32, y: i32) {
        let [u, v, tl, th, w, _] = self.piece3(sprite);
        if n > 0 { self.strip_value([x, y, l.unwrap_or(w), n], [u, v + th - 1, u + tl, v + th]); }
    }

    fn three_segments(&mut self, x: i32, y: i32, l1: i32, l2: i32) {
        let (Some(s1), Some(s2)) = (self.sprite3_address(0x29), self.sprite3_address(0x2a)) else { return };
        let (l1, l2) = (l1 - 0x10, l2 - 0x10);
        self.tip(x, y, 0x29, 0);
        self.stretch_v(s1, l1, x + self.piece3(s1)[4], y);
        let x = x + 0x10 + l1;
        self.tip(x, y, 0x2a, 0);
        self.stretch_v(s2, l2, x + self.piece3(s2)[4], y);
        self.tip(x + 0x10 + l2, y, 0x2b, 0);
    }

    /// 512x416 image: a gradient from the left colour to the right colour, the module.
    fn illustration(&mut self, a: &CallMenu) {
        let (x, y) = (a.a[1] as i32 as f32, a.a[2] as i32 as f32);
        let key_value = Key { source: Source::Illustration, cbp: 0x2eac, csa: 0 };
        self.image(key_value, [x, y, x + 512.0, y + 416.0], [0.0, 0.0, 512.0, 416.0], left_right(a.a[3], a.a[4]));
    }

    /// One-pixel line between two points, gradient from one end to the other.
    pub(crate) fn trait_end(&mut self, [x0, y0, x1, y1]: [f32; 4], c0: Color, c1: Color) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        // One-pixel thickness, below or to the right of the line.
        let (ex, ey) = if dx.abs() >= dy.abs() { (0.0, 1.0) } else { (1.0, 0.0) };
        self.push_value(ElementInterface::shape([[x0, y0], [x1, y1], [x0 + ex, y0 + ey], [x1 + ex, y1 + ey]], [c0, c1, c0, c1]));
    }

    fn primitive(&mut self, a: &CallMenu) {
        let d = &a.data_value;
        if d.len() < 32 {
            return;
        }
        let s16 = |o: usize| u16_(d, o) as i16 as f32;
        let (c0, c1) = (rgba(u32_(d, 4)), rgba(u32_(d, 8)));
        let (x, y, x2, y2) = (s16(0x0c), s16(0x0e), s16(0x10), s16(0x12));
        match a.function {
            TRAIT => self.trait_end([x, y, x2, y2], c0, c1),
            RECTANGLE_SEQUENCE => self.push_value(ElementInterface::flat_area([x, y, x + x2, y + y2], [c0, c1, c0, c1])),
            _ => {
                // Window plane at the scale (x2, y2) in percent.
                let (bank, n, key_value) = match u16_(d, 0x14) as u32 {
                    n @ 0..=199 => (0, n, LEAF_MENUS),
                    n @ 200..=399 => (0, n - 200, LEAF_MENUS),
                    n @ 400..=599 => (1, n - 400, LEAF_BATTLE),
                    _ => return,
                };
                let base = PLANS[bank];
                if n >= u32_(self.ram, base) {
                    return;
                }
                let shape = base + u32_(self.ram, base + 4 + 4 * n as usize) as usize;
                for k in 0..u32_(self.ram, shape).min(64) as usize {
                    let p = shape + 4 + 12 * k;
                    let (u, v) = (u8_(self.ram, p) as f32, u8_(self.ram, p + 1) as f32);
                    let (px, py) = (u8_(self.ram, p + 2) as i8 as f32, u8_(self.ram, p + 3) as i8 as f32);
                    let [l, h, mx, my]: [u16; 4] = std::array::from_fn(|j| u16_(self.ram, p + 4 + 2 * j));
                    let (l, h) = (l as f32, h as f32);
                    let edge = |b: f32, scale_value: f32, origin: f32| (b * scale_value / 100.0).trunc() + origin;
                    let (mut xa, mut xb) = (edge(px, x2, x), edge(px + l, x2, x));
                    let (mut ya, mut yb) = (edge(py, y2, y), edge(py + h, y2, y));
                    if mx == 1 { std::mem::swap(&mut xa, &mut xb) }
                    if my == 1 { std::mem::swap(&mut ya, &mut yb) }
                    self.image(key_value, [xa, ya, xb, yb], [u, v, u + l - 1.0, v + h - 1.0], [c0; 4]);
                }
            }
        }
    }

    /// False if the function is not handled.
    pub(crate) fn next_call(&mut self, a: &CallMenu) -> bool {
        let i = a.a.map(|v| v as i32);
        let rgba_t = [a.a[4] as u8, a.a[5] as u8, a.a[6] as u8, a.a[7] as u8];
        match a.function {
            SPRITE3 => self.sprite3(a, 0),
            SPRITE3_R => self.sprite3(a, 1),
            SPRITE3_U => self.sprite3(a, 2),
            SMALL_FACE => {
                if a.a[1] < 8 {
                    let (u, v) = (i[1] % 4 * 64, i[1] / 4 * 64);
                    self.sprite(Key { source: Source::SmallFaces, cbp: 0x2ed8, csa: 0 }, [i[2], i[3], 64, 64], [u, v, u + 64, v + 64], rgba_t);
                }
            }
            PORTRAIT => {
                if a.a[1] < 0x12 {
                    // Numbers 0 to 6: heroes (four per row); 8 and up: chimeras (five per row).
                    let (source, cbp, n, per_row) = if i[1] < 7 { (Source::Hero, 0x2ed0, i[1], 4) } else { (Source::Aeons, 0x2ed4, i[1] - 8, 5) };
                    let (u, v) = (n % per_row * 0x5b, n / per_row * 0x62);
                    self.sprite(Key { source, cbp, csa: 0 }, [i[2], i[3], 0x5b, 0x62], [u, v, u + 0x5b, v + 0x62], rgba_t);
                }
            }
            TIPS_R => self.bar_tips(a, false),
            TIPS_L => self.bar_tips(a, true),
            STRETCH_V => self.stretch_v(a.a[2] as usize & 0x1ff_ffff, i[1], i[3], i[4]),
            STRETCH => self.stretch(a.a[2] as usize & 0x1ff_ffff, None, i[1], i[3], i[4]),
            STRETCH_2 => self.stretch(a.a[3] as usize & 0x1ff_ffff, Some(i[1]), i[2], i[4], i[5]),
            THREE_SEGMENTS => self.three_segments(i[1], i[2], i[3], i[4]),
            ILLUSTRATION => self.illustration(a),
            CASE_NAME => {
                let (u, v) = (i[1] / 9 * 0xaa, i[1] % 9 * 0xe);
                self.sprite(Key { source: Source::Chains, cbp: 0x2ecc, csa: 7 }, [i[2], i[3], 0xaa, 0xe], [u, v, u + 0xaa, v + 0xe], [128, 128, 128, (a.a[4] >> 24) as u8]);
            }
            BAR_H14 => {
                let (x, y, ww) = (i[1], i[2], (i[3] - 10).max(0));
                for (x0, x1, u0, u1) in [(x, x + 7, 0x90, 0x97), (x + 5, x + 7 + ww, 0x97, 0xc9), (x + 5 + ww, x + 14 + ww, 0xca, 0xd1)] {
                    self.sprite(LEAF_MENUS, [x0, y, x1 - x0, 14], [u0, 0x28, u1, 0x36], [128; 4]);
                }
            }
            BAR_H18 => {
                let (x, y, w) = (i[1], i[2], i[3] - 0x18);
                for (x0, l, u0, u1) in [(x, 12, 0x70, 0x7c), (x + 12, w, 0x7c, 0x7f), (x + 12 + w, 12, 0x80, 0x8c)] {
                    self.sprite(LEAF_MENUS, [x0, y, l, 18], [u0, 0x28, u1, 0x3a], rgba_t);
                }
            }
            RETURN_IT_CURSOR => match a.a[3] {
                0 => self.sprite(LEAF_MENUS, [i[1] - 0x24, i[2], 0x22, 0x12], [0x40, 0, 0x62, 0x12], rgba_t),
                1 => self.sprite(LEAF_MENUS, [i[1], i[2], 0x22, 0x12], [0x62, 0, 0x40, 0x12], rgba_t),
                _ => {}
            },
            BOX_LIST => self.box_value([i[1], i[2], i[3], i[4]], [[a.a[5] as u8, a.a[6] as u8, a.a[7] as u8, a.stack as u8]; 4]),
            TRAIT | RECTANGLE_SEQUENCE | SHAPE_SEQUENCE => self.primitive(a),
            QUAD => {
                let d = &a.data_value;
                if d.len() >= 32 {
                    let corners = std::array::from_fn(|k| [u16_(d, 2 * k) as i16 as f32, u16_(d, 8 + 2 * k) as i16 as f32]);
                    let colors = std::array::from_fn(|k| [u8_(d, 16 + k), u8_(d, 20 + k), u8_(d, 24 + k), u8_(d, 28 + k)]);
                    self.push_value(ElementInterface::shape(corners, colors));
                }
            }
            ACTOR_CURSOR => {
                let p = |k: usize| [i[2 * k] as f32, i[2 * k + 1] as f32];
                let (c1, c0) = (rgba(a.a[6]), rgba(a.a[7]));
                self.push_value(ElementInterface::shape([p(0), p(1), p(2), p(2)], [c0, c1, c1, c1]));
            }
            _ => return self.help_page(a),
        }
        true
    }
}
