//! Ambience of a map: RAM fog of the EE, animated objects and animated textures of the MAP1 scenery.
//!
//! Fog: the game stores colour and coefficients in `YiRenderWork` (EE base 0x597f00): `fogColor` at +0x68370,
//! `f10/fogNear/fogFar` at +0x68374.., coefficients at +0x68380 (slope = -255/(far-near, scaled), floor = 255-f10;
//! computed by `EffFogFromMap` 0x293e70, confirmed on camp/bridge/besaid: see the report).
//! File origin: chunk of type 4 (`YiFogChunk`) of section 1 of MAP1.
//!
//! Animated scenery: section 1 of MAP1 is a sequence of 0x40-byte chunks (loader `yiArc_readmem`): 0 = object
//! (`YiDObjChunk`), 1 = node (header + VIF packet of batches), 4 = fog, 5 = animations (`YiAnimInterpKey` of 0x80 B),
//! 6 = texture/palette swap group (`YiLoadSub6` + GS packet + CLUT), 8 = discrete keys (`YiAnimKey`).
//! The animated state seen by the drawing comes from RAM (`ent[]` at YiRenderWork+0x687c0, `grp[]` at +0xa010c,
//! mask `w67F24` at +0x67f24) or from the evaluation of the file's keys at a time t (`evalue`).
use crate::map::{palettes_block, palette_start, MapReady, Group, Blend, SecondVertex};
use crate::{Ambience, Engine, FORMAT, DEPTH};
use ffx_assets::texture::palette_from_bytes;
use ffx_scenery::map::{MODE_COLORS, MODE_SCROLLING, MODE_POSITIONS, MODE_REFLECTION, MODE_REFLECTION_POSITIONS, MODE_TEXCOORDS};
use std::collections::HashMap;

/// EE address of `g_YiRenderWork` (PAL decompilation, same addresses as our ELF).
pub const WORKS_ADDRESS: u32 = 0x0059_7f00;
/// Offset of `fogColor` in `YiRenderWork` (word 0x80RRGGBB, bytes R,G,B low).
const MIST_COLOR_OFFSET: u32 = 0x68370;
/// Offset of the fog coefficients [slope, floor, -near*scale, 0].
const MIST_COEFF_OFFSET: u32 = 0x68380;
/// Offset of the object visibility mask (`w67F24`, one bit per value of `h84`).
const OBJECTS_MASK_OFFSET: u32 = 0x67f24;
/// Number of objects in use (`w687B8`).
const OBJECTS_COUNT_OFFSET: u32 = 0x687b8;
/// Offset of the object array `ent[]` (step 0xC0, `YiDObj`).
const OBJECTS_OFFSET: u32 = 0x687c0;
/// Number of swap groups (`wA0108`) and offset of `grp[]` (step 0x820).
const GROUPS_COUNT_OFFSET: u32 = 0xa0108;
const GROUPS_OFFSET: u32 = 0xa010c;
/// Step of a `YiDObj` and of a `YiTexSwapGroup` in the game's RAM.
const OBJECT_STEP: u32 = 0xC0;
const GROUP_STEP: u32 = 0x820;
/// EE address of the camera (View x Projection) and of the map matrix (scale 10).
const CAMERA_ADDRESS: u32 = 0x0057_ea10;
const MAP_MATRIX_ADDRESS: u32 = 0x005f_fcb0;
/// Uniform scale of the map matrix (object units per vertex unit).
const MAP_SCALE: f32 = 10.0;
/// Logical screen of the game, as in `render-map_value`.
const SCREEN: [f32; 2] = [512.0, 416.0];

fn word_value(ram: &[u8], address_value: u32) -> u32 {
    let o = crate::place(address_value);
    ram.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn flt(ram: &[u8], address_value: u32) -> f32 {
    f32::from_bits(word_value(ram, address_value))
}
fn half_value(ram: &[u8], address_value: u32) -> u16 {
    ((word_value(ram, address_value & !3) >> ((address_value & 2) * 8)) & 0xffff) as u16
}
fn ram_matrix(ram: &[u8], address_value: u32) -> [[f32; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| flt(ram, address_value + 16 * i as u32 + 4 * j as u32)))
}
fn product(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut r = [[0f32; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j] + a[i][3] * b[3][j];
        }
    }
    r
}

/// Full ambience from the EE RAM of a snapshot: scenery matrix
/// (map x camera, row-vector convention), fog colour and coefficients
/// stored by the game in `YiRenderWork` (see the module header).
/// `mist` follows the convention of `Ambience`: slope and floor normalised by 255
/// (the VU1 factor is `clamp(w*slope+255, floor, 255)/255`).
pub fn from_ram(ram: &[u8]) -> Ambience {
    let base = WORKS_ADDRESS;
    let color_value = word_value(ram, base + MIST_COLOR_OFFSET);
    let coeff = |i: u32| flt(ram, base + MIST_COEFF_OFFSET + 4 * i);
    Ambience {
        matrix: product(&ram_matrix(ram, MAP_MATRIX_ADDRESS), &ram_matrix(ram, CAMERA_ADDRESS)),
        screen: SCREEN,
        reflection: reflection_ram(ram),
        // Scene tinted by the game (`w67F20` bit 2): the fog is tinted too (yiRender_setupparamGS).
        mist_color: std::array::from_fn(|i| {
            let (v, o) = ((color_value >> (8 * i) & 255) as f32, 4 * i as u32);
            let v = if word_value(ram, base + 0x67f20) & 4 != 0 { (v * flt(ram, base + 0x68230 + o) + flt(ram, base + 0x68240 + o)).clamp(0.0, 255.0) } else { v };
            v / 255.0
        }),
        mist: [coeff(0) / 255.0, coeff(1) / 255.0],
        tint: if word_value(ram, base + 0x67f20) & 4 == 0 { crate::WITHOUT_TINT } else {
            [std::array::from_fn(|i| flt(ram, base + 0x68230 + 4 * i as u32)), std::array::from_fn(|i| flt(ram, base + 0x68240 + 4 * i as u32) / 255.0)]
        },
    }
}

/// Camera rotation (`m67F90`), then the map reflection rotation (`m68090`): columns x and z, which place the normal
/// of a vertex on the reflection image.
fn reflection_ram(ram: &[u8]) -> [[f32; 4]; 2] {
    let m = product(&ram_matrix(ram, WORKS_ADDRESS + 0x67f90), &ram_matrix(ram, WORKS_ADDRESS + 0x68090));
    [0, 2].map(|c| [m[0][c], m[1][c], m[2][c], 0.0])
}

/// Game background colour (`yiGetBackColor`, 0x173520): `backColor[0]`, modulated when the game tints the scene.
pub fn background_from_ram(ram: &[u8]) -> [u8; 3] {
    let base = WORKS_ADDRESS;
    let c = word_value(ram, base + 0x683a8).to_le_bytes();
    let tint = word_value(ram, base + 0x67f20) & 5 == 5;
    std::array::from_fn(|i| {
        let o = 4 * i as u32;
        if tint { (c[i] as f32 * flt(ram, base + 0x68230 + o) + flt(ram, base + 0x68240 + o)).clamp(0.0, 255.0) as u8 } else { c[i] }
    })
}

/// The game applies the map matrix BEFORE the object's (yiRender_draw: m90 = m67DB0 then m10):
/// an object's translation is in enlarged units. The shader applies the object before the map, so we bring it back.
fn in_units_vertex(mut m: [f32; 16], scale_value: f32) -> [f32; 16] {
    let e = if scale_value > 0.0 { scale_value } else { MAP_SCALE };
    for v in &mut m[12..15] { *v /= e; }
    m
}

/// Animated state of an object: game matrix `m10` and uv scroll `f98`.
#[derive(Clone, Copy, Debug)]
pub struct ObjectState {
    pub matrix: [f32; 16],
    pub scrolling: [f32; 2],
}
impl Default for ObjectState {
    fn default() -> Self {
        Self { matrix: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0], scrolling: [0.0; 2] }
    }
}

/// Full animated state of a frame: per object, visibility mask and group frames.
#[derive(Clone, Debug)]
pub struct RenderingState {
    /// Bit 0 of `w67F20`: off, `yiRender_draw` draws no scenery (arrival of an enemy chimera in the sky).
    pub scenery_off: bool,
    /// g_SgMapAlphaFast: the second pass of the scenery also precedes the characters.
    pub alpha_before: bool,
    /// `w67F24` mask: the object is visible if its `h84` bit is 1.
    pub mask_value: u32,
    pub objects: Vec<ObjectState>,
    /// Visibility bit of each object (`h84` from the file or from the RAM).
    pub h84: Vec<u16>,
    /// Current frame of each swap group (index in `grp[]`).
    pub frames: Vec<u32>,
}
impl RenderingState {
    /// Visible according to the game's mask (default 0xFFFFFFF7: bit 3 cut outside combat).
    pub fn visible(&self, object: u16) -> bool {
        let bit = self.h84.get(object as usize).copied().unwrap_or(0);
        if bit == OBJECT_OFF { return false; }
        (self.mask_value >> (bit & 31)) & 1 == 1
    }
}

/// Value of `h84` of a background object when the game switches off all backgrounds (bit 4 of `w67F20`).
const OBJECT_OFF: u16 = u16::MAX;

/// Offset of a background object (`h82` = 1), in object units: the game draws it with another camera than the rest,
/// with the same orientation (yiRender_draw). Without the flag it stays at the origin (`m67FD0`): the sky follows the player.
fn background_setback(ram: &[u8], flags_value: u16) -> [f32; 3] {
    let view_value = ram_matrix(ram, WORKS_ADDRESS + 0x67f90);
    let camera = match flags_value {
        d if d & 0x40 != 0 => ram_matrix(ram, WORKS_ADDRESS + 0x68010)[3],
        d if d & 0x80 != 0 => view_value[3],
        _ => [0.0; 4],
    };
    std::array::from_fn(|i| {
        let norm: f32 = (0..3).map(|j| view_value[i][j] * view_value[i][j]).sum();
        if norm > 0.0 { (0..3).map(|j| (camera[j] - view_value[3][j]) * view_value[i][j]).sum::<f32>() / norm } else { 0.0 }
    })
}

/// g_SgMapAlphaFast (Sg_SetMapAlphaFast): chosen by the script of each place.
const ALPHA_BEFORE: usize = 0x0058_082e;

/// Animated state read from the RAM of a snapshot (`ent[]`, `grp[]`, mask), consistent
/// with the game image at the same instant. `chunks` provides `h84` if the RAM is short.
pub fn state_from_ram(ram: &[u8], chunks: &ChunksMap) -> RenderingState {
    let base = WORKS_ADDRESS;
    let count_value = word_value(ram, base + OBJECTS_COUNT_OFFSET) as usize;
    let mut objects = Vec::with_capacity(count_value.min(1024));
    let mut h84 = Vec::with_capacity(count_value.min(1024));
    for i in 0..count_value.min(1024) {
        let e = base + OBJECTS_OFFSET + i as u32 * OBJECT_STEP;
        let mut matrix: [f32; 16] = std::array::from_fn(|j| flt(ram, e + 0x10 + 4 * j as u32));
        let background = half_value(ram, e + 0x82) == 1;
        if background {
            for (m, d) in matrix[12..15].iter_mut().zip(background_setback(ram, half_value(ram, e + 0x80))) { *m += d; }
        }
        objects.push(ObjectState {
            matrix: in_units_vertex(matrix, flt(ram, MAP_MATRIX_ADDRESS)),
            scrolling: [flt(ram, e + 0x98), flt(ram, e + 0x9c)],
        });
        h84.push(if background && word_value(ram, base + 0x67f20) & 0x10 == 0 { OBJECT_OFF } else { half_value(ram, e + 0x84) });
    }
    if h84.is_empty() {
        h84 = chunks.objects.iter().map(|o| o.h84).collect();
    }
    let ngrp = word_value(ram, base + GROUPS_COUNT_OFFSET) as usize;
    let frames = (0..ngrp.min(64)).map(|i| word_value(ram, base + GROUPS_OFFSET + i as u32 * GROUP_STEP + 4)).collect();
    RenderingState { scenery_off: word_value(ram, base + 0x67f20) & 1 == 0, alpha_before: ram.get(ALPHA_BEFORE).is_some_and(|v| *v != 0), mask_value: word_value(ram, base + OBJECTS_MASK_OFFSET), objects, h84, frames }
}

// ---------- Chunks of the MAP1 file (section 1) ----------

/// Interpolation key of an animation of type 5 (`YiAnimInterpKey`, 0x80 bytes).
#[derive(Clone, Copy, Debug)]
pub struct InterpKey {
    pub flags_value: u16,
    pub mode: u16,
    pub duration: u32,
    pub kind_value: u32,
    pub tangent0: [f32; 4],
    pub tangent1: [f32; 4],
    pub start_data: [f32; 4],
    pub end_value: [f32; 4],
}
/// Discrete key of an animation of type 8 (`YiAnimKey`, 0x20 bytes).
#[derive(Clone, Copy, Debug)]
pub struct DiscreteKey {
    pub duration: u32,
    pub rot: [f32; 3],
    pub pos: [f32; 3],
}
/// File animation: kind = field `h8` of the header (0 position, 1 rotation,
/// 2 vec2/scroll, 3 group frame, 5 discrete keys).
#[derive(Clone, Debug)]
pub struct Animation {
    pub index_value: u32,
    pub kind_value: u32,
    pub keys_value: Vec<InterpKey>,
    pub keys_discrete: Vec<DiscreteKey>,
}
/// Object of the file (chunk type 0, `YiDObjChunk` of 0x40 bytes).
#[derive(Clone, Copy, Debug)]
pub struct ObjectFile {
    pub flags_value: u16,
    pub h82: u16,
    pub h84: u16,
    pub rot: [f32; 4],
    pub pos: [f32; 4],
    pub order: u16,
    pub animations: [u16; 4],
    pub anim_count: u32,
}
/// Node of the file (chunk type 1): the VIF packet `[start, end)` belongs to `object`.
#[derive(Clone, Copy, Debug)]
pub struct NodeFile {
    pub object: u16,
    /// Node flags (`h30`): bit 3 = faces clipped at the screen edge instead of being culled.
    pub flags_value: u16,
    /// Drawing pass of the game (`h36`): 0 before the characters, 1 after.
    pub pass: u32,
    /// Centre of the node, in the object's frame: it decides the drawing order.
    pub center: [f32; 3],
    pub start_data: usize,
    pub end_value: usize,
}
/// One frame of a swap group (chunk type 6): GS packet and decoded metadata.
#[derive(Clone, Copy, Debug)]
pub struct FrameExchange {
    pub packet_start: usize,
    pub qwc: usize,
    /// VRAM destination of the IMAGE transfer (BITBLTBUF), format and rectangle (TRXREG/TRXPOS).
    pub dbp: u32,
    pub tbw: u32,
    pub psm: u8,
    pub x: u32,
    pub y: u32,
    pub width_value: u32,
    pub height_value: u32,
    /// Size of the associated palette in colours (16 or 256), stored after the packet.
    pub colors: u32,
    pub csa: u16,
    pub clut_index: u16,
}
/// Texture swap group of the file (frames in file order).
#[derive(Clone, Debug)]
pub struct ExchangeGroup {
    pub id: u32,
    pub animations: [u32; 4],
    pub anim_count: u32,
    pub frames: Vec<FrameExchange>,
}
/// Full split of section 1 of a MAP1, plus the fog of the file (chunk type 4).
#[derive(Default, Clone, Debug)]
pub struct ChunksMap {
    pub objects: Vec<ObjectFile>,
    pub nodes: Vec<NodeFile>,
    pub animations: HashMap<u32, Animation>,
    pub groups: Vec<ExchangeGroup>,
    /// (colour 0x80RRGGBB, f10, near, far) of the type 4 chunk, values from the file.
    pub fog_file: Option<(u32, f32, f32, f32)>,
    /// Start of each object chunk, to attach a batch that is outside a node packet.
    bounds_objects: Vec<(usize, u16)>,
}

fn u32le(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn f32le(d: &[u8], o: usize) -> f32 {
    f32::from_bits(u32le(d, o))
}
fn vec4(d: &[u8], o: usize) -> [f32; 4] {
    std::array::from_fn(|i| f32le(d, o + 4 * i))
}

/// Word of the MAP1 header that gives the section of the scenery.
const SECTION_SCENERY: usize = 5;

/// Splits section 1 of a MAP1 file into chunks (header: magic 0x214365,
/// version 0x110, end, number of chunks; each chunk takes 0x40 + size, except
/// type 1 whose size is set by the qwc field of the node).
pub fn analyse_chunks(d: &[u8]) -> ChunksMap {
    let mut c = ChunksMap::default();
    // Word 5 of the header gives the position of the section: 0x80 most often, further if section 4 is present.
    let section = if d.len() >= 0xc0 && d.starts_with(b"MAP1") { u32le(d, 4 * SECTION_SCENERY) as usize } else { 0 };
    if section == 0 || section + 0x40 > d.len() || u32le(d, section) != 0x0021_4365 {
        return c;
    }
    let count_value = u32le(d, section + 12) as usize;
    let mut o = section + 0x40;
    let mut seq_anim = 0u32;
    for _ in 0..count_value {
        if o + 0x40 > d.len() {
            break;
        }
        let (kind_value, size_value) = (u32le(d, o), u32le(d, o + 4) as usize);
        let data_value = o + 0x40;
        match kind_value {
            0 => {
                let idx = c.objects.len() as u16;
                c.bounds_objects.push((o, idx));
                c.objects.push(ObjectFile {
                    flags_value: u32le(d, data_value) as u16,
                    h82: (u32le(d, data_value) >> 16) as u16,
                    h84: u32le(d, data_value + 4) as u16,
                    rot: vec4(d, data_value + 0x10),
                    pos: vec4(d, data_value + 0x20),
                    order: u32le(d, data_value + 0x30) as u16,
                    animations: std::array::from_fn(|i| u32le(d, data_value + 0x38 + 2 * i) as u16),
                    anim_count: u32le(d, data_value + 0x34),
                });
                o = data_value + size_value;
            }
            1 => {
                let qwc = u32le(d, data_value + 12) as usize;
                let start_data = data_value + 0x40;
                c.nodes.push(NodeFile { object: c.objects.len().saturating_sub(1) as u16, flags_value: u32le(d, data_value) as u16, pass: u32le(d, data_value + 4) & 0xffff, center: std::array::from_fn(|i| f32le(d, data_value + 0x10 + 4 * i)), start_data, end_value: start_data + qwc * 16 });
                o = start_data + qwc * 16;
            }
            4 => {
                let color_data = u32le(d, data_value + 12);
                c.fog_file = Some((color_data, f32le(d, data_value + 16), f32le(d, data_value + 20), f32le(d, data_value + 24)));
                o = data_value + size_value;
            }
            5 | 8 => {
                let (under0, under1, under2) = (u32le(d, o + 32), u32le(d, o + 36), u32le(d, o + 40));
                let (index_value, count_item) = if under0 != 0 { (under1, under2 as usize) } else { (seq_anim, if kind_value == 5 { size_value >> 7 } else { size_value >> 5 }) };
                seq_anim = seq_anim.max(index_value + 1);
                let mut a = Animation { index_value, kind_value: 0, keys_value: vec![], keys_discrete: vec![] };
                if kind_value == 5 {
                    for k in 0..count_item {
                        let b = data_value + k * 0x80;
                        if b + 0x80 > d.len() { break; }
                        let key_value = InterpKey {
                            flags_value: u32le(d, b) as u16,
                            mode: (u32le(d, b) >> 16) as u16,
                            duration: u32le(d, b + 4),
                            kind_value: u32le(d, b + 8),
                            tangent0: vec4(d, b + 0x10),
                            tangent1: vec4(d, b + 0x20),
                            start_data: vec4(d, b + 0x30),
                            end_value: vec4(d, b + 0x40),
                        };
                        if a.keys_value.is_empty() { a.kind_value = key_value.kind_value; }
                        a.keys_value.push(key_value);
                    }
                } else {
                    a.kind_value = 5;
                    for k in 0..count_item {
                        let b = data_value + k * 0x20;
                        if b + 0x20 > d.len() { break; }
                        a.keys_discrete.push(DiscreteKey {
                            duration: u32le(d, b + 4),
                            rot: std::array::from_fn(|i| f32le(d, b + 8 + 4 * i)),
                            pos: std::array::from_fn(|i| f32le(d, b + 20 + 4 * i)),
                        });
                    }
                }
                c.animations.insert(index_value, a);
                o = data_value + size_value;
            }
            6 => {
                // YiLoadSub6 header (0x40 B), then GS packet (qwc quadwords), then the CLUT.
                let (group, anim_count, qwc, csa, word_color, clut_index) = (
                    u32le(d, data_value), u32le(d, data_value + 4), u32le(d, data_value + 0x18) as usize,
                    u32le(d, data_value + 0x20) as u16, u32le(d, data_value + 0x24), u32le(d, data_value + 0x28) as u16,
                );
                let anims = std::array::from_fn(|i| u32le(d, data_value + 8 + 4 * i));
                let packet = data_value + 0x40;
                let (dbp, tbw, psm, x, y, width_value, height_value) = in_head_packet_image(d, packet);
                let frame = FrameExchange {
                    packet_start: packet, qwc, dbp, tbw, psm, x, y, width_value, height_value,
                    colors: word_color << 2, csa, clut_index,
                };
                match c.groups.iter_mut().find(|g| g.id == group) {
                    Some(g) => {
                        if anim_count > 0 { g.animations = anims; g.anim_count = anim_count; }
                        g.frames.push(frame);
                    }
                    None => c.groups.push(ExchangeGroup { id: group, animations: anims, anim_count, frames: vec![frame] }),
                }
                o = data_value + size_value;
            }
            _ => {
                if size_value == 0 { break; }
                o = data_value + size_value;
            }
        }
    }
    c
}

/// Header of a GS image-send packet (swap frame): BITBLTBUF registers (dbp/tbw/psm in the high word), TRXPOS and TRXREG,
/// in the pairs (data, register) that follow the GIF tag. The pixels start after the DMA IMAGE tag.
fn in_head_packet_image(d: &[u8], packet: usize) -> (u32, u32, u8, u32, u32, u32, u32) {
    let (mut dbp, mut tbw, mut psm, mut x, mut y, mut width_value, mut height_value) = (0u32, 0u32, 0u8, 0u32, 0u32, 0u32, 0u32);
    for k in 0..5 {
        // Register k: qword (low data, high data) then (register, 0).
        let base = packet + 8 * (2 + 2 * k);
        let (lo, hi, reg) = (u32le(d, base), u32le(d, base + 4), u32le(d, base + 8));
        match reg {
            0x50 => { dbp = hi & 0x3fff; tbw = (hi >> 16) & 0x3f; psm = (hi >> 24) as u8; }
            0x51 => { x = lo & 0xfff; y = hi & 0xfff; }
            0x52 => { width_value = lo & 0xfff; height_value = hi & 0xfff; }
            _ => {}
        }
    }
    (dbp, tbw, psm, x, y, width_value, height_value)
}

/// Owning object of each batch (by the offset of its UNPACK word in the file): the node whose packet contains the batch,
/// otherwise the last object seen before the batch.
pub fn object_per_batch(c: &ChunksMap, offsets: &[usize]) -> Vec<u16> {
    offsets.iter().map(|&off| {
        if let Some(n) = c.nodes.iter().find(|n| off >= n.start_data && off < n.end_value) {
            return n.object;
        }
        c.bounds_objects.iter().rev().find(|&&(b, _)| off >= b).map_or(u16::MAX, |&(_, i)| i)
    }).collect()
}

/// Node (rank in the file) and place in the drawing order of each batch. Without a known node: drawn first.
pub fn node_per_batch(c: &ChunksMap, offsets: &[usize]) -> Vec<(usize, crate::map::Rank)> {
    offsets.iter().map(|&off| match c.nodes.iter().position(|n| off >= n.start_data && off < n.end_value) {
        Some(i) => {
            let n = &c.nodes[i];
            (i, crate::map::Rank {
                after_characters: n.pass != 0, last_data: n.flags_value & 0x10 != 0,
                background: c.objects.get(n.object as usize).is_some_and(|o| o.h82 == 1), center: n.center,
            })
        }
        None => (usize::MAX, crate::map::Rank { background: true, ..Default::default() }),
    }).collect()
}

/// Batches for which the game clips the faces leaving its volume (yiRender_draw, word 5): always for a background
/// object (`h82` = 1), otherwise if the node asks for it. The faces of the other batches disappear whole.
pub fn slice_per_batch(c: &ChunksMap, offsets: &[usize]) -> Vec<bool> {
    offsets.iter().zip(object_per_batch(c, offsets)).map(|(&off, object)| {
        c.objects.get(object as usize).is_none_or(|o| o.h82 == 1)
            || c.nodes.iter().find(|n| off >= n.start_data && off < n.end_value).is_none_or(|n| n.flags_value & 8 != 0)
    }).collect()
}

// ---------- Evaluation of the file's animations at a time t ----------

fn multiply(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut r = [0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            r[i * 4 + j] = (0..4).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum();
        }
    }
    r
}
fn identity() -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}
fn rot_x(a: f32) -> [f32; 16] {
    let (c, s) = (a.cos(), a.sin());
    [1.0, 0.0, 0.0, 0.0, 0.0, c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0]
}
fn rot_y(a: f32) -> [f32; 16] {
    let (c, s) = (a.cos(), a.sin());
    [c, 0.0, -s, 0.0, 0.0, 1.0, 0.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0]
}
fn rot_z(a: f32) -> [f32; 16] {
    let (c, s) = (a.cos(), a.sin());
    [c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}
/// Sequential rotation of the game (`yiRotMatrixSeq`): order of the axes according to `order`.
fn rotation_seq(rot: [f32; 4], order: u16) -> [f32; 16] {
    let axes = match order {
        0 => [0, 1, 2], 1 => [1, 0, 2], 2 => [1, 2, 0], 3 => [0, 2, 1], 4 => [2, 0, 1], _ => [2, 1, 0],
    };
    axes.iter().fold(identity(), |m, &a| {
        multiply(m, match a { 0 => rot_x(rot[0]), 1 => rot_y(rot[1]), _ => rot_z(rot[2]) })
    })
}
fn trans(pos: [f32; 4]) -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, pos[0], pos[1], pos[2], 1.0]
}
fn interp4(key_value: &InterpKey, r: f32) -> [f32; 4] {
    match key_value.mode {
        1 => {
            // Game Hermite (yiHermiteVec4): start/end tangents in f10/f20.
            let (t, t2) = (r, r * r);
            let (h00, h01, h10, h11) = ((t - 1.0) * (t - 1.0) * (2.0 * t + 1.0), t2 * (3.0 - 2.0 * t), (1.0 - t) * (1.0 - t) * t, (t - 1.0) * t2);
            std::array::from_fn(|i| key_value.start_data[i] * h00 + key_value.end_value[i] * h01 + key_value.tangent0[i] * h10 + key_value.tangent1[i] * h11)
        }
        2 => key_value.end_value,
        _ => std::array::from_fn(|i| key_value.start_data[i] + (key_value.end_value[i] - key_value.start_data[i]) * r),
    }
}
/// Key in force at time t (loop over the total duration, stop at the first flag 1).
fn key_a_time(keys_value: &[InterpKey], time_value: f64) -> Option<(usize, f32)> {
    if keys_value.is_empty() { return None; }
    let total: f64 = keys_value.iter().map(|c| c.duration as f64).sum();
    let t = if total > 0.0 { time_value.rem_euclid(total) } else { 0.0 };
    let mut acc = 0.0f64;
    for (i, c) in keys_value.iter().enumerate() {
        let duration = c.duration as f64;
        if duration <= 0.0 { continue; }
        if t < acc + duration {
            return Some((i, ((t - acc) / duration).clamp(0.0, 1.0) as f32));
        }
        if c.flags_value & 1 != 0 {
            // Stop key (yiKeyFrameAdvanceLinked): we stay at its end value.
            return Some((i, 1.0));
        }
        acc += duration;
    }
    Some((keys_value.len() - 1, 1.0))
}
/// Animated state of the file at time t (units of the game counter: `yiGetFCount`/`yiGetVCount`).
/// Replays `yiAnim_UpdateAll` for kinds 0, 1, 2, 3 and 5, starting from the file's fields.
pub fn evalue(c: &ChunksMap, time_value: f64) -> RenderingState {
    let mut objects: Vec<ObjectState> = c.objects.iter().map(|o| ObjectState {
        matrix: in_units_vertex(multiply(rotation_seq(o.rot, o.order), trans(o.pos)), MAP_SCALE),
        scrolling: [0.0; 2],
    }).collect();
    let mut frames: Vec<u32> = c.groups.iter().map(|_| 0).collect();
    for (oi, obj) in c.objects.iter().enumerate() {
        let (mut rot, mut pos, mut scrolling_value) = (obj.rot, obj.pos, [0f32; 2]);
        for &ai in obj.animations.iter().take(obj.anim_count.min(4) as usize) {
            let Some(an) = c.animations.get(&(ai as u32)) else { continue };
            match an.kind_value {
                0 => if let Some((i, r)) = key_a_time(&an.keys_value, time_value) { pos = interp4(&an.keys_value[i], r); },
                1 => if let Some((i, r)) = key_a_time(&an.keys_value, time_value) { rot = interp4(&an.keys_value[i], r); },
                2 => if let Some((i, r)) = key_a_time(&an.keys_value, time_value) {
                    let v = interp4(&an.keys_value[i], r);
                    scrolling_value = [v[0], v[1]];
                },
                5 => {
                    // Discrete keys: duration 2*w04 per key (yiKeyFrame_main).
                    let total: f64 = an.keys_discrete.iter().map(|k| 2.0 * k.duration as f64).sum();
                    if total > 0.0 {
                        let mut t = time_value.rem_euclid(total);
                        for k in &an.keys_discrete {
                            let d = 2.0 * k.duration as f64;
                            if d <= 0.0 || t < d {
                                rot = [k.rot[0], k.rot[1], k.rot[2], 1.0];
                                pos = [k.pos[0] + obj.pos[0], k.pos[1] + obj.pos[1], k.pos[2] + obj.pos[2], 1.0];
                                break;
                            }
                            t -= d;
                        }
                    }
                }
                _ => {}
            }
            if let Some(e) = objects.get_mut(oi) {
                e.matrix = in_units_vertex(multiply(rotation_seq(rot, obj.order), trans(pos)), MAP_SCALE);
                e.scrolling = scrolling_value;
            }
        }
    }
    // Kind 3: group frame = end of the key in force (no interpolation).
    for (gi, g) in c.groups.iter().enumerate() {
        for &ai in g.animations.iter().take(g.anim_count.min(4) as usize) {
            if let Some(an) = c.animations.get(&ai) {
                if an.kind_value == 3 {
                    if let Some((i, _)) = key_a_time(&an.keys_value, time_value) {
                        frames[gi] = an.keys_value[i].end_value[0] as u32;
                    }
                }
            }
        }
    }
    RenderingState {
        scenery_off: false, alpha_before: false,
        mask_value: 0xFFFF_FFF7,
        objects,
        h84: c.objects.iter().map(|o| o.h84).collect(),
        frames,
    }
}

// ---------- Texture swap (type 6 groups) ----------

/// CBP of a palette slot according to the game's allocation mode (`yiClutAlloc_get256`):
/// exact simulation of the counter, for modes 2, 3 and 4 (None otherwise).
fn cbp_slot(mode: u32, idx: u32) -> Option<u32> {
    if idx >= 0x48 { return None; }
    let (base, split, ofs): (u32, u32, [u32; 4]) = match mode {
        2 => (0xB4000, 0x20, [0x400, 0x500, 0x600, 0x700]),
        3 => (0x18000, 0x20, [0x100, 0x300, 0x500, 0x700]),
        4 => (0x82000, 0x10, [0x100, 0x300, 0x500, 0x700]),
        _ => return None,
    };
    let addr = if idx < split {
        base + (idx / 4) * 0x800 + ofs[(idx % 4) as usize]
    } else {
        0xB8000 + (idx - split) * 0x100
    };
    Some(addr / 64)
}

/// Allocation mode of the file's palette block (word 9 of the type 3 chunk).
fn mode_palettes(textures: &[u8]) -> u32 {
    let mut o = 0xc0usize;
    loop {
        if o + 8 > textures.len() { return 4; }
        let (kind_value, size_value) = (u32le(textures, o), u32le(textures, o + 4) as usize);
        if kind_value == 3 { return u32le(textures, o + 36); }
        if kind_value != 2 || size_value == 0 { return 4; }
        o += 0x40 + size_value;
    }
}

/// Applies the current frames of the swap groups to the already decoded images:
/// the pixels of the GS packet replace the rectangle (x, y, width, height) of the targeted texture
/// block (dbp), with the palette of the frame (full if 256 colours,
/// sub-palette csa if 16). Images cut by CLAMP (size different from the block) are left as they are:
/// their match with the rectangle is not rebuilt here. Returns the targeted images (an index may come twice).
pub fn apply_exchanges(ready: &mut MapReady, geometry: &[u8], textures: &[u8], chunks: &ChunksMap, frames: &[u32]) -> Vec<usize> {
    let palettes = palettes_block(textures).unwrap_or(&[]);
    let mode = mode_palettes(textures);
    let mut changed = Vec::new();
    for (gi, g) in chunks.groups.iter().enumerate() {
        let Some(&f) = frames.get(gi).or_else(|| frames.get(g.id as usize)) else { continue };
        let Some(frame) = g.frames.get(f as usize) else { continue };
        for (n, i) in ready.images.iter().enumerate() {
            if palette_aimed(i, frame, mode, palettes, geometry).is_none() { continue; }
            if let Some(r) = ready.reduced.get_mut(n) { r.clear(); }
            changed.push(n);
        }
        apply_frame(&mut ready.images, frame, mode, palettes, geometry);
    }
    changed
}

/// Start, within the block, of the palette of `image` if the frame targets it (complete pixels and palette), `None` otherwise.
fn palette_aimed(image: &crate::map::Image, frame: &FrameExchange, mode: u32, palettes: &[u8], geometry: &[u8]) -> Option<usize> {
    // The original block is 256x256 on the known maps (animated quarter 128x128).
    if image.key_value.tbp as u32 != frame.dbp || image.width_value < frame.x + frame.width_value || image.height_value < frame.y + frame.height_value { return None; }
    if image.key_value.cbp as u32 != cbp_slot(mode, frame.clut_index as u32)? { return None; }
    if frame.colors == 16 && image.key_value.csa != frame.csa as u8 { return None; }
    let bytes_value = match frame.psm {
        19 => frame.width_value as usize * frame.height_value as usize,
        20 => frame.width_value as usize * frame.height_value as usize / 2,
        _ => return None,
    };
    geometry.get(frame.packet_start + 14 * 8..frame.packet_start + 14 * 8 + bytes_value)?;
    let colors = match frame.colors { 256.. => 1024, 16 => 64, _ => return None };
    let clut_start = frame.packet_start + frame.qwc * 16;
    if geometry.get(clut_start..clut_start + frame.colors as usize * 4).map_or(0, |c| c.len()) < colors { return None; }
    palette_start(image.key_value.cbp as u32).filter(|d| d + 1024 <= palettes.len())
}

/// Copies an image of a swap group into the map images it targets; returns their number.
fn apply_frame(images: &mut [crate::map::Image], frame: &FrameExchange, mode: u32, palettes: &[u8], geometry: &[u8]) -> usize {
    let mut modified_value = 0usize;
    // The pixels follow the 14 header qwords of the packet (DMA, GIF, 5 registers, IMAGE tag).
    let pixels_start = frame.packet_start + 14 * 8;
    let bytes_count = match frame.psm {
        19 => frame.width_value as usize * frame.height_value as usize,
        20 => frame.width_value as usize * frame.height_value as usize / 2,
        _ => return 0,
    };
    let pixels = match geometry.get(pixels_start..pixels_start + bytes_count) { Some(p) => p, None => return 0 };
    let clut_start = frame.packet_start + frame.qwc * 16;
    let clut = geometry.get(clut_start..clut_start + frame.colors as usize * 4).unwrap_or(&[]);
    for image in images.iter_mut() {
        let Some(start_data) = palette_aimed(image, frame, mode, palettes, geometry) else { continue };
        image.name_value = None;
        let mut palette = palette_from_bytes(&palettes[start_data..start_data + 1024], true);
        if frame.colors >= 256 {
            palette = palette_from_bytes(&clut[..1024], true);
        } else {
            let base = frame.csa as usize * 16;
            for i in 0..16 {
                let o = 4 * i;
                palette[base + i] = [clut[o], clut[o + 1], clut[o + 2], clut[o + 3]];
            }
        }
        let four = frame.psm == 20;
        let base = if four { image.key_value.csa as usize * 16 } else { 0 };
        let (fw, fh, iw) = (frame.width_value as usize, frame.height_value as usize, image.width_value as usize);
        for yy in 0..fh {
            for xx in 0..fw {
                let n = yy * fw + xx;
                let idx = if four { (pixels[n / 2] >> ((n & 1) * 4)) as usize & 15 } else { pixels[n] as usize };
                let o = ((frame.y as usize + yy) * iw + frame.x as usize + xx) * 4;
                if o + 4 <= image.rgba.len() {
                    image.rgba[o..o + 4].copy_from_slice(&palette[base + idx]);
                }
            }
        }
        modified_value += 1;
    }
    modified_value
}

// ---------- Drawing of the animated scenery (single pass of Moteur::image) ----------

/// Safeguard: beyond this, an object stays still. (A binding only covers one entry: the GLES limit does not apply.)
const OBJECTS_MAX: usize = 1024;
/// Entry 0 reserved = identity (unknown objects or beyond the limit).
const STEP_UNIFORM_MIN: usize = 80;

/// Pipelines of the animated scenery: same states as `Engine` (groups 0 and 1 shared),
/// plus group 2 = matrix + scroll of the object, with dynamic offset.
pub struct SceneryAnime {
    /// [two faces][blend, then alpha and additive with depth written][fog]
    tubes: [[[wgpu::RenderPipeline; 2]; 5]; 2],
    /// Full opaque scenery, without `discard`.
    full_data: [[wgpu::RenderPipeline; 2]; 2],
    plan_object: wgpu::BindGroupLayout,
    /// For the tubes of the animated groups, created only when loading the maps that have some.
    code: wgpu::ShaderModule,
    plan: wgpu::PipelineLayout,
    /// Those already made: the next maps use them again, without a pause to compile them.
    animated: std::sync::Mutex<HashMap<AnimeKey, wgpu::RenderPipeline>>,
    step: usize,
}

/// (`Group::anime`, two faces, blend and depth, fog) of an animated tube.
type AnimeKey = (u8, bool, usize, bool);
/// Blends and depth written, in the order of the second index of the tubes.
const VARIANTS: [(Blend, bool); 5] = [(Blend::Opaque, true), (Blend::Alpha, false), (Blend::Additive, false), (Blend::Alpha, true), (Blend::Additive, true)];
/// Scenery tube; `anime` (see `Group::anime`) chooses the entry point and the buffer of the second key.
#[allow(clippy::too_many_arguments)]
fn tube(device: &wgpu::Device, code: &wgpu::ShaderModule, plan: &wgpu::PipelineLayout, anime: u8, mel: Blend, mist: bool, full_value: bool, two_faces: bool, write_z: bool) -> wgpu::RenderPipeline {
    use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
    let blend = match mel {
        Blend::Opaque => None,
        Blend::Alpha => Some(F::OneMinusSrcAlpha),
        Blend::Additive => Some(F::One),
    }.map(|d| wgpu::BlendState { color: B { src_factor: F::SrcAlpha, dst_factor: d, operation: O::Add }, alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } });
    let (input, second_value) = match anime {
        MODE_POSITIONS => ("positions_vertex", Some(wgpu::VertexFormat::Float32x3)),
        MODE_TEXCOORDS => ("uv_vertex", Some(wgpu::VertexFormat::Float32x2)),
        MODE_COLORS => ("color_vertex", Some(wgpu::VertexFormat::Unorm8x4)),
        MODE_SCROLLING => ("scroll_vertex", None),
        MODE_REFLECTION => ("reflection_vertex", None),
        MODE_REFLECTION_POSITIONS => ("vertex_reflection_positions", Some(wgpu::VertexFormat::Float32x3)),
        _ => ("vertex_v", None),
    };
    let attribute = second_value.map(|format| [wgpu::VertexAttribute { format, offset: 0, shader_location: 3 }]);
    let attributes_value = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4];
    let mut buffers_value = vec![wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<crate::map::VertexValue>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes_value }];
    if let Some(a) = &attribute {
        buffers_value.push(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<SecondVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: a });
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: Some(plan),
        vertex: wgpu::VertexState { module: code, entry_point: Some(input), compilation_options: Default::default(), buffers: &buffers_value },
        primitive: wgpu::PrimitiveState { cull_mode: if two_faces { None } else { crate::FACES_MAP.cull_mode }, ..crate::FACES_MAP },
        depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: mel == Blend::Opaque || write_z,
            depth_compare: wgpu::CompareFunction::GreaterEqual, stencil: Default::default(), bias: Default::default() }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: code, entry_point: Some(match (mist, full_value) {
                (true, false) if mel == Blend::Opaque => "fragment_cut_mist", (false, false) if mel == Blend::Opaque => "fragment_cut",
                (true, false) => "fragment_mist", (false, false) => "fragment", (true, true) => "fragment_full_mist", (false, true) => "fragment_full" }), compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })] }),
        multiview: None, cache: None,
    })
}

/// Neither the sky, nor the layers without depth, nor water.
fn stops_light(g: &Group) -> bool { !g.rank.background && (g.blend_value == Blend::Opaque || g.write_z) && !water(g) }
/// A wide flat animated surface: it has nothing to hide from the light, and would cover the whole shadow map.
fn water(g: &Group) -> bool {
    let side = |k: usize| g.max[k] - g.min[k];
    g.anime != 0 && side(1) < 0.1 * side(0).min(side(2))
}

/// Tube variant of a group (second index of `SceneryAnime::tubes`).
fn variant(g: &Group) -> usize {
    g.blend_value as usize + if g.write_z && g.blend_value != Blend::Opaque { 2 } else { 0 }
}

/// GPU buffers of a loaded map, with the animated state frozen at upload (once).
pub struct SceneryCharge {
    vertices: wgpu::Buffer,
    /// Second key of the animated vertices (the first ones of `vertices`), absent from a still map.
    seconds: Option<wgpu::Buffer>,
    tubes_animes: HashMap<AnimeKey, wgpu::RenderPipeline>,
    indices: wgpu::Buffer,
    /// Texture of the video screens of the map (see `video_scene`).
    pub film: Option<wgpu::Texture>,
    images: Vec<[wgpu::BindGroup; 4]>,
    groups: Vec<Group>,
    link_objects: wgpu::BindGroup,
    objects_buffer: wgpu::Buffer,
    /// Objects of the map served by `objects_buffer`. Entry 0 = identity, object i -> entry i + 1; each entry
    /// exists twice: faces culled, then faces clipped.
    objects: usize,
    /// (current content of `objects_buffer`, draft of the next): nothing is sent if nothing changes.
    blocks: std::sync::Mutex<(Vec<u8>, Vec<u8>)>,
    /// Animated images by swap: image index -> (swap group, one texture per image of the group).
    exchanges: std::collections::HashMap<usize, (usize, Vec<[wgpu::BindGroup; 4]>)>,
}
impl SceneryCharge {
    /// Objects that stop the light (see `draw_for_shadow`), and whether their very shape is animated, not only their place.
    /// Images that slide and colours that change are no movement.
    pub(crate) fn casters(&self) -> std::collections::BTreeMap<u16, bool> {
        let mut found = std::collections::BTreeMap::new();
        for g in self.groups.iter().filter(|g| stops_light(g) && g.object != u16::MAX) { *found.entry(g.object).or_insert(false) |= g.anime == 1; }
        found
    }
}

/// Scenery of a map sent ahead of the change, piece by piece. Empty: `SceneryAnime::charge` sends everything.
#[derive(Default)]
pub struct SceneryAhead {
    /// In the order of `MapReady::images`; `None`: left to `charge`.
    textures: Vec<Option<wgpu::Texture>>,
    /// Vertices, second keys, indices.
    buffers: Option<(wgpu::Buffer, Option<wgpu::Buffer>, wgpu::Buffer)>,
}

fn scenery_buffers(device: &wgpu::Device, file: &wgpu::Queue, p: &MapReady) -> (wgpu::Buffer, Option<wgpu::Buffer>, wgpu::Buffer) {
    (crate::upload_buffer(device, file, &p.vertices, wgpu::BufferUsages::VERTEX),
        (!p.seconds.is_empty()).then(|| crate::upload_buffer(device, file, &p.seconds, wgpu::BufferUsages::VERTEX)),
        crate::upload_buffer(device, file, &p.indices, wgpu::BufferUsages::INDEX))
}

impl SceneryAhead {
    /// Sends about `budget` bytes of the map; true once nothing is left. `reduced`: the anisotropic filter is on.
    pub fn step(&mut self, device: &wgpu::Device, file: &wgpu::Queue, p: &mut MapReady, reduced: bool, budget: usize) -> bool {
        let mut sent = 0;
        if self.buffers.is_none() {
            sent = std::mem::size_of_val(&p.vertices[..]) + std::mem::size_of_val(&p.seconds[..]) + std::mem::size_of_val(&p.indices[..]);
            self.buffers = Some(scenery_buffers(device, file, p));
        }
        let packs = crate::ffx_packs::active_value().is_some();
        while let Some(i) = p.images.get(self.textures.len()) {
            if sent >= budget { return false; }
            let n = self.textures.len();
            // Video screens and pack images are left to `charge`.
            let left = i.key_value.est_film() || packs && i.name_value.is_some();
            self.textures.push((!left).then(|| {
                sent += i.rgba.len();
                crate::upload_image(device, file, i, p.reduced.get(n).map_or(&[], |r| &r[..]), reduced)
            }));
            // The reduced copies are on the card now.
            if let (false, Some(r)) = (left, p.reduced.get_mut(n)) { *r = Vec::new(); }
        }
        true
    }

    /// Images changed since they were sent: `charge` sends them again.
    pub fn discard(&mut self, changed: &[usize]) {
        for &n in changed { if let Some(t) = self.textures.get_mut(n) { *t = None; } }
    }
}

impl SceneryAnime {
    pub fn new_value(m: &Engine) -> Result<SceneryAnime, String> {
        let device = &m.device;
        let align = (device.limits().min_uniform_buffer_offset_alignment as usize).max(16);
        let step = STEP_UNIFORM_MIN.next_multiple_of(align);
        let plan_object = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0, visibility: wgpu::ShaderStages::VERTEX, count: None,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None },
            }],
        });
        let code = device.create_shader_module(wgpu::include_wgsl!("ambience.wgsl"));
        let plan = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&m.plan_view, &m.plan_image, &plan_object],
            push_constant_ranges: &[],
        });
        // First index: 1 if the faces seen from behind stay visible.
        let tubes = [false, true].map(|d| VARIANTS.map(|(mel, z)| [false, true].map(|mist| tube(device, &code, &plan, 0, mel, mist, false, d, z))));
        let full_data = [false, true].map(|d| [false, true].map(|mist| tube(device, &code, &plan, 0, Blend::Opaque, mist, true, d, true)));
        Ok(SceneryAnime { tubes, full_data, plan_object, code, plan, animated: Default::default(), step })
    }

    /// Sends vertices, indices, images (those not already in `ahead`) and the object matrix buffer (once).
    pub fn charge(&self, m: &Engine, p: &MapReady, state_value: &RenderingState, ahead: SceneryAhead) -> SceneryCharge {
        let (vertices, seconds, indices) = ahead.buffers.unwrap_or_else(|| scenery_buffers(&m.device, &m.file, p));
        let mut sent = ahead.textures.into_iter();
        let mut film = None;
        let hd = m.images_hd(&p.images);
        let images = p.images.iter().zip(hd).enumerate().map(|(n, (i, hd))| {
            let before = sent.next().flatten();
            if let Some(links) = hd { return links; }
            if let Some(links) = before.and_then(|t| m.links_ahead(i, &t)) { return links; }
            if !i.key_value.est_film() { return m.send_image_with(i, p.reduced.get(n).map_or(&[], |r| &r[..])).1; }
            let (texture, links) = m.send_image_kept(i);
            film = Some(texture);
            links
        }).collect();
        let objects = p.groups.iter().filter(|g| g.object != u16::MAX).map(|g| g.object as usize + 1).max().unwrap_or(0).min(OBJECTS_MAX);
        let size_value = (self.step * 2 * (objects + 1)) as u64;
        let objects_buffer = m.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: size_value, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let link_objects = m.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &self.plan_object,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &objects_buffer, offset: 0, size: std::num::NonZero::new(self.step as u64),
            }) }],
        });
        let mut tubes_animes = HashMap::new();
        for g in p.groups.iter().filter(|g| g.anime != 0) {
            let v = variant(g);
            let key = (g.anime, g.two_faces, v, g.fog);
            tubes_animes.entry(key).or_insert_with(|| self.animated.lock().unwrap().entry(key).or_insert_with(|| {
                tube(&m.device, &self.code, &self.plan, g.anime, VARIANTS[v].0, g.fog, false, g.two_faces, VARIANTS[v].1)
            }).clone());
        }
        let charge = SceneryCharge {
            vertices,
            seconds,
            tubes_animes,
            indices,
            images,
            film,
            groups: p.groups.clone(),
            link_objects,
            objects_buffer,
            objects,
            blocks: Default::default(),
            exchanges: Default::default(),
        };
        self.refresh(m, &charge, state_value);
        charge
    }

    /// Sends ONCE all the images of the swap groups (yiAnim); `draw_value` then chooses the one of
    /// `RenderingState::frames` without sending anything. An image targeted by two groups stays with the first. Returns the number
    /// of animated images.
    pub fn charge_exchanges(&self, m: &Engine, charge: &mut SceneryCharge, p: &MapReady, geometry: &[u8], textures: &[u8], chunks: &ChunksMap) -> usize {
        let palettes = palettes_block(textures).unwrap_or(&[]);
        let mode = mode_palettes(textures);
        let copy = |i: &crate::map::Image| crate::map::Image { width_value: i.width_value, height_value: i.height_value, rgba: i.rgba.clone(), key_value: i.key_value, name_value: None };
        for (gi, g) in chunks.groups.iter().enumerate() {
            for (n, image) in p.images.iter().enumerate() {
                let aim = |f: &FrameExchange| palette_aimed(image, f, mode, palettes, geometry).is_some();
                if charge.exchanges.contains_key(&n) || !g.frames.iter().any(aim) { continue; }
                let variants = g.frames.iter().map(|f| {
                    let mut i = [copy(image)];
                    apply_frame(&mut i, f, mode, palettes, geometry);
                    m.send_image(&i[0])
                }).collect();
                charge.exchanges.insert(n, (gi, variants));
            }
        }
        charge.exchanges.len()
    }

    /// Sends the object matrices and scrolls: to call on each frame, before `draw_value`.
    /// The buffer is only rewritten if its content changes (under OpenGL ES, each send costs a buffer).
    pub fn refresh(&self, m: &Engine, charge: &SceneryCharge, state_value: &RenderingState) {
        let mut blocks = charge.blocks.lock().unwrap();
        let (sent, block_value) = &mut *blocks;
        block_value.clear();
        block_value.resize(self.step * 2 * (charge.objects + 1), 0);
        // Inputs: 0 = identity; object i -> entry i+1 (beyond: identity).
        let ident = ObjectState::default();
        for (input, bytes_value) in block_value.chunks_exact_mut(self.step).enumerate() {
            let rank = input % (charge.objects + 1);
            let e = if rank == 0 { &ident } else { state_value.objects.get(rank - 1).unwrap_or(&ident) };
            // The VU1 kernel adds f98 to the texcoords after ITOF4 (/16) then FTOI4 (x16):
            // the uv offset in normalised uv is therefore f98/256 (pass L_0b78 of the microcode).
            // Modes 1, 3 and 4: raw f98 is the weight of the second key (5.w of the kernel).
            let next_here = [e.scrolling[0] / 256.0, e.scrolling[1] / 256.0, (input > charge.objects) as u32 as f32, e.scrolling[0]];
            for (o, v) in bytes_value.chunks_exact_mut(4).zip(e.matrix.iter().chain(&next_here)) {
                o.copy_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        if sent != block_value {
            m.file.write_buffer(&charge.objects_buffer, 0, block_value);
            std::mem::swap(sent, block_value);
        }
    }

    /// Adds the animated scenery to the pass: visible groups only (game mask),
    /// object matrix and scroll per group. Groups off the screen are skipped.
    /// Groups that follow each other in the index buffer with the same state go in a single call
    /// (same triangles in the same order). Returns the number of draw calls.
    pub fn draw_value(&self, m: &Engine, pass: &mut wgpu::RenderPass, charge: &SceneryCharge, state_value: &RenderingState) -> usize {
        self.draw_part(m, pass, charge, state_value, false) + self.draw_part(m, pass, charge, state_value, true)
    }

    /// One of the two game passes: before the characters, or after (foliage, windows, water). The translucent pieces
    /// are drawn from farthest to nearest.
    pub fn draw_part(&self, m: &Engine, pass: &mut wgpu::RenderPass, charge: &SceneryCharge, state_value: &RenderingState, after_characters: bool) -> usize {
        self.draw_filter(m, pass, charge, state_value, after_characters, |_| true)
    }

    /// What stops the light and receives the shadows: neither the sky nor the layers without depth.
    pub(crate) fn draw_for_shadow(&self, m: &Engine, pass: &mut wgpu::RenderPass, charge: &SceneryCharge, state_value: &RenderingState, after_characters: bool, chosen: &dyn Fn(u16) -> bool) -> usize {
        self.draw_filter(m, pass, charge, state_value, after_characters, |g| stops_light(g) && chosen(g.object))
    }

    fn draw_filter(&self, m: &Engine, pass: &mut wgpu::RenderPass, charge: &SceneryCharge, state_value: &RenderingState, after_characters: bool, guard_value: impl Fn(&Group) -> bool) -> usize {
        pass.set_bind_group(0, &m.link_view, &[]);
        pass.set_vertex_buffer(0, charge.vertices.slice(..));
        if let Some(b) = &charge.seconds { pass.set_vertex_buffer(1, b.slice(..)); }
        pass.set_index_buffer(charge.indices.slice(..), wgpu::IndexFormat::Uint32);
        let (clip, without_tint) = *m.current_view.lock().unwrap();
        // What the GPU will read, even if `state_value` has changed since `refresh`: the framing and the merges depend on it.
        let blocks = charge.blocks.lock().unwrap();
        let uniform = |input: usize| &blocks.0[input * self.step..][..STEP_UNIFORM_MIN];
        // Object matrix then view of the last framed entry.
        let mut frame_value = (usize::MAX, [[0.0f32; 4]; 4]);
        // Pending call: (state, uniform entry, indices).
        let mut wait_value: Option<((bool, bool, usize, usize, u8, bool, u8), usize, std::ops::Range<u32>)> = None;
        // Last pipeline, image and uniform set on the pass.
        let (mut pose, mut bound, mut object) = (None, None, None);
        let mut n = 0;
        let mut emit_value = |(key_value, input, indices): ((bool, bool, usize, usize, u8, bool, u8), usize, std::ops::Range<u32>)| {
            let (full_value, fog, blend_value, image, edges, two, anime) = key_value;
            if pose != Some((full_value, fog, blend_value, two, anime)) {
                pass.set_pipeline(if anime != 0 { &charge.tubes_animes[&(anime, two, blend_value, fog)] }
                    else if full_value { &self.full_data[two as usize][fog as usize] } else { &self.tubes[two as usize][blend_value as usize][fog as usize] });
                pose = Some((full_value, fog, blend_value, two, anime));
            }
            if bound != Some((image, edges)) {
                let variant = charge.exchanges.get(&image).and_then(|(gi, v)| v.get(*state_value.frames.get(*gi)? as usize));
                pass.set_bind_group(1, &variant.unwrap_or(&charge.images[image])[edges as usize], &[]);
                bound = Some((image, edges));
            }
            if object != Some(input) {
                pass.set_bind_group(2, &charge.link_objects, &[(input * self.step) as u32]);
                object = Some(input);
            }
            pass.draw_indexed(indices, 0, 0..1);
            n += 1;
        };
        // Opaques: any order gives the same picture; the others follow the game's order.
        let distance_of = |g: &Group, c: [f32; 3]| {
            let input = if (g.object as usize) < charge.objects { g.object as usize + 1 } else { 0 };
            let o = uniform(input);
            let read_data = |i: usize| f32::from_bits(u32::from_le_bytes(o[4 * i..4 * i + 4].try_into().unwrap()));
            let world: [f32; 4] = std::array::from_fn(|j| c[0] * read_data(j) + c[1] * read_data(4 + j) + c[2] * read_data(8 + j) + read_data(12 + j));
            (0..4).map(|k| world[k] * clip[k][3]).sum::<f32>()
        };
        let distance = |g: &Group| distance_of(g, g.rank.center);
        // Opaque pieces: the nearest first, so that the GPU skips what they hide instead of painting it over (half of the pixels
        // of a town). By the middle of the piece in depth: a floor under the camera reaches far, it does not come before a wall.
        let middle = |g: &Group| {
            let (near, far) = (0..8).map(|k| distance_of(g, std::array::from_fn(|a| if k >> a & 1 == 0 { g.min[a] } else { g.max[a] })))
                .fold((f32::INFINITY, 0.0f32), |(near, far), w| (near.min(w), far.max(w)));
            near.max(0.0) + far
        };
        let mut order: Vec<((u8, f32), &Group)> = charge.groups.iter()
            .filter(|g| guard_value(g) && g.rank.after_characters == after_characters && (g.object == u16::MAX || state_value.visible(g.object)))
            .map(|g| (match (g.blend_value, g.rank) {
                (Blend::Opaque, r) if !after_characters => (0, if !m.near_first { 0.0 } else if r.background { f32::INFINITY } else { middle(g) }),
                (_, r) if r.background => (1, 0.0),
                (_, r) if r.last_data => (3, 0.0),
                _ => (2, -distance(g)),
            }, g)).collect();
        order.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        for (_, g) in order {
            let input = if (g.object as usize) < charge.objects { g.object as usize + 1 } else { 0 } + if g.slice_value { charge.objects + 1 } else { 0 };
            if frame_value.0 != input {
                let o = uniform(input);
                let o: [f32; 16] = std::array::from_fn(|i| f32::from_bits(u32::from_le_bytes(o[4 * i..4 * i + 4].try_into().unwrap())));
                frame_value = (input, std::array::from_fn(|i| std::array::from_fn(|c| (0..4).map(|k| o[4 * i + k] * clip[k][c]).sum())));
            }
            let view_value = &frame_value.1;
            // The bounds cover both keys, not an extrapolation outside [0, 1].
            let extrapolate = matches!(g.anime, MODE_POSITIONS | MODE_REFLECTION_POSITIONS) && !(0.0..=1.0).contains(&f32::from_le_bytes(uniform(input)[76..80].try_into().unwrap()));
            if !extrapolate && crate::outside_field(view_value, g.min, g.max) { continue; }
            let full_value = g.full_value && without_tint && !charge.exchanges.contains_key(&g.image) && (g.slice_value || crate::in_volume(view_value, g.min, g.max));
            let key_value = (full_value, g.fog, variant(g), g.image, g.edges, g.two_faces, g.anime);
            match &mut wait_value {
                Some((c, e, i)) if *c == key_value && i.end == g.indices.start && uniform(*e) == uniform(input) => i.end = g.indices.end,
                _ => {
                    if let Some(a) = wait_value.replace((key_value, input, g.indices.clone())) { emit_value(a); }
                }
            }
        }
        if let Some(a) = wait_value { emit_value(a); }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ram_synthetic() -> Vec<u8> {
        let mut ram = vec![0u8; 0x800000];
        fn pose(ram: &mut [u8], address_value: u32, v: u32) {
            ram[address_value as usize..address_value as usize + 4].copy_from_slice(&v.to_le_bytes());
        }
        // Colour + fog coefficients of the camp (measurements of the snapshots).
        pose(&mut ram, WORKS_ADDRESS + MIST_COLOR_OFFSET, 0x8049_689e);
        pose(&mut ram, WORKS_ADDRESS + MIST_COEFF_OFFSET, (-0.0591647327f32).to_bits());
        pose(&mut ram, WORKS_ADDRESS + MIST_COEFF_OFFSET + 4, 105.0f32.to_bits());
        // Identity matrices * 10 (map) and identity (camera).
        for i in 0..3u32 {
            pose(&mut ram, MAP_MATRIX_ADDRESS + 20 * i, 10.0f32.to_bits());
        }
        pose(&mut ram, MAP_MATRIX_ADDRESS + 15 * 4, 1.0f32.to_bits());
        for i in 0..4u32 {
            pose(&mut ram, CAMERA_ADDRESS + 16 * i + 4 * i, 1.0f32.to_bits());
        }
        ram
    }

    #[test]
    fn mist_from_ram_compliant() {
        let am = from_ram(&ram_synthetic());
        assert_eq!(am.mist_color, [158.0 / 255.0, 104.0 / 255.0, 73.0 / 255.0]);
        assert!((am.mist[0] * 255.0 + 0.0591647327).abs() < 1e-6);
        assert_eq!(am.mist[1], 105.0 / 255.0);
        assert_eq!(am.matrix[0][0], 10.0);
        assert_eq!(am.screen, SCREEN);
    }

    #[test]
    fn cbp_slot_mode4_compliant() {
        // Slots 0..15 (region A, step 8) then 16+ (region B, step 4): rule of map.rs.
        assert_eq!(cbp_slot(4, 0), Some(8324));
        assert_eq!(cbp_slot(4, 15), Some(8444));
        assert_eq!(cbp_slot(4, 16), Some(11776));
        assert_eq!(cbp_slot(4, 17), Some(11780));
        assert_eq!(cbp_slot(2, 0), Some(11536));
        assert_eq!(cbp_slot(3, 0), Some(1540));
        assert_eq!(cbp_slot(0, 0), None);
    }

    #[test]
    fn rotation_seq_order0_compliant() {
        // Y rotation alone, order 0: composes the matrix measured in RAM for the camp.
        let m = rotation_seq([0.0, std::f32::consts::FRAC_PI_2, 0.0, 1.0], 0);
        assert!(m[0].abs() < 1e-6 && (m[2] + 1.0).abs() < 1e-6 && (m[8] - 1.0).abs() < 1e-6 && m[10].abs() < 1e-6);
        let t = multiply(m, trans([35.0, 0.0, 230.0, 1.0]));
        assert_eq!([t[12], t[13], t[14]], [35.0, 0.0, 230.0]);
    }
}
