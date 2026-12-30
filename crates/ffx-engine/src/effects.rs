//! "ppp" field effects layer (fireflies, flames, swarms, flows): sprites and meshes READ from the game's RAM,
//! textures READ from the ISO, drawn as instanced quads. No GS/GIF packet is read.
//! Structures: ref/ffxdecomp (particle_slot.h, types_abm.h, types_atel.h, oef2.h, shape_animation.h).
use crate::{map::Image, bytes_value, Engine, FORMAT, DEPTH};
use ffx_assets::texture::palette_from_bytes;
use std::collections::HashMap;

/// g_pppFpSlotTable: one emitter (Slot80) per entry of the map's PDT.
const EMITTERS: u32 = 0x006e_3bd0;
const EMITTER_STEP: u32 = 0x80;
/// g_pppFpAttachments (0x50 bytes per emitter): flag 0x10 = emitter hidden.
const ATTACHES: u32 = 0x006e_7c00;
const ATTACHMENT_STEP: u32 = 0x50;
const CACHE: u32 = 0x10;
/// Slot80.status: negative = running (pppFpLoop), except this value = free.
const FREE: i32 = -0x1000;
/// g_pppFpPdt: pointer to the PDT (HeapCfg of 0x20 bytes, number of emitters at +4, then the FpPdtEntry).
const PDT: u32 = 0x006e_7bfc;
/// g_pppFpHeapMgr.tbl: table of the sprite animations of the PDT.
const TABLE_SPRITES: u32 = 0x006e_7bd0 + 0x24;
/// Recognised draw callbacks (T6_PrOps.runClass).
const DRAWING_SPRITE: u32 = 0x0026_da30; // pppDrawShape
const DRAWING_SPRITE_X: u32 = 0x0028_f408; // pppDrawShapeX
/// Trails (T6_PrOps, called after an event): ring of past positions, one copy every `espacement`.
const TRAIL_GRADIENT: u32 = 0x0028_9160; // KeShpTrailGrad_Draw
const RIBBON: u32 = 0x0028_9b68; // KeShpRibbon_Draw
/// Textured meshes (OMD) with scrolling UVs, same callback slot.
const MODEL_LOOP: u32 = 0x0027_8cb8; // pppDrawMdlLoopDraw
const MODEL_SEA: u32 = 0x0027_2a28; // pppDrawMdlSeaDraw
/// Fixed mesh (Zanarkand holographic panels), without scrolling (particle_28D740.c, pppDrawMdl3Draw).
const FIXED_MODEL: u32 = 0x0028_e6b0;
/// Particle field (sun halo, flames, sparks, smoke), same callback slot.
const FIELD: u32 = 0x0027_15a8; // pppDrawShapeFieldDraw
const FIELD_CAMERA: u32 = 0x0027_5c20;
/// Full-screen texture veil with scrolling UVs, same callback slot (particle_27ED88.c).
const FILTER_SCREEN: u32 = 0x0027_edc0; // pppDrawFilterDraw
/// Rain: one-pixel lines around the camera, which fade upwards.
const RAIN: u32 = 0x0027_4ce8; // pppDrawRainDraw
const DROPS_MAX: u32 = 4096;
/// struct Particle: one particle of a field.
const PARTICLE_STEP: u32 = 0xa0;
/// OmdH: type of group "textured quadrilaterals" and sizes of its records.
/// OMD face types (types_task.h: G3, G3L, GT3, GT3L, G4, G4L, GT4, GT4L; L = normals in addition): bytes, vertices, texture.
pub(crate) const FACES_OMD: [(u32, usize, bool); 8] = [(20, 3, false), (28, 3, false), (32, 3, true), (40, 3, true),
    (24, 4, false), (32, 4, false), (40, 4, true), (48, 4, true)];
/// g_OpClipBounds.bounds: centre and half-extents (inner, outer) of the mesh drawing area.
const BOUNDS_DRAWING: u32 = 0x004f_43a0 + 0x30;
const POINTS_RIBBON: u32 = 28;
/// g_pppCameraMatrix, g_pppScreenMatrix: copied by pppFpLoop.
const CAMERA: u32 = 0x006a_3970;
const SCREEN_GAME: u32 = 0x006a_3a70;
/// Attachment of an emitter: world matrix supplied (FP_USE_MATRIX).
const ATTACHMENT_MATRIX: u32 = 0x100;
/// FP_ATTACH_MASK: character 1, scenery group 2, local frame 4, scenery object 8.
const ATTACHMENT_TRACKING: u32 = 0xf;
/// g_YiRenderWork.ent: matrices of the scenery objects (0xc0 bytes each, group identifier at +0x74, count at -0x18).
const OBJECTS_SCENERY: u32 = 0x0060_06d0;
/// g_pppFpWoodMatrix.
const FOLIAGE_VIEW: u32 = 0x006a_3a30;
/// ScriptWork: local base of the particle (+0x10, 3 vectors).
const OBJ_BASE: u32 = 0x10;
/// ScriptWork: local -> screen matrix of the GS (+0x50) and start of the work area (+0xA0).
const OBJ_MATRIX: u32 = 0x50;
const OBJ_WORK: u32 = 0xa0;
/// Section of a map's texture file that carries the effect textures (OEF2).
const SECTION_OEF2: usize = 5;
/// Section of a map's geometry file that carries the animated effect textures: sequence of pieces of
/// 16 header bytes (tag, size / 16), from "YNDT" to "YNED" (rcbgLoadBin).
const SECTION_ANIMATIONS: usize = 15;
const PIECE_ANIMATION: &[u8] = b"YNFT";
const PIECE_END: &[u8] = b"YNED";
/// Slots of g_pppFpSlotTable.
const EMITTERS_MAX: u32 = 128;
/// Guard against a corrupted linked list.
const OBJECTS_MAX: usize = 4096;

/// Corner of a sprite: game screen homogeneous (x, y centred on 2048 after division, z 24 bits, w).
pub type Homogeneous = [f32; 4];

#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    /// Top-left, top-right, bottom-left, bottom-right (order of a triangle strip).
    pub corners: [Homogeneous; 4],
    /// Texture coordinates per corner, as a fraction of 2^TW x 2^TH (TEX0).
    pub uv: [[f32; 2]; 4],
    /// Modulation per corner, 128 = 1.0.
    pub colors: [[u8; 4]; 4],
    /// Repeated texture (meshes with scrolling UVs); otherwise clamped.
    pub repeat: bool,
    pub tex0: u64,
    /// Animated texture: (rank of the animation in the map, image); replaces the fixed image of the TEX0.
    pub anime: Option<(u8, u8)>,
    /// Byte of the ALPHA register (0x48 additive, 0x44 alpha, 0x42 subtractive, 0x88 opaque).
    pub blend_value: u8,
    /// Original emitter (diagnostic).
    pub emitter_value: u16,
    /// Draws without depth test (requested by some spells).
    pub without_z: bool,
    /// Writes the depth (module meshes).
    pub write_z: bool,
    /// Identity of an image from one game frame to the next (original particle), 0 = none. Used for intermediate images (`smooth_value`).
    pub ident: u64,
    pub mist: Mist,
}

/// Distance fog: colour, and the share of that colour at each corner (0: none, 255: full).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mist { pub color_value: [u8; 4], pub parts: [u8; 4] }

/// g_OpFogParam: colour (3 bytes), then at +0x10 the fog curve and at +0x20 that of the fade near the
/// camera, each {slope, minimum, offset, maximum}, a function of the depth w.
const FOG: u32 = 0x0070_3fa0;

/// Applies what the flags of `op_shape_draw` (0x800, 0x400) and `op1_md_draw` (0x200, 0x100) request: fog and
/// fade. A shape takes the depth of its first corner, a mesh (`per_corner`) that of each vertex.
pub(crate) fn scramble(r: &Ram, sprites: &mut [Sprite], fog: bool, fade_value: bool, per_corner: bool) {
    if sprites.is_empty() || !(fog || fade_value) { return; }
    let curve = |i: u32| -> [f32; 4] { std::array::from_fn(|k| r.f32(FOG + 0x10 * i + 4 * k as u32)) };
    let (b, e) = (curve(1), curve(2));
    let color_value = [r.u8(FOG), r.u8(FOG + 1), r.u8(FOG + 2), 0];
    for s in sprites {
        let w: [f32; 4] = std::array::from_fn(|i| s.corners[if per_corner { i } else { 0 }][3]);
        if fog { s.mist = Mist { color_value, parts: w.map(|w| 255 - (w * b[0] + b[3]).min(b[3]).max(b[1]).clamp(0.0, 255.0) as u8) }; }
        if fade_value {
            for (c, w) in s.colors.iter_mut().zip(w) {
                let k = (w * e[0] + e[2]).min(e[3]).max(0.0) / 128.0;
                *c = c.map(|v| (v as f32 * k) as u8);
            }
        }
    }
}

/// Gives the identity `source` to the draws that do not yet have a finer one.
pub fn identify(sprites: &mut [Sprite], source: u64) {
    for s in sprites { if s.ident == 0 { s.ident = source; } }
}

/// Texture = image already drawn (refraction), declared 512x512 like the game's copy; see `Effects::copy_screen`.
pub const TEX0_SCREEN: u64 = 0x1a00 | 8 << 14 | 9 << 26 | 9 << 30 | 0x3fff << 37;

/// Texture = image shown on the previous turn (blur of the battle effects); see `Effects::pose_previous`.
pub const TEX0_PREVIOUS: u64 = 0x1b00 | 8 << 14 | 9 << 26 | 9 << 30 | 0x3ffe << 37;
/// Texture = screen photo taken by the game (`opus_frame_grab_path3`): fragments of the battle entry; see `pose_photo`.
pub const TEX0_PHOTO: u64 = 0x1c00 | 8 << 14 | 9 << 26 | 9 << 30 | 0x3ffd << 37;
/// Displayed size of the screen images, declared 512x512.
const SCREEN_SIZE: [f32; 2] = [512.0, 416.0];

pub(crate) struct Ram<'a>(pub(crate) &'a [u8]);
impl Ram<'_> {
    fn n<const N: usize>(&self, a: u32) -> [u8; N] {
        let o = crate::place(a);
        self.0.get(o..o + N).map_or([0; N], |v| v.try_into().unwrap())
    }
    pub(crate) fn u8(&self, a: u32) -> u8 { self.n::<1>(a)[0] }
    pub(crate) fn u16(&self, a: u32) -> u16 { u16::from_le_bytes(self.n(a)) }
    pub(crate) fn s16(&self, a: u32) -> i32 { i16::from_le_bytes(self.n(a)) as i32 }
    pub(crate) fn u32(&self, a: u32) -> u32 { u32::from_le_bytes(self.n(a)) }
    pub(crate) fn u64(&self, a: u32) -> u64 { u64::from_le_bytes(self.n(a)) }
    pub(crate) fn f32(&self, a: u32) -> f32 { f32::from_le_bytes(self.n(a)) }
    pub(crate) fn matrix(&self, a: u32) -> M4 { std::array::from_fn(|i| std::array::from_fn(|j| self.f32(a + 16 * i as u32 + 4 * j as u32))) }
}

/// Last draw of a particle that the game puts back at the start of its loop or deletes right after drawing it:
/// at the end of the frame, the memory no longer shows it.
pub struct Last { object: u32, delete_value: bool, sprites: Vec<Sprite>, ranks_value: Vec<i32> }

/// Game side: shape (`op_shape_draw`) or mesh (`op1_md_draw`) that a map particle has just drawn through one of
/// the functions that `read_object` does not re-read (see `sorts::map_drawing`).
pub fn direct_drawing(ram: &[u8], call: crate::spells::CallSpell) -> Last {
    let (sprites, ranks_value) = crate::spells::read_ranks(ram, &[call], &mut Vec::new());
    Last { object: 0, delete_value: true, sprites, ranks_value }
}

/// g_pppFpDispFlag: 0 = the game cuts all the field effects.
const SHOWN_EFFECTS: u32 = 0x0037_08b8;
/// g_pppCameraMatrix: camera of the field effects, copied by the game before it goes through them.
const EFFECTS_VIEW: u32 = 0x006a_3970;

/// Cylinder (radius, half-height) around an emitter outside the frame or farther than `reach_value` (negative: always visible).
/// Same test as the game (pppCheckViewCylinder); in projection, the frame runs from -0.5 to 0.5.
pub fn outside_view(view_value: &M4, pos: [f32; 4], reach_value: f32, radius_value: f32, height_value: f32) -> bool {
    if reach_value < 0.0 { return false; }
    let [x, y, z]: [f32; 3] = std::array::from_fn(|j| (0..4).map(|i| view_value[i][j] * pos[i]).sum());
    if reach_value < z || z + radius_value <= 0.0 { return true; }
    let inv = 1.0 / (z + radius_value);
    let tighten = crate::tighten();
    let (x, y, dx, dy) = (x * inv * tighten, y * inv, radius_value * inv * tighten, height_value * inv);
    // All the corners on the same side of an edge.
    x + dx < -0.5 || x - dx >= 0.5 || y + dy < -0.5 || y - dy >= 0.5
}

/// State common to the particles of a field emitter; `None`: nothing to draw.
pub(crate) fn visible_emitter(r: &Ram, e: u32) -> Option<[u32; 4]> {
    let emitter_value = EMITTERS + EMITTER_STEP * e;
    let state_value = r.u32(emitter_value) as i32;
    if state_value >= 0 || state_value == FREE || r.u32(ATTACHES + ATTACHMENT_STEP * e) & CACHE != 0 { return None; }
    if r.u32(SHOWN_EFFECTS) == 0 { return None; }
    // Emitter record (0x50 bytes): 0 at +0x44 = subject to the field of view. Out of view, the game neither draws nor advances it.
    let record = r.u32(PDT) + 0x20 + 0x50 * e;
    if r.u16(record + 0x44) == 0 {
        let view_value: M4 = std::array::from_fn(|i| std::array::from_fn(|j| r.f32(EFFECTS_VIEW + 16 * i as u32 + 4 * j as u32)));
        let f = |o: u32| r.f32(emitter_value + o);
        if outside_view(&view_value, [f(0x40), f(0x44), f(0x48), f(0x4c)], f(0x20), f(0x24), f(0x28)) { return None; }
    }
    Some(std::array::from_fn(|c| r.u16(emitter_value + 0x70 + 2 * c as u32) as u32))
}

/// Game side, at the entry of `pppPObjectCon2` or `pppDeletePObject(object)` called by the advance of an emitter (`return_value` = $ra).
pub fn last_drawing(ram: &[u8], object: u32, return_value: u32, delete_value: bool) -> Option<Last> {
    // pppRunPartStd and pppRunPartFpObjects: elsewhere, the particle is born or disappears without having been drawn.
    if !(0x0026_7ac8..0x0026_7f10).contains(&return_value) && !(0x0026_8080..0x0026_84f8).contains(&return_value) { return None; }
    let r = Ram(ram);
    let pdt = r.u32(PDT);
    let place = (r.u32(PPV_MNG) & 0x01ff_ffff).checked_sub(EMITTERS & 0x01ff_ffff)?;
    let e = place / EMITTER_STEP;
    if pdt == 0 || place % EMITTER_STEP != 0 || e >= (r.u16(pdt + 4) as u32).min(EMITTERS_MAX) { return None; }
    let mul = visible_emitter(&r, e)?;
    let (mut sprites, mut ranks_value) = (Vec::new(), Vec::new());
    read_object(&r, pdt, e, object, mul, &mut sprites, &mut ranks_value);
    // Empty and put back at the start: the object is still signalled, its new state is not that of this frame.
    if delete_value && sprites.is_empty() { return None; }
    ranks_value.resize(sprites.len(), 0);
    Some(Last { object, delete_value, sprites, ranks_value })
}
/// ppvMng: emitter that the game advances.
const PPV_MNG: u32 = 0x006a3920;

/// Living sprites of the field emitters, in emitter order.
pub fn read_sprites(ram: &[u8]) -> Vec<Sprite> { read_sprites_with(ram, &[]) }

/// Same, with the last draws of the particles put back at the start or deleted during the frame.
pub fn read_sprites_with(ram: &[u8], last_value: &[Last]) -> Vec<Sprite> {
    let r = Ram(ram);
    let mut output = Vec::new();
    let mut ranks_value: Vec<i32> = Vec::new();
    let pdt = r.u32(PDT);
    if pdt == 0 { return output; }
    let mut seen_value = 0;
    for e in 0..(r.u16(pdt + 4) as u32).min(EMITTERS_MAX) {
        let Some(mul) = visible_emitter(&r, e) else { continue };
        let mut object = r.u32(EMITTERS + EMITTER_STEP * e + 0x30);
        while object != 0 && seen_value < OBJECTS_MAX {
            seen_value += 1;
            if !last_value.iter().any(|d| d.object == object && !d.delete_value) { read_object(&r, pdt, e, object, mul, &mut output, &mut ranks_value); }
            object = r.u32(object);
        }
    }
    ranks_value.resize(output.len(), 0);
    for d in last_value { output.extend_from_slice(&d.sprites); ranks_value.extend_from_slice(&d.ranks_value); }
    let mut order: Vec<usize> = (0..output.len()).collect();
    order.sort_by_key(|&i| ranks_value[i]);
    order.into_iter().map(|i| output[i]).collect()
}

/// T6_PrDef.skipAfterFrame: the particle lives (it gives birth to others) but its `afterFrame` draws are skipped.
pub(crate) fn without_drawing(r: &Ram, def: u32) -> bool { r.u32(def + 0xc) & 1 != 0 }

/// Draws of a particle of a field emitter.
fn read_object(r: &Ram, pdt: u32, e: u32, object: u32, mul: [u32; 4], output: &mut Vec<Sprite>, ranks_value: &mut Vec<i32>) {
    let emitter_value = EMITTERS + EMITTER_STEP * e;
    let table = r.u32(TABLE_SPRITES);
    let class = r.u32(object + 8);
    let def = r.u32(class);
    // Identity of what is drawn for each property of the particle (see `Sprite::ident`).
    let source = |k: u32| (k as u64) << 48 | (e as u64) << 32 | object as u64;
    let mut start_data = output.len();
    for k in 0..r.u16(def + 0x26) as u32 {
        identify(&mut output[start_data..], source(k.wrapping_sub(1)));
        start_data = output.len();
        let prop = def + 0x28 + 16 * k;
        let ops = r.u32(prop);
        if ops == 0 { continue; }
        let drawing = r.u32(ops + 4);
        let after = if without_drawing(r, def) { 0 } else { r.u32(ops + 12) };
        if crate::map_effects::is_mesh(after) {
            crate::map_effects::draw_value(r, pdt, e, object, def, k, prop, after, mul, output, ranks_value);
            continue;
        }
        let sprite = drawing == DRAWING_SPRITE || drawing == DRAWING_SPRITE_X;
        let model = after == MODEL_LOOP || after == MODEL_SEA || after == FIXED_MODEL;
        if !sprite && !model && after != RAIN && after != FILTER_SCREEN && after != FIELD && after != FIELD_CAMERA && after != TRAIL_GRADIENT && after != RIBBON { continue; }
        // Current event of the property; offsets of its work area.
        let key_value = r.u32(object.wrapping_add(r.u32(def + 0x20)) + 4 * k);
        if after == RAIN {
            let offsets = r.u32(prop + 12);
            let c: [u32; 4] = std::array::from_fn(|i| ((r.s16(object + OBJ_WORK + r.u32(offsets) + 2 * i as u32) as i32 * mul[i] as i32) >> 19).clamp(0, 255) as u32);
            rain(r, object + OBJ_WORK + r.u32(offsets + 4), c, e as u16, output);
            ranks_value.resize(output.len(), RANK_IMMEDIATE);
            continue;
        }
        if after == FILTER_SCREEN {
            // U4WrapKey: tbp0, cbp, w, h, drawn size, dx, dy, ALPHA. Zone 0: colour; zone 1: scrolling.
            let offsets = r.u32(prop + 12);
            let color_value = object + OBJ_WORK + r.u32(offsets);
            let pos = object + OBJ_WORK + r.u32(offsets + 4);
            // Zone not yet initialised by the game: nothing to show.
            if r.u32(pos) == 0 { continue; }
            let c: [u32; 4] = std::array::from_fn(|i| (r.u16(color_value + 2 * i as u32) as u32 * mul[i]) >> 19 & 0xff);
            let veil = filter_screen(std::array::from_fn(|i| r.u32(key_value + 4 * i as u32)), [r.u32(pos + 4), r.u32(pos + 8)], c, r.u8(key_value + 36), e as u16);
            if let Some(v) = veil {
                // Drawn by op_func_final_set: after the whole sort table.
                ranks_value.resize(output.len(), 0);
                output.push(v);
                ranks_value.push(i32::MAX);
            }
            continue;
        }
        let resource = r.u32(key_value + 4);
        if resource >= 0xffff { continue; }
        let anim = r.u32(table + 4 * resource);
        let offsets = r.u32(prop + 12);
        let work_value = object + OBJ_WORK + r.u32(offsets);
        let tint = object + OBJ_WORK + r.u32(offsets + 4);
        if model {
            // Colour in zone 0, scrolling in zone 2; `resource` designates a T6_LtRes (0x20 bytes).
            let mesh = r.u32(r.u32(TABLE_SPRITES - 4) + 0x20 * resource + 0x1c);
            let c: [u32; 4] = std::array::from_fn(|i| (r.u16(work_value + 2 * i as u32) as u32 * mul[i]) >> 19 & 0xff);
            if after == FIXED_MODEL {
                // ParticleModelOptions.flags: bit 2, or bit 1 on a model without flag 1, forces alpha blending.
                let options = r.u8(key_value + 8);
                let force = options & 4 != 0 || (options & 2 != 0 && r.u32(mesh) & 1 == 0);
                if c[3] != 0 {
                    // Bit 2: op_md_draw_zbuf, another path. Otherwise op1_md_draw: flag 0x10 without flag 2 of the
                    // model (back faces culled), 0x2000 (view matrix): faces clipped and not rejected.
                    let ordinary = options & 4 == 0;
                    let without_dos = ordinary && r.u32(mesh) & 2 == 0;
                    let slice_value = ordinary && r.u8(key_value + 10) != 0;
                    // options.useExtraWork: corrected depth (pppKeZCrct), in zone 2.
                    let matrix_z = (!slice_value && r.u8(key_value + 12) != 0).then(|| r.matrix(object + OBJ_WORK + r.u32(offsets + 8)));
                    let skin_value = Skin { blend_value: if force { 0x44 } else { 0xff }, tint: c, scroll: [0.0; 2], anime: None, points: 0, without_dos, double: None, matrix_z, slice_value };
                    let matrix = r.matrix(object + OBJ_MATRIX);
                    let before_value = output.len();
                    packet_model(r, r, &matrix, mesh, &skin_value, e as u16, output);
                    if !slice_value { scramble(r, &mut output[before_value..], r.u8(key_value + 9) != 0, r.u8(key_value + 11) != 0, true); }
                    // Flags 4 (immediate) or 0x2000 (view matrix): outside the sort table.
                    range_faces(Sorting::choose(options & 6 != 0 || r.u8(key_value + 10) != 0, options & 1 != 0, skin_value.matrix_z.as_ref().unwrap_or(&matrix)), ordinary && r.u32(mesh) & 1 == 0, output, ranks_value);
                }
                continue;
            }
            let scroll = object + OBJ_WORK + r.u32(offsets + 8);
            // ParticleScrollKey / YanagiWaveKey: blend requested; YanagiWaveWork / ParticleScrollWork: u, v.
            let (blend_value, u, v) = if after == MODEL_SEA { (r.u8(key_value + 82), 80, 92) } else { (r.u8(key_value + 32), 4, 16) };
            // YanagiWaveKey: rank of the animated texture and interval (0 = fixed); ParticleTextureCursor: image, count.
            let anime = (after == MODEL_SEA && r.u8(key_value + 81) != 0)
                .then(|| (r.u8(key_value + 80), r.u8(scroll + 117) % r.u8(scroll + 118).max(1)));
            if c[3] != 0 {
                // pppDrawMdlLoopDraw: the view matrix (key + 37) goes through the path that clips faces and removes
                // back-face rejection. pppDrawMdlSeaDraw: same (key + 85), back-face rejection requested by key + 84.
                let sea = after == MODEL_SEA;
                let slice_value = r.u8(key_value + if sea { 85 } else { 37 }) != 0;
                let without_dos = !slice_value && if sea { r.u8(key_value + 84) != 0 } else { r.u32(mesh) & 2 == 0 };
                let write_z = if sea { r.u8(key_value + 87) != 0 } else { r.u32(mesh) & 1 == 0 };
                let skin_value = Skin { blend_value, tint: c, scroll: [r.f32(scroll + u), r.f32(scroll + v)], anime, points: 0, without_dos, double: None, matrix_z: None, slice_value };
                let matrix = r.matrix(object + OBJ_MATRIX);
                let before_value = output.len();
                packet_model(r, r, &matrix, mesh, &skin_value, e as u16, output);
                if !slice_value { scramble(r, &mut output[before_value..], r.u8(key_value + if sea { 86 } else { 35 }) != 0, !sea && r.u8(key_value + 36) != 0, true); }
                range_faces(Sorting::choose(sea || r.u8(key_value + 34) & 2 != 0 || slice_value, r.u8(key_value + 34) & 1 != 0, &matrix), write_z, output, ranks_value);
            }
        } else if sprite {
            // MMI_MUL_COLOR: emitter colour 8.7 x multiplier 4.12.
            let c: [u32; 4] = std::array::from_fn(|i| (r.u16(tint + 2 * i as u32) as u32 * mul[i]) >> 19 & 0xff);
            if c[3] == 0 { continue; }
            let image = (r.u16(work_value + 2) as i32).min(r.s16(anim + 6).max(1) - 1) as u32;
            let packet = anim.wrapping_add(r.s16(anim + 0x10 + 8 * image) as u32);
            // pppDrawShapeX: depth taken from the matrix of zone 3 when the key asks for it.
            let mz = (drawing == DRAWING_SPRITE_X && r.u8(key_value + 0xe) != 0).then(|| r.matrix(object + OBJ_WORK + r.u32(offsets + 12)));
            let before_value = output.len();
            packet_sprites_z(r, &r.matrix(object + OBJ_MATRIX), mz.as_ref(), packet, c, e as u16, output);
            if drawing == DRAWING_SPRITE_X { scramble(r, &mut output[before_value..], r.u8(key_value + 0xc) != 0, r.u8(key_value + 0xd) != 0, false); }
            range_packet(output, ranks_value);
        } else if after == FIELD || after == FIELD_CAMERA {
            // Colours by age in the work area, position of the source in zone 2.
            if let Some(world) = world(r, pdt, e) {
                let source = object + OBJ_WORK + r.u32(offsets + 8);
                // pppDrawShapeFieldCameraDraw: same rendering; PtEmitterB.draw and the colours of T6_PSysB come earlier.
                let places = if after == FIELD { (0xc0, 0x50) } else { (0xb0, 0x4c) };
                let before_value = output.len();
                field(r, &world, places, key_value, anim, work_value, source, mul, e as u16, output, ranks_value);
                // ParticleDrawKey.flag800, flag400.
                scramble(r, &mut output[before_value..], r.u8(key_value + places.0 + 2) != 0, r.u8(key_value + places.0 + 3) != 0, false);
            }
        } else if let Some(world_screen) = world_screen(r, pdt, e) {
            let t = Trail { r, object, emitter_value, key_value, anim, work_value, fade: r.s16(tint + 6) as f32 / 16384.0, mul, world_screen };
            if after == RIBBON { t.ribbon(e as u16, output, ranks_value) } else { t.gradient(e as u16, output, ranks_value) }
        }
    }
    identify(&mut output[start_data..], source(r.u16(def + 0x26) as u32 - (r.u16(def + 0x26) != 0) as u32));
}

/// pppDrawRainLines. `zone` = YanagiFieldWork: key (number of drops at +8), drops {position, speed, streak} of 48 bytes.
fn rain(r: &Ram, zone: u32, c: [u32; 4], emitter_value: u16, output: &mut Vec<Sprite>) {
    let (key_value, drops) = (r.u32(zone), r.u32(zone + 4));
    if key_value == 0 || drops == 0 || c[3] == 0 { return; }
    let m = product(&r.matrix(CAMERA), &r.matrix(SCREEN_GAME));
    let (full_data, empty_value) = (c.map(|v| v as u8), [c[0] as u8, c[1] as u8, c[2] as u8, 0]);
    for k in 0..r.u32(key_value + 8).min(DROPS_MAX) {
        let g = drops + 48 * k;
        let p: [f32; 3] = std::array::from_fn(|i| r.f32(g + 4 * i as u32));
        let q: [f32; 3] = std::array::from_fn(|i| p[i] + r.f32(g + 32 + 4 * i as u32));
        let [a, b] = [p, q].map(|v| -> Homogeneous { std::array::from_fn(|j| v[0] * m[0][j] + v[1] * m[1][j] + v[2] * m[2][j] + m[3][j]) });
        // The game drops the drops of which one end is not in front of the camera.
        if a[3] <= 0.0 || b[3] <= 0.0 { continue; }
        let layer_value = (a[0] / a[3] - b[0] / b[3]).abs() > (a[1] / a[3] - b[1] / b[3]).abs();
        let wide_value = |h: Homogeneous, d: f32| if layer_value { [h[0], h[1] + d * h[3], h[2], h[3]] } else { [h[0] + d * h[3], h[1], h[2], h[3]] };
        output.push(Sprite { corners: [wide_value(a, -0.5), wide_value(a, 0.5), wide_value(b, -0.5), wide_value(b, 0.5)], uv: [[0.5; 2]; 4], colors: [full_data, full_data, empty_value, empty_value],
            repeat: false, tex0: crate::module_particles::TEX0_POINT, anime: None, blend_value: 0x44, emitter_value, without_z: false, write_z: false, ident: 0, mist: Default::default() });
    }
}

/// `pppDrawFilterPacket`: centred 512 x 416 sprite, repeated PSMT8 texture, without depth test.
/// `key_value` = the first nine words of `U4WrapKey`, `pos` in 1/256 of a texel.
fn filter_screen(key_value: [u32; 9], pos: [u32; 2], c: [u32; 4], blend_value: u8, emitter_value: u16) -> Option<Sprite> {
    let [_, tbp0, cbp, w, h, drawing_w, drawing_h, ..] = key_value;
    if c[3] == 0 || w == 0 || h == 0 || w > 1024 || h > 1024 { return None; }
    let (tw, th) = (w.next_power_of_two().trailing_zeros(), h.next_power_of_two().trailing_zeros());
    let tex0 = (tbp0 & 0x3fff) as u64 | (w.div_ceil(64) as u64) << 14 | 0x13 << 20 | (tw as u64) << 26 | (th as u64) << 30 | 1 << 34 | ((cbp & 0x3fff) as u64) << 37 | 1 << 61;
    // GS UVs in 1/16 of a texel: position >> 4, then the drawn size.
    let (u0, v0) = ((pos[0] >> 4) as f32 / 16.0, (pos[1] >> 4) as f32 / 16.0);
    let (lw, lh) = ((1u32 << tw) as f32, (1u32 << th) as f32);
    let (u0, u1, v0, v1) = (u0 / lw, (u0 + drawing_w as f32) / lw, v0 / lh, (v0 + drawing_h as f32) / lh);
    // XYZ2 in 1/16 of a pixel: (0x6ff8, 0x72f8) - (0x8ff8, 0x8cf8).
    let (x0, y0, x1, y1) = (1791.5, 1839.5, 2303.5, 2255.5);
    Some(Sprite { corners: [[x0, y0, 0.0, 1.0], [x1, y0, 0.0, 1.0], [x0, y1, 0.0, 1.0], [x1, y1, 0.0, 1.0]], uv: [[u0, v0], [u1, v0], [u0, v1], [u1, v1]],
        colors: [c.map(|v| v as u8); 4], repeat: true, tex0, anime: None, blend_value, emitter_value, without_z: true, write_z: false, ident: 0, mist: Default::default() })
}

/// The game's sort table: depth ranks start at cell 28; cell = z / 768, capped at 0xfff.
const RANK_DEPTH: i32 = 28;
const DEPTH_STEP: f32 = 768.0;
/// Immediate draw: before everything that is sorted.
pub(crate) const RANK_IMMEDIATE: i32 = -1;

/// Cell of the game's sort table (from back to front) for projected points.
pub(crate) fn rank_depth(points: &[Homogeneous]) -> i32 {
    let z = points.iter().map(|c| c[2] / c[3]).sum::<f32>() / points.len() as f32;
    RANK_DEPTH + ((z / DEPTH_STEP) as i32).clamp(0, 0xfff)
}
/// A sprite packet carries a single rank: that of its last vertex.
fn range_packet(output: &[Sprite], ranks_value: &mut Vec<i32>) {
    if output.len() > ranks_value.len() { ranks_value.resize(output.len(), rank_depth(&output[output.len() - 1].corners[3..])); }
}
/// Place of a mesh in the sort table (`op1_md_draw`).
#[derive(Clone, Copy)]
pub(crate) enum Sorting {
    /// Flag 4 or 0x2000: sent straight away.
    Immediate,
    /// Flag 0x80 (`op_md_prim_ot`): each face has its own rank.
    PerFace,
    /// Otherwise (`op_md_one8`): a single rank, the depth of the model's origin.
    Integer(i32),
}
impl Sorting {
    /// `depth_value`: matrix the depth comes from (the second of the request if it exists).
    pub(crate) fn choose(immediate: bool, per_face: bool, depth_value: &M4) -> Sorting {
        if immediate { Sorting::Immediate } else if per_face { Sorting::PerFace } else { Sorting::Integer(rank_depth(&depth_value[3..])) }
    }
}
/// `write_z`: flag 8 of the request (model without bit 1). Face-by-face sorting never writes the depth.
pub(crate) fn range_faces(sorting: Sorting, write_z: bool, output: &mut [Sprite], ranks_value: &mut Vec<i32>) {
    if write_z && !matches!(sorting, Sorting::PerFace) { for s in &mut output[ranks_value.len()..] { s.write_z = true; } }
    ranks_value.extend(output[ranks_value.len()..].iter().map(|s| match sorting { Sorting::Immediate => RANK_IMMEDIATE, Sorting::PerFace => rank_depth(&s.corners), Sorting::Integer(r) => r }));
}

pub(crate) type M4 = [[f32; 4]; 4];
pub(crate) fn product(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

/// Emitter -> screen (row vector): world, camera, screen.
fn world_screen(r: &Ram, pdt: u32, e: u32) -> Option<M4> {
    Some(product(&world_view(r, pdt, e)?, &r.matrix(SCREEN_GAME)))
}

/// g_pppWorldViewMatrix (pppFpSetDrawMatrix), according to FpPdtEntry.kind: 1 = axes kept in the view frame, only the
/// position goes through the camera; 2 = view of the foliage (g_pppFpWoodMatrix); otherwise the camera.
fn world_view(r: &Ram, pdt: u32, e: u32) -> Option<M4> {
    let world = world(r, pdt, e)?;
    let camera = r.matrix(CAMERA);
    Some(match r.u8(pdt + 0x20 + 0x50 * e + 0x4a) {
        1 => {
            let mut m = world;
            m[3] = std::array::from_fn(|c| (0..4).map(|j| world[3][j] * camera[j][c]).sum());
            m
        }
        2 => product(&world, &r.matrix(FOLIAGE_VIEW)),
        _ => product(&world, &camera),
    })
}

/// Emitter -> world (g_pppWorldMatrix), pppFpLoopMatrix: pose of the emitter, then its attachment matrix and that of the bone
/// or followed object. Always `Some`: the option stays for the callers.
pub(crate) fn world(r: &Ram, pdt: u32, e: u32) -> Option<M4> {
    let attachment = ATTACHES + ATTACHMENT_STEP * e;
    let flags_value = r.u32(attachment);
    if flags_value & ATTACHMENT_TRACKING != 0 {
        let mut tracking = target_value(r, flags_value, r.u32(attachment + 4), r.u32(attachment + 8));
        if flags_value & 0x20 != 0 {
            for l in &mut tracking[..3] {
                let n = l[..3].iter().map(|v| v * v).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
                for v in &mut l[..3] { *v /= n; }
            }
        }
        let locale = r.matrix(attachment + 0x10);
        // 0x40: the pose does not intervene; the game gives back the scale of the result.
        let locale = if flags_value & 0x40 != 0 { locale } else {
            let mut pose = pose(r, pdt, e);
            pose[3] = [0.0, 0.0, 0.0, 1.0];
            product(&pose, &locale)
        };
        Some(product(&locale, &tracking))
    } else if flags_value & ATTACHMENT_MATRIX != 0 {
        Some(r.matrix(attachment + 0x10))
    } else {
        Some(pose(r, pdt, e))
    }
}

/// Matrix followed by an attached emitter: bone of a character (1), scenery group (2) or scenery object (8).
fn target_value(r: &Ram, flags_value: u32, target_value: u32, os: u32) -> M4 {
    let mut unit = [[0.0; 4]; 4];
    for (i, l) in unit.iter_mut().enumerate() { l[i] = 1.0; }
    if target_value == 0 { return unit; }
    if flags_value & 1 != 0 {
        // Ch_ElemGetMatrix: ChrSlot.baseMatrix then the character's root; the axes are rescaled x 1000.
        let mut m = product(&r.matrix(r.u32(target_value + 0x320).wrapping_add(0x140u32.wrapping_mul(os)) + 0x90), &r.matrix(target_value + 0x1f0));
        for l in &mut m[..3] { for v in &mut l[..3] { *v *= 1000.0; } }
        return m;
    }
    let count_data = r.u32(OBJECTS_SCENERY - 0x18).min(4096);
    let rank = if flags_value & 2 != 0 { (0..count_data).find(|&i| r.u16(OBJECTS_SCENERY + 0x74 + 0xc0 * i) as u32 == target_value) }
        else if flags_value & 8 != 0 { Some(target_value).filter(|&i| i < count_data) } else { None };
    rank.map_or(unit, |i| r.matrix(OBJECTS_SCENERY + 0xc0 * i))
}

/// pppFpSetRotMatrix: scale, rotation (65536 = one turn), position of the emitter.
fn pose(r: &Ram, pdt: u32, e: u32) -> M4 {
    let s = EMITTERS + EMITTER_STEP * e;
    let rotation = |axis_value: usize| -> M4 {
        let (sin, cos) = (r.u32(s + 0x50 + 4 * axis_value as u32) as i32 as f32 * std::f32::consts::TAU / 65536.0).sin_cos();
        let mut m = [[0.0; 4]; 4];
        for (i, l) in m.iter_mut().enumerate() { l[i] = 1.0; }
        let (a, b) = [(1, 2), (2, 0), (0, 1)][axis_value];
        m[a][a] = cos; m[b][b] = cos; m[a][b] = sin; m[b][a] = -sin;
        m
    };
    // FpPdtEntry.rotationOrder : XYZ, XZY, YXZ, YZX, ZXY, ZYX.
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let order = ORDERS[(r.u8(pdt + 0x20 + 0x50 * e + 0x4b) as usize).min(6) % 6];
    let mut m = product(&product(&rotation(order[0]), &rotation(order[1])), &rotation(order[2]));
    for i in 0..3 {
        let k = r.f32(s + 0x60 + 4 * i as u32);
        for v in &mut m[i][..3] { *v *= k; }
        m[3][i] = r.f32(s + 0x40 + 4 * i as u32);
    }
    m
}

/// Inverse of a vector base (rotation x scale) brought back to a rotation: transposed, without translation.
fn rotation_inverse(m: &M4) -> M4 {
    let mut t = [[0.0; 4]; 4];
    t[3][3] = 1.0;
    for i in 0..3 {
        let n = m[i][..3].iter().map(|v| v * v).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
        for j in 0..3 { t[j][i] = m[i][j] / n; }
    }
    t
}

/// pppDrawShapeFieldRender: each living particle is a sprite facing the camera. `key_value` = PtEmitter (count at +8),
/// `field` = T6_PSysW (particles +0x40, colours by age +0x50), `source` = common offset of the positions.
#[allow(clippy::too_many_arguments)]
fn field(r: &Ram, world: &M4, (drawing, table): (u32, u32), key_value: u32, anim: u32, field: u32, source: u32, mul: [u32; 4], e: u16, output: &mut Vec<Sprite>, ranks_value: &mut Vec<i32>) {
    let (particles, colors, ages) = (r.u32(field + 0x40), r.u32(field + table), r.u32(field + table + 4));
    if particles == 0 || colors == 0 { return; }
    let camera = r.matrix(CAMERA);
    let face = product(&rotation_inverse(&camera), &rotation_inverse(world));
    let screen = product(&product(world, &camera), &r.matrix(SCREEN_GAME));
    let images = r.s16(anim + 6).max(1) as u32;
    // PtEmitter.draw (+0xC0, +0xB0 for PtEmitterB): second matrix (+4), then translation (+0x10), scale (+0x20, zero = 1) and mode (+0x30).
    let local = (r.u8(key_value + drawing + 4) != 0).then(|| {
        let ech: [f32; 3] = std::array::from_fn(|i| r.f32(key_value + drawing + 0x20 + 4 * i as u32));
        let ech = if ech == [0.0; 3] { [1.0; 3] } else { ech };
        let mut l: M4 = [[0.0; 4]; 4];
        for j in 0..3 { l[j][j] = ech[j]; l[3][j] = r.f32(key_value + drawing + 0x10 + 4 * j as u32); }
        l[3][3] = 1.0;
        (r.u8(key_value + drawing + 0x30), l)
    });
    for i in 0..r.u32(key_value + 8).min(OBJECTS_MAX as u32) {
        let p = particles + PARTICLE_STEP * i;
        let age = r.u32(p + 8);
        if r.u32(p) & 1 == 0 || age >= ages { continue; }
        let tint: [u32; 4] = std::array::from_fn(|c| (r.u16(colors + 8 * age + 2 * c as u32) as u32 * mul[c]) >> 19 & 0xff);
        if tint[3] == 0 { continue; }
        // Scale, own rotation, orientation towards the camera, position in the emitter frame, screen.
        let mut m = r.matrix(p + 0x60);
        for (l, line_value) in m.iter_mut().take(3).enumerate() {
            let k = r.f32(p + 0x30 + 4 * l as u32);
            for v in line_value { *v *= k; }
        }
        m = product(&m, &face);
        let turned = m;
        for j in 0..3 { m[3][j] += r.f32(p + 0x10 + 4 * j as u32) + r.f32(source + 4 * j as u32); }
        let packet = anim.wrapping_add(r.s16(anim + 0x10 + 8 * (r.u16(p + 6) as u32).min(images - 1)) as u32);
        // Depth separately (ParticleDrawKey): the local transformation is inserted into the sprite, in the view or in the world.
        let mz = local.as_ref().map(|(mode, l)| match mode {
            0 => { let mut z = product(&turned, l); for j in 0..3 { z[3][j] += m[3][j] - turned[3][j]; } product(&z, &screen) }
            1 => product(&product(&product(&product(&m, world), &camera), l), &r.matrix(SCREEN_GAME)),
            _ => product(&product(&product(&product(&m, world), l), &camera), &r.matrix(SCREEN_GAME)),
        });
        let start_data = output.len();
        packet_sprites_z(r, &product(&m, &screen), mz.as_ref(), packet, tint, e, output);
        identify(&mut output[start_data..], 1 << 62 | (e as u64) << 32 | p as u64);
        range_packet(output, ranks_value);
    }
}

struct Trail<'a> {
    r: &'a Ram<'a>,
    object: u32,
    emitter_value: u32,
    key_value: u32,
    anim: u32,
    work_value: u32,
    /// Particle alpha (16384 = 1.0).
    fade: f32,
    mul: [u32; 4],
    world_screen: M4,
}

impl Trail<'_> {
    /// Axes of the sprite of a copy, at scale `k`: base of the particle x scale of the emitter, then screen.
    fn axes(&self, k: f32) -> [[f32; 4]; 2] {
        let screen = self.r.matrix(SCREEN_GAME);
        std::array::from_fn(|i| {
            let ech = self.r.f32(self.emitter_value + 0x60 + 4 * i as u32) * k;
            let v: [f32; 3] = std::array::from_fn(|j| self.r.f32(self.object + OBJ_BASE + 16 * i as u32 + 4 * j as u32) * ech);
            std::array::from_fn(|c| (0..3).map(|j| v[j] * screen[j][c]).sum())
        })
    }

    fn matrix(&self, axes: [[f32; 4]; 2], p: [f32; 3]) -> M4 {
        let o = std::array::from_fn(|c| (0..3).map(|j| p[j] * self.world_screen[j][c]).sum::<f32>() + self.world_screen[3][c]);
        [axes[0], axes[1], [0.0; 4], o]
    }

    /// Walk along the ring of `count_value` points: calls `copy(rank, position, scale_value, fraction of fade)`.
    #[allow(clippy::too_many_arguments)]
    fn traversal(&self, points: u32, count_value: u32, current: u32, copies: i32, ech: (f32, f32), mut space: f32, first_data: bool,
                mut copy: impl FnMut([f32; 3], f32, f32)) {
        let point = |i: u32| -> [f32; 3] { std::array::from_fn(|j| self.r.f32(points + 16 * i + 4 * j as u32)) };
        let gap = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|j| b[j] - a[j]) };
        let norm = |d: [f32; 3]| d.iter().map(|v| v * v).sum::<f32>().sqrt();
        if count_value < 2 || current >= count_value || copies < 1 || copies > 256 { return; }
        let last_data = count_value - 1;
        let step = (copies - 1).max(1) as f32;
        let (mut t, dt) = (ech.0, (ech.0 - ech.1) / step);
        let dpas = space * (dt / t);
        let mut n = if space == 0.0 { -1 } else { copies - 1 };
        let (mut i, start_data) = (if current == last_data { 0 } else { current + 1 }, current);
        let mut here_value = point(current);
        let (mut before_value, mut after) = (here_value, point(i));
        let mut delta = gap(before_value, after);
        let mut total_value = norm(delta);
        let mut segment = total_value;
        let mut rest = space;
        let mut rank = 0;
        let mut draw_data = first_data;
        loop {
            if draw_data { copy(here_value, t, rank as f32 / step); }
            draw_data = true;
            if n == 0 { break; }
            rank += 1;
            space -= dpas;
            t -= dt;
            if space <= 0.0 { break; }
            loop {
                if space <= total_value {
                    let f = rest / segment;
                    here_value = std::array::from_fn(|j| before_value[j] + delta[j] * f);
                    rest += space;
                    total_value -= space;
                    break;
                }
                i = if i == last_data { 0 } else { i + 1 };
                if i == start_data { return; }
                before_value = after;
                after = point(i);
                delta = gap(before_value, after);
                rest -= segment;
                segment = norm(delta);
                total_value += segment;
            }
            n -= 1;
        }
    }

    /// Colour of a copy: interpolation from `start_data` to `end_value`, alpha multiplied by the particle's fade.
    /// As the game does (vftoi0 then `sb`): truncation then low-weight byte, without clamping.
    fn color_value(&self, start_data: [f32; 4], end_value: [f32; 4], f: f32) -> [u32; 4] {
        std::array::from_fn(|c| {
            let v = (start_data[c] + (end_value[c] - start_data[c]) * f) * if c == 3 { self.fade } else { 1.0 };
            v as i32 as u32 & 0xff
        })
    }

    /// KeShpTrailGrad_Draw : ParticleGradientKey + ParticleTrail.
    fn gradient(&self, e: u16, output: &mut Vec<Sprite>, ranks_value: &mut Vec<i32>) {
        let (r, k, w) = (self.r, self.key_value, self.work_value);
        let tint = |o: u32| -> [f32; 4] { std::array::from_fn(|c| (r.u8(k + o + c as u32) as u32 * self.mul[c] >> 12) as f32) };
        let (start_data, end_value) = (tint(0x14), tint(0x18));
        let image = (r.u16(w + 4) as i32).min(r.s16(self.anim + 6).max(1) - 1) as u32;
        let packet = self.anim.wrapping_add(r.s16(self.anim + 0x10 + 8 * image) as u32);
        self.traversal(w + 16, r.u8(w) as u32, r.u8(w + 1) as u32, r.u16(k + 0x20) as i32, (r.f32(k + 0xc), r.f32(k + 0x10)),
            r.f32(k + 0x1c), r.u8(k + 0x22) != 0, |p, t, f| {
                packet_sprites_z(r, &self.matrix(self.axes(t), p), None, packet, self.color_value(start_data, end_value, f), e, output);
                range_packet(output, ranks_value);
            });
    }

    /// KeShpRibbon_Draw: TailKey + TailWork (start/end colours 8.7, 28 points, seed per ribbon).
    fn ribbon(&self, e: u16, output: &mut Vec<Sprite>, ranks_value: &mut Vec<i32>) {
        let (r, k, w) = (self.r, self.key_value, self.work_value);
        let tint = |o: u32| -> [f32; 4] { std::array::from_fn(|c| r.s16(w + o + 2 * c as u32) as f32 * self.mul[c] as f32 / 524_288.0) };
        let (start_data, end_value) = (tint(0), tint(8));
        let (time_value, mut seed_value) = (r.u32(w + 0x1f0), r.u16(w + 0x1f6) as u32);
        let duration = r.s16(self.anim + 0x12).max(1) as u32;
        let images = r.s16(self.anim + 6).max(1) as u32;
        let (variation, roll) = (r.f32(k + 0x14), r.u16(k + 0x1e) != 0);
        self.traversal(w + 0x30, POINTS_RIBBON, r.u8(w + 0x1f8) as u32, r.u8(k + 0x1c) as i32, (r.f32(k + 0xc), r.f32(k + 0x10)),
            r.f32(k + 0x18), r.u8(k + 0x1d) != 0, |p, t, f| {
                seed_value = (seed_value * 0x80d + 7) & 0xffff;
                let image = (time_value.wrapping_add(seed_value) / duration) % images;
                let packet = self.anim.wrapping_add(r.s16(self.anim + 0x10 + 8 * image) as u32);
                let mut axes = self.axes(t * (1.0 - seed_value as f32 / 65535.0 * variation));
                if roll {
                    let (sin, cos) = ((seed_value >> 4) as f32 * std::f32::consts::TAU / 4096.0).sin_cos();
                    let [a, b] = axes;
                    axes = [std::array::from_fn(|c| a[c] * cos + b[c] * sin), std::array::from_fn(|c| b[c] * cos - a[c] * sin)];
                }
                packet_sprites_z(r, &self.matrix(axes, p), None, packet, self.color_value(start_data, end_value, f), e, output);
                range_packet(output, ranks_value);
            });
    }
}

/// OpShapePacket: local s16 12.4 vertices, uv 4.12, 8 attribute bytes per primitive. All the shapes, without rejection
/// (planes whose corners are not positions of the game's screen: sphere grid).
pub(crate) fn packet_sprites(r: &Ram, m: &M4, packet: u32, tint: [u32; 4], emitter_value: u16, output: &mut Vec<Sprite>) {
    shapes(r, m, None, None, packet, tint, emitter_value, output)
}

/// As op_shape_draw: a shape that leaves the drawing area (opMdOutside) is removed whole.
/// `mz`: second matrix of the game, from which only the depth comes (effect placed here, tested as if it were there).
pub(crate) fn packet_sprites_z(r: &Ram, m: &M4, mz: Option<&M4>, packet: u32, tint: [u32; 4], emitter_value: u16, output: &mut Vec<Sprite>) {
    shapes(r, m, mz, Some(&bounds_drawing(r)), packet, tint, emitter_value, output)
}

#[allow(clippy::too_many_arguments)]
fn shapes(r: &Ram, m: &M4, mz: Option<&M4>, bounds: Option<&[[f32; 4]; 3]>, packet: u32, tint: [u32; 4], emitter_value: u16, output: &mut Vec<Sprite>) {
    let quad = r.u16(packet) & 8 != 0;
    let count_value = r.s16(packet + 2).clamp(0, 256) as u32;
    let attributes_value = packet.wrapping_add(r.u32(packet + 4));
    let tex0 = r.u64(packet + 0x10);
    let per = |m: &M4, v: u32| -> Homogeneous {
        let (x, y) = (r.s16(v) as f32 / 16.0, r.s16(v + 2) as f32 / 16.0);
        std::array::from_fn(|c| x * m[0][c] + y * m[1][c] + m[3][c])
    };
    let project = |v: u32| depth_of(per(m, v), mz.map(|z| per(z, v)));
    let (step, vertices) = if quad { (24, 4) } else { (16, 2) };
    for q in 0..count_value {
        let v = packet + 0x20 + step * q;
        let a = attributes_value + 8 * q;
        let outside_value = |c: &[Homogeneous; 4]| bounds.is_some_and(|b| outside_drawing(c, b));
        let corners = if quad {
            // As in the game, the last corner keeps the depth of the first matrix: pulled behind the camera by the
            // second, the whole face would otherwise be judged out of frame (machine smoke, module 9555).
            let c: [Homogeneous; 4] = std::array::from_fn(|i| { let corner = v + 4 * i as u32; if i == 3 { per(m, corner) } else { project(corner) } });
            if outside_value(&c) { continue; }
            c
        } else {
            // GS sprite: two projected corners, rectangle aligned on the screen, depth of the second.
            let (p, mut s) = (project(v), project(v + 4));
            // With a second matrix, the depth is that of the first corner.
            if mz.is_some() { s[2] = p[2] / p[3] * s[3]; }
            if outside_value(&[p, s, p, s]) { continue; }
            let corner = |x: f32, y: f32| [x * s[3], y * s[3], s[2], s[3]];
            let (x0, y0, x1, y1) = (p[0] / p[3], p[1] / p[3], s[0] / s[3], s[1] / s[3]);
            [corner(x0, y0), corner(x1, y0), corner(x0, y1), corner(x1, y1)]
        };
        if corners.iter().any(|c| c[3] <= 0.0) { continue; }
        let mut corners = corners;
        if mz.is_some() { clamp_front(&mut corners); }
        let uv = v + 4 * vertices;
        let [u0, v0, du, dv] = std::array::from_fn(|i| r.s16(uv + 2 * i as u32) as f32 / 4096.0);
        // op_shape_draw does not cap the colour and the GS only reads its low 8 bits: above 255, it restarts from zero
        // (purple fireflies of the Macalania forest). The models, for their part, cap it (vmini of op_md_*).
        let color_value: [u8; 4] = std::array::from_fn(|i| (r.u8(a + i as u32) as u32 * tint[i] / 128) as u8);
        // Byte 7 shifts the palette (added to the CBP).
        let tex = tex0.wrapping_add((r.u8(a + 7) as u64) << 37);
        let (u1, v1) = (u0 + du, v0 + dv);
        output.push(Sprite { corners, uv: [[u0, v0], [u1, v0], [u0, v1], [u1, v1]], colors: [color_value; 4], repeat: false, tex0: tex, anime: None, blend_value: r.u8(a + 4), emitter_value, without_z: false, write_z: false, ident: 0, mist: Default::default() });
    }
}

/// Projected point whose depth is that of another projected point.
fn depth_of(p: Homogeneous, z: Option<Homogeneous>) -> Homogeneous {
    match z { Some(z) => [p[0], p[1], z[2] / z[3] * p[3], p[3]], None => p }
}

/// Depth closest to the camera (24 bits).
const Z_FRONT: f32 = 16_777_215.0;
/// Corrected depth that goes beyond the camera (point pulled behind it): the nearest, instead of a clipped face.
fn clamp_front(corners: &mut [Homogeneous; 4]) {
    for c in corners { if !(0.0..=Z_FRONT).contains(&(c[2] / c[3])) { c[2] = Z_FRONT * c[3]; } }
}

/// Vertex colour (4 bytes in `a`) modulated by the particle's colour (128 = 1.0).
fn module_vertex(r: &Ram, a: u32, tint: [u32; 4]) -> [u8; 4] {
    std::array::from_fn(|i| (r.u8(a + i as u32) as u32 * tint[i] / 128).min(255) as u8)
}

/// Look of a mesh: requested blend, particle colour, UV scrolling in texels, animated texture.
pub(crate) struct Skin {
    pub(crate) blend_value: u8,
    pub(crate) tint: [u32; 4],
    pub(crate) scroll: [f32; 2],
    pub(crate) anime: Option<(u8, u8)>,
    /// Replacement vertex table (ScriptWork.pts, meshes deformed by a spell); 0 = the model's own.
    pub(crate) points: u32,
    /// OpMdDrawReq.flags, bit 0x10: the game discards the faces seen from behind.
    pub(crate) without_dos: bool,
    /// Bit 0x400 (request or model): vertices in four floats, depth taken from the second matrix if it exists.
    pub(crate) double: Option<Option<M4>>,
    /// Second matrix of the request (useExtraWork), from which only the depth comes: glow placed in front of its support.
    pub(crate) matrix_z: Option<M4>,
    /// Bit 0x2000 (op_md_path3_clip): a face leaving the drawing area is cut (by the GPU), not rejected.
    pub(crate) slice_value: bool,
}

/// Face seen from behind (opMdBackFace): sign of the area of the triangle of the first three corners, in 1/16 pixel.
fn de_dos(corners: &[Homogeneous; 4]) -> bool {
    // Vertex behind the camera (cut path): the game gives it the screen (0, 0).
    let p = |i: usize| if corners[i][3] > 0.0 { [corners[i][0] / corners[i][3], corners[i][1] / corners[i][3]] } else { [0.0; 2] };
    let (a, b, c) = (p(0), p(1), p(2));
    (((a[0] - b[0]) * (c[1] - b[1]) - (c[0] - b[0]) * (a[1] - b[1])) * 16.0) as i32 >= 0
}

/// The game discards a whole face if a vertex passes behind the camera, if it is off the screen, or if it
/// overflows the outer area (opMdOutside: |x| <= bounds[1].w inside, bounds[2].w at most, z <= bounds[0].w).
pub(crate) fn outside_drawing(corners: &[Homogeneous; 4], bounds: &[[f32; 4]; 3]) -> bool {
    if corners.iter().any(|c| c[3] <= 0.0) { return true; }
    let extent = |k: usize| corners.iter().map(|c| c[k] / c[3] - bounds[0][k]).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let (inside_value, outside) = (bounds[1][3].abs(), bounds[2][3].abs());
    let (z0, z1) = extent(2);
    (0..2).any(|k| { let (a, b) = extent(k); let inside_value = if k == 0 { inside_value / crate::tighten() } else { inside_value }; b < -inside_value || a > inside_value || b > outside || a < -outside })
        || z1 < -bounds[0][3].abs() || z0 > bounds[0][3].abs()
}

/// g_OpClipBounds.bounds, read from the game's memory.
fn bounds_drawing(zone: &Ram) -> [[f32; 4]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| zone.f32(BOUNDS_DRAWING + 16 * i as u32 + 4 * j as u32)))
}

/// OMD mesh (op_md_path3): groups of triangles or quads, textured or not, s16 vertices already deformed in RAM by the game,
/// UV scrolling in texels. `skin_value.blend_value` = 0xff: that of the model.
/// `zone`: memory where the drawing area is read, when `r` is only a copy of a mesh.
pub(crate) fn packet_model(r: &Ram, zone: &Ram, m: &M4, mesh: u32, skin_value: &Skin, emitter_value: u16, output: &mut Vec<Sprite>) {
    let total = r.s16(mesh + 16).clamp(0, 4096);
    let vertices = if skin_value.points != 0 { skin_value.points } else { mesh.wrapping_add(r.u32(mesh + 8)) };
    let blend_value = if skin_value.blend_value == 0xff { r.u8(mesh + 22) } else { skin_value.blend_value };
    let bounds = bounds_drawing(zone);
    let start_data = output.len();
    let project = |v: u32| -> Homogeneous {
        let [x, y, z]: [f32; 3] = if skin_value.double.is_some() { std::array::from_fn(|i| r.f32(vertices + 16 * v + 4 * i as u32)) }
            else { std::array::from_fn(|i| r.s16(vertices + 6 * v + 2 * i as u32) as f32) };
        let per = |m: &M4| -> Homogeneous { std::array::from_fn(|c| x * m[0][c] + y * m[1][c] + z * m[2][c] + m[3][c]) };
        depth_of(per(m), skin_value.double.as_ref().and_then(|z| z.as_ref()).or(skin_value.matrix_z.as_ref()).map(per))
    };
    let mut group = mesh.wrapping_add(r.u32(mesh + 4));
    let mut facts = 0;
    while facts < total {
        let n = r.s16(group + 2);
        let Some(&(bytes_value, count_data, texture)) = FACES_OMD.get(r.u8(group + 1) as usize) else { break };
        if n <= 0 { break; }
        let tex0 = if texture { r.u64(group + 8) } else { crate::module_particles::TEX0_POINT };
        // A triangle repeats its last vertex. In the face: colours, vertex indices (aligned on 4), then UVs.
        let vertex_value = |i: usize| i.min(count_data - 1) as u32;
        let uv_start = if count_data == 3 { 20 } else { 24 };
        let size_value = [26, 30].map(|d| (1u32 << ((tex0 >> d) & 15)) as f32);
        let slide: [f32; 2] = std::array::from_fn(|i| skin_value.scroll[i].rem_euclid(size_value[i]) / size_value[i]);
        for q in 0..n as u32 {
            let face = group + 16 + bytes_value * q;
            let mut corners: [Homogeneous; 4] = std::array::from_fn(|i| project(r.u16(face + 4 * count_data as u32 + 2 * vertex_value(i)) as u32));
            if !skin_value.slice_value && outside_drawing(&corners, &bounds) || skin_value.without_dos && de_dos(&corners) { continue; }
            if skin_value.matrix_z.is_some() || matches!(skin_value.double, Some(Some(_))) { clamp_front(&mut corners); }
            let uv = if !texture { [[0.5; 2]; 4] } else { std::array::from_fn(|i| std::array::from_fn(|k| r.s16(face + uv_start + 4 * vertex_value(i) + 2 * k as u32) as f32 / 4096.0 + slide[k])) };
            let colors = std::array::from_fn(|i| module_vertex(r, face + 4 * vertex_value(i), skin_value.tint));
            output.push(Sprite { corners, uv, colors, repeat: true, tex0, anime: skin_value.anime, blend_value, emitter_value, without_z: false, write_z: false, ident: 0, mist: Default::default() });
        }
        facts += n;
        group += 16 + bytes_value * n as u32;
    }
    if skin_value.slice_value { fold_back(&r.matrix(SCREEN_GAME), start_data, output); }
}

/// Faces cut by the game (op_md_path3_clip): fixed view volume, |x| and |y| <= depth. With a very zoomed camera it
/// exceeds the 4096 points of the game's screen, where the coordinate wraps to 0: the face then crosses the image (clouds of place 277).
fn fold_back(screen: &M4, start_data: usize, output: &mut Vec<Sprite>) {
    const SIZE: f32 = 4096.0;
    let edges = [0, 1].map(|a| (screen[2][a] - screen[a][a].abs(), screen[2][a] + screen[a][a].abs()));
    if edges.iter().all(|&(bottom, top_value)| bottom >= 0.0 && top_value < SIZE) { return; }
    // Planes of the volume: near, then the edges, in homogeneous screen coordinates.
    let plans: [Homogeneous; 5] = [[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, -edges[0].0], [-1.0, 0.0, 0.0, edges[0].1],
        [0.0, 1.0, 0.0, -edges[1].0], [0.0, -1.0, 0.0, edges[1].1]];
    // Vertex: position, uv, colour.
    type VertexValue = [f32; 10];
    let mut i = start_data;
    let mut additions = Vec::new();
    while i < output.len() {
        let s = output[i];
        let vertex_value = |k: usize| -> VertexValue { std::array::from_fn(|j| match j { 0..=3 => s.corners[k][j], 4 | 5 => s.uv[k][j - 4], _ => s.colors[k][j - 6] as f32 }) };
        let mut fallbacks = Vec::new();
        let mut outside_value = false;
        for t in [[0, 1, 2], [2, 1, 3]] {
            // Triangle alone: the last vertex is repeated.
            if t[2] == 3 && s.corners[2] == s.corners[3] { continue; }
            let mut poly: Vec<VertexValue> = t.iter().map(|&k| vertex_value(k)).collect();
            for (n, plan) in plans.iter().enumerate() {
                let side_value = |v: &VertexValue| (0..4).map(|j| plan[j] * v[j]).sum::<f32>() - if n == 0 { 1.0 } else { 0.0 };
                let mut cut = Vec::with_capacity(poly.len() + 1);
                for k in 0..poly.len() {
                    let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
                    let (da, db) = (side_value(&a), side_value(&b));
                    if da >= 0.0 { cut.push(a); }
                    if (da >= 0.0) != (db >= 0.0) { let f = da / (da - db); cut.push(std::array::from_fn(|j| a[j] + (b[j] - a[j]) * f)); }
                }
                poly = cut;
            }
            for v in &mut poly {
                for a in 0..2 {
                    let turns = (v[a] / v[3] / SIZE).floor();
                    if turns != 0.0 { outside_value = true; v[a] -= turns * SIZE * v[3]; }
                }
            }
            for k in 2..poly.len() {
                let corners = [poly[0], poly[k - 1], poly[k], poly[k]];
                fallbacks.push(Sprite { corners: corners.map(|v| std::array::from_fn(|j| v[j])), uv: corners.map(|v| [v[4], v[5]]),
                    colors: corners.map(|v| std::array::from_fn(|j| v[6 + j].round() as _)), ..s });
            }
        }
        if outside_value { output.remove(i); additions.extend(fallbacks); } else { i += 1; }
    }
    output.extend(additions);
}

/// Reflection of a mesh with float vertices and normals (`op_md_ref_nolight`, glass of the fragments): the normal rotated by
/// `frame_of_reference`, offset by the vertex position, gives the coordinate in the reflected image.
pub(crate) struct Reflection { pub tex0: u64, pub size_value: [i32; 2], pub scale_value: f32, pub frame_of_reference: [[f32; 3]; 3], pub normals: u32 }

pub(crate) fn packet_reflection(r: &Ram, m: &M4, mesh: u32, skin_value: &Skin, reflection: &Reflection, emitter_value: u16, output: &mut Vec<Sprite>) {
    let total = r.s16(mesh + 16).clamp(0, 4096);
    let vec3 = |a: u32| -> [f32; 3] { std::array::from_fn(|i| r.f32(a + 4 * i as u32)) };
    let turn = |v: [f32; 3]| -> [f32; 2] { std::array::from_fn(|c| (0..3).map(|i| v[i] * reflection.frame_of_reference[i][c]).sum()) };
    let dimensions = [26, 30].map(|d| (1u32 << ((reflection.tex0 >> d) & 15)) as f32);
    let mut group = mesh.wrapping_add(r.u32(mesh + 4));
    let mut facts = 0;
    while facts < total {
        let n = r.s16(group + 2);
        let Some(&(bytes_value, count_data, _)) = FACES_OMD.get(r.u8(group + 1) as usize) else { break };
        if n <= 0 { break; }
        // Only the textured and lit faces carry normals: they follow their UVs.
        if matches!(r.u8(group + 1), 3 | 7) {
            for q in 0..n as u32 {
                let face = group + 16 + bytes_value * q;
                let normals_start = if count_data == 3 { 32 } else { 40 };
                let corner = |i: usize| {
                    let i = i.min(count_data - 1) as u32;
                    let p = vec3(skin_value.points + 16 * r.u16(face + 4 * count_data as u32 + 2 * i) as u32);
                    let mut e: Homogeneous = std::array::from_fn(|c| p[0] * m[0][c] + p[1] * m[1][c] + p[2] * m[2][c] + m[3][c]);
                    e[2] += 1024.0 * e[3];
                    let offset = turn(p.map(|v| v * reflection.scale_value));
                    let normal = turn(vec3(reflection.normals + 16 * r.u16(face + normals_start + 2 * i) as u32));
                    let uv: [f32; 2] = std::array::from_fn(|c| (normal[c] + 3.0) * 0.5 + skin_value.scroll[c].rem_euclid(dimensions[c]) / dimensions[c]
                        + (((offset[c] + 1_048_576.0) as i32 % reflection.size_value[c]) * (0x1000 / reflection.size_value[c])) as f32 / 4096.0);
                    (e, uv, module_vertex(r, face + 4 * i, skin_value.tint))
                };
                let c: [_; 4] = std::array::from_fn(corner);
                if c.iter().any(|c| c.0[3] <= 0.0) || skin_value.without_dos && de_dos(&c.map(|c| c.0)) { continue; }
                output.push(Sprite { corners: c.map(|c| c.0), uv: c.map(|c| c.1), colors: c.map(|c| c.2), repeat: true, tex0: reflection.tex0, anime: None,
                    blend_value: skin_value.blend_value, emitter_value, without_z: false, write_z: false, ident: 0, mist: Default::default() });
            }
        }
        facts += n;
        group += 16 + bytes_value * n as u32;
    }
}

/// ISO file of the resident effect textures (a single OEF2: lines, glows shared by all the maps).
pub const COMMON_EFFECTS_FILE: u32 = 7755;

/// Effect textures and palettes (common + map), as loaded from the ISO.
#[derive(Default)]
pub struct Textures {
    d: Vec<u8>,
    /// TBP -> (start of the texels, width, height, format).
    images: HashMap<u32, (usize, u32, u32, u8)>,
    /// Same, by TBP and CBP: several images of a module may share a TBP.
    exact: HashMap<u64, (usize, u32, u32, u8)>,
    /// Same, by TBP, CBP and dimensions, with its palette: two images of a module may share TBP and CBP (Ixion).
    completes: HashMap<u64, ((usize, u32, u32, u8), usize)>,
    /// CBP -> start of the 1024 bytes of palette.
    palettes: HashMap<u32, usize>,
    animations: Vec<Animation>,
    /// Images supplied already decoded (character textures of the MDC copies), by the TBP and CBP fields of the TEX0.
    external: HashMap<u64, Image>,
    /// The module is that of the previous send: only its textures have changed.
    pub same_module: bool,
    /// Data taken from RAM: place in `d`, address, size.
    origins: Vec<(usize, usize, usize)>,
    /// Module file and (address, first descriptor) of its directories, when their sends to the GPU have not been seen
    /// (state loaded in the middle of an effect): the game may have reused their memory, `restore` takes them back from disc.
    pub a_restore: Option<(u32, Vec<(usize, [u8; 16])>)>,
}

/// Animated texture (RcbgTrxTex): one PSMT8 image and one palette per step; positions in `Textures::d`.
struct Animation {
    width_value: u32,
    height_value: u32,
    count_data: usize,
    images: (usize, usize),
    palettes: (usize, usize),
}

impl Textures {
    /// `common_value`: file `COMMON_EFFECTS_FILE`; `map_value`: map texture file (MAP1). Decompressed.
    pub fn read_data(common_value: &[u8], map_value: &[u8]) -> Result<Textures, String> {
        let h = map_value.get(4 + 4 * SECTION_OEF2..8 + 4 * SECTION_OEF2).map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize)
            .filter(|&h| h != 0).ok_or("map without OEF2 section")?;
        let mut t = Textures::default();
        t.add_value(common_value)?;
        t.add_value(&map_value[h..])?;
        Ok(t)
    }

    /// Animated textures of the map. `geometry`: decompressed geometry file (MAP1). Returns their number.
    pub fn add_animations(&mut self, geometry: &[u8]) -> usize {
        let word_value = |o: usize| geometry.get(o..o + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()) as usize);
        let mut o = word_value(4 + 4 * SECTION_ANIMATIONS);
        while o != 0 {
            let Some(label_value) = geometry.get(o..o + 4) else { break };
            let (data_value, end_value) = (o + 16, o + 16 + 16 * word_value(o + 4));
            if label_value == PIECE_END { break; }
            if label_value == PIECE_ANIMATION && end_value <= geometry.len() {
                let base = self.d.len();
                // Dimensions (16 bytes), then image and palette (rcbgTrxLoad): 24 bytes, count, step, data;
                // each step starts with 16 bytes of tag.
                let next_here = |p: usize| (word_value(p + 24), word_value(p + 28), p + 32);
                let (count_data, step, images) = next_here(data_value + 16);
                let (_, palette_step, palettes) = next_here(images + count_data * step);
                self.animations.push(Animation { width_value: word_value(data_value) as u32 & 0xffff, height_value: word_value(data_value) as u32 >> 16, count_data,
                    images: (base + images + 16 - data_value, step), palettes: (base + palettes + 16 - data_value, palette_step) });
                self.d.extend_from_slice(&geometry[data_value..end_value]);
            }
            o = end_value;
        }
        self.animations.len()
    }

    /// Decodes an animated texture image; `None` if the map does not have it.
    fn decode_animation(&self, (rank, image): (u8, u8)) -> Option<Image> {
        let a = self.animations.get(rank as usize).filter(|a| (image as usize) < a.count_data)?;
        let (texels, p) = (a.images.0 + a.images.1 * image as usize, a.palettes.0 + a.palettes.1 * image as usize);
        self.image(texels, p, a.width_value, a.height_value)
    }

    fn image(&self, start_data: usize, p: usize, width_value: u32, height_value: u32) -> Option<Image> {
        let texels = self.d.get(start_data..start_data + (width_value * height_value) as usize)?;
        let palette = palette_from_bytes(self.d.get(p..p + 1024)?, true);
        Some(Image { key_value: Default::default(), name_value: None, width_value, height_value, rgba: texels.iter().flat_map(|&i| palette[i as usize]).collect() })
    }

    /// 16 colours: two texels per byte (low nibble first), RGBA32 palette in order (lightning of the Thundering Plains).
    fn image_16(&self, start_data: usize, p: usize, width_value: u32, height_value: u32) -> Option<Image> {
        let count_data = (width_value * height_value) as usize;
        let texels = self.d.get(start_data..start_data + count_data.div_ceil(2))?;
        // Game alpha: 128 = opaque, as `palette_from_bytes`.
        let palette = palette_from_bytes(self.d.get(p..p + 64)?, false);
        Some(Image { key_value: Default::default(), name_value: None, width_value, height_value, rgba: (0..count_data).flat_map(|i| palette[(texels[i / 2] >> (4 * (i & 1)) & 15) as usize]).collect() })
    }

    pub(crate) fn add_value(&mut self, oef2: &[u8]) -> Result<(), String> {
        let lack = || "invalid OEF2".to_string();
        let u32_ = |o: usize| oef2.get(o..o + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize).ok_or_else(lack);
        let u16_ = |o: usize| oef2.get(o..o + 2).map(|v| u16::from_le_bytes(v.try_into().unwrap()) as usize).ok_or_else(lack);
        let base = self.d.len();
        // Relocation header (off[15]): lists of data addresses, relative to it.
        let s = u32_(4 * 15)?;
        for i in 0..u16_(64 + 4)? {
            let e = u32_(8)? + 32 * i;
            let data_value = u32_(s + u32_(s + 8)? + 4 * i)?;
            if data_value == 0 { continue; }
            let tbp = u32_(e)? as u32 & 0x3fff;
            let image = (base + s + data_value, u16_(e + 12)? as u32, u16_(e + 14)? as u32, *oef2.get(e + 24).ok_or_else(lack)?);
            self.images.insert(tbp, image);
            self.exact.insert((u32_(e)? as u64 | (u32_(e + 4)? as u64) << 32) & TEX0_KEY, image);
        }
        // Palette descriptors: 16 bytes (address, size, data, format).
        for i in 0..u16_(64 + 6)? {
            let e = u32_(12)? + 16 * i;
            let data_value = u32_(s + u32_(s + 12)? + 4 * i)?;
            if data_value != 0 { self.palettes.insert(u16_(e)? as u32, base + s + data_value); }
        }
        self.d.extend_from_slice(oef2);
        Ok(())
    }

    /// Directory of a module in RAM, already relocated by the game: each descriptor carries the address of its data, which
    /// may be in another block than the directory (Mega Flare). Empty or unreadable descriptors: skipped.
    pub(crate) fn add_module(&mut self, ram: &[u8], p: usize, sendings: &crate::spells::Sendings) {
        let word_value = |o: usize| ram.get(o..o + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()) as usize);
        // `e`: descriptor; what the game sent to the GPU takes precedence over the RAM, which it sometimes reuses afterwards.
        fn copy(t: &mut Textures, ram: &[u8], sendings: &crate::spells::Sendings, e: usize, address_value: usize, size_value: usize) -> Option<usize> {
            let a = address_value & 0x01ff_ffff;
            if a == 0 || size_value == 0 { return None; }
            let sent = sendings.data_value(ram, e).filter(|d| d.len() >= size_value).map(|d| &d[..size_value]);
            t.d.extend_from_slice(sent.or_else(|| ram.get(a..a + size_value))?);
            let start_data = t.d.len() - size_value;
            if sent.is_none() { t.origins.push((start_data, a, size_value)); }
            Some(start_data)
        }
        let (images_count, palettes_count) = (word_value(p + 68) & 0xffff, word_value(p + 68) >> 16);
        let palettes: Vec<(u32, Option<usize>)> = (0..palettes_count).map(|i| p + word_value(p + 12) + 16 * i)
            .map(|e| (word_value(e) as u32 & 0xffff, copy(self, ram, sendings, e, word_value(e + 4), 1024))).collect();
        let mut same_cbp: HashMap<u32, usize> = HashMap::new();
        for (i, e) in (0..images_count).map(|i| (i, p + word_value(p + 8) + 32 * i)) {
            let tex0 = word_value(e) as u64 | (word_value(e + 4) as u64) << 32;
            let cbp = (tex0 >> 37) as u32 & 0x3fff;
            let rank = same_cbp.entry(cbp).or_insert(0);
            *rank += 1;
            let (l, h) = (word_value(e + 12) & 0xffff, word_value(e + 12) >> 16);
            if l > 1024 || h > 1024 { continue; }
            let Some(start_data) = copy(self, ram, sendings, e, word_value(e + 20), if word_value(e + 24) & 0xff == 0x14 { (l * h).div_ceil(2) } else { l * h }) else { continue };
            // Oef2Texture.x / y (per 16 pixels): piece of a shared page (Wakka's roller symbols). The page is
            // rebuilt, its other pieces left empty.
            let (x, y) = ((word_value(e + 8) & 0xff) * 16, (word_value(e + 8) >> 8 & 0xff) * 16);
            let (tl, th) = (1usize << (tex0 >> 26 & 15), 1usize << (tex0 >> 30 & 15));
            let image = if (x, y) != (0, 0) && word_value(e + 24) & 0xff == 0x13 && x + l <= tl && y + h <= th && tl <= 1024 && th <= 1024 {
                let page = self.d.len();
                self.d.resize(page + tl * th, 0);
                for r in 0..h { self.d.copy_within(start_data + r * l..start_data + (r + 1) * l, page + (y + r) * tl + x); }
                (page, tl as u32, th as u32, word_value(e + 24) as u8)
            } else { (start_data, l as u32, h as u32, word_value(e + 24) as u8) };
            // Palette of the same rank, otherwise the n-th of this CBP for the n-th image of this CBP.
            let palette = palettes.get(i).filter(|q| q.0 == cbp).or_else(|| palettes.iter().filter(|q| q.0 == cbp).take(*rank).last()).and_then(|q| q.1);
            if let Some(palette) = palette { self.completes.insert(tex0 & COMPLETE_KEY, (image, palette)); }
            self.images.insert(tex0 as u32 & 0x3fff, image);
            self.exact.insert(tex0 & TEX0_KEY, image);
        }
        self.palettes.extend(palettes.into_iter().filter_map(|(cbp, start_data)| Some((cbp, start_data?))));
    }

    /// Writes back into the module's file (loaded as is at `MODULES`) the data taken from RAM. Returns `false` if the file
    /// is not that of the module present.
    pub fn restore(&mut self, module: &[u8], markers: &[(usize, [u8; 16])]) -> bool {
        let base = crate::spells::MODULES as usize;
        let place = |a: usize, n: usize| module.get(a.checked_sub(base)?..)?.get(..n);
        if markers.is_empty() || !markers.iter().all(|(a, d)| place(*a, 16) == Some(&d[..])) { return false; }
        for &(start_data, a, size_value) in &self.origins { if let Some(v) = place(a, size_value) { self.d[start_data..start_data + size_value].copy_from_slice(v); } }
        true
    }

    /// Adds the textures of a module to these.
    pub(crate) fn merge(&mut self, m: &Textures) {
        let base = self.d.len();
        self.d.extend_from_slice(&m.d);
        let shift_value = |&(start_data, l, h, psm): &(usize, u32, u32, u8)| (base + start_data, l, h, psm);
        self.images.extend(m.images.iter().map(|(k, v)| (*k, shift_value(v))));
        self.exact.extend(m.exact.iter().map(|(k, v)| (*k, shift_value(v))));
        self.completes.extend(m.completes.iter().map(|(k, (v, palette))| (*k, (shift_value(v), base + palette))));
        self.palettes.extend(m.palettes.iter().map(|(k, v)| (*k, base + v)));
    }

    /// Made images (characters, points) already sent: the current image may still refer to them. Only the
    /// most recent are kept (their number, unique and increasing, is in the TBP field).
    pub fn resume_images(&mut self, before_value: Textures) {
        const KEPT: usize = 64;
        let mut images: Vec<_> = before_value.external.into_iter().collect();
        images.sort_by_key(|i| std::cmp::Reverse(i.0));
        self.external.extend(images.into_iter().take(KEPT));
    }

    /// For the log: images supplied already decoded, and their memory in MB.
    pub fn memory(&self) -> String { format!("supplied={}/{}MB module={}MB", self.external.len(), self.external.values().map(|i| i.rgba.len()).sum::<usize>() >> 20, self.d.len() >> 20) }

    pub fn add_image(&mut self, tex0: u64, image: Image) {
        self.external.insert(tex0 & TEX0_KEY, image);
    }

    /// Index image (PSMT8) designated by a TEX0, without palette: width, height, one byte per texel.
    pub fn indices(&self, tex0: u64) -> Option<(u32, u32, &[u8])> {
        let &(start_data, l, h, psm) = self.completes.get(&(tex0 & COMPLETE_KEY)).map(|c| &c.0).or_else(|| self.exact.get(&(tex0 & TEX0_KEY))).or_else(|| self.images.get(&(tex0 as u32 & 0x3fff)))?;
        if psm != 0x13 { return None; }
        Some((l, h, self.d.get(start_data..start_data + (l * h) as usize)?))
    }

    /// Decodes the texture designated by a TEX0 (PSMT8, RGBA32 palette: the only formats encountered).
    /// Name of this TEX0's texture in the player's pack, if it has it (images supplied already decoded are left alone).
    fn pack_name(&self, pack: &ffx_packs::Pack, tex0: u64) -> Option<ffx_packs::Name> {
        if self.external.contains_key(&(tex0 & TEX0_KEY)) { return None; }
        let (start_data, palette, w, h, psm) = match self.completes.get(&(tex0 & COMPLETE_KEY)) {
            Some(&((start_data, w, h, 0x13), palette)) => (start_data, palette, w, h, 0x13),
            _ => {
                let &(start_data, w, h, psm) = self.exact.get(&(tex0 & TEX0_KEY)).or_else(|| self.images.get(&(tex0 as u32 & 0x3fff)))?;
                (start_data, *self.palettes.get(&((tex0 >> 37) as u32 & 0x3fff))?, w, h, psm)
            }
        };
        let count = (w * h) as usize;
        let (indices, colours) = match psm {
            0x13 => (self.d.get(start_data..start_data + count)?.to_vec(), 256),
            0x14 => (self.d.get(start_data..start_data + count.div_ceil(2))?.iter().flat_map(|b| [b & 15, b >> 4]).take(count).collect(), 16),
            _ => return None,
        };
        let palette = palette_from_bytes(self.d.get(palette..palette + 4 * colours)?, colours == 256);
        pack.find_value(&ffx_packs::Texture { psm: psm as u8, width_value: w as usize, height_value: h as usize, indices: &indices, palette: &palette }, &[[0, 0, w as usize, h as usize]]).map(|n| n.0)
    }

    pub fn decode(&self, tex0: u64) -> Option<Image> {
        if let Some(i) = self.external.get(&(tex0 & TEX0_KEY)) {
            return Some(Image { key_value: Default::default(), name_value: None, width_value: i.width_value, height_value: i.height_value, rgba: i.rgba.clone() });
        }
        if let Some(&((start_data, l, h, 0x13), palette)) = self.completes.get(&(tex0 & COMPLETE_KEY)) { return self.image(start_data, palette, l, h); }
        let tbp = tex0 as u32 & 0x3fff;
        let cbp = (tex0 >> 37) as u32 & 0x3fff;
        let &(start_data, w, h, psm) = self.exact.get(&(tex0 & TEX0_KEY)).or_else(|| self.images.get(&tbp))?;
        let palette = *self.palettes.get(&cbp)?;
        match psm { 0x13 => self.image(start_data, palette, w, h), 0x14 => self.image_16(start_data, palette, w, h), _ => None }
    }
}

/// Coordinates in the stored image. The game gives them as a fraction of 2^TW x 2^TH; several images may share this
/// sheet (right half of a 128 sheet: 0.51 to 0.99), each being stored separately: we go back to the start of the image.
pub(crate) fn frame_uv(s: &Sprite, scale_value: [f32; 2], size_value: [f32; 2]) -> [[f32; 2]; 4] {
    let uv = s.uv.map(|c| [c[0] * scale_value[0] / size_value[0], c[1] * scale_value[1] / size_value[1]]);
    if s.repeat { return uv; }
    let start_data: [f32; 2] = std::array::from_fn(|k| if scale_value[k] > size_value[k] { uv.iter().map(|c| c[k]).fold(f32::MAX, f32::min).max(0.0).floor() } else { 0.0 });
    uv.map(|c| [c[0] - start_data[0], c[1] - start_data[1]])
}

/// Wide image: a quad covering the whole width of the game's screen (flash, screen copy) goes out to the new edges,
/// its texture extended by as much.
fn widen(corners: &mut [Homogeneous; 4], uv: &mut [[f32; 2]; 4], tighten: f32) {
    let margin = SCREEN_SIZE[0] / 2.0;
    let full_value = [0, 2].iter().all(|&k| corners[k][3] > 0.0 && corners[k + 1][3] > 0.0
        && corners[k][0] <= (2048.0 - margin + 1.0) * corners[k][3] && corners[k + 1][0] >= (2048.0 + margin - 1.0) * corners[k + 1][3]);
    if tighten >= 1.0 || !full_value { return; }
    for k in [0, 2] {
        let (wg, wd) = (corners[k][3], corners[k + 1][3]);
        // In perspective, extending the texture would make no sense: the quad keeps its size.
        if wg != wd { return; }
        let (g, d) = (corners[k][0] / wg, corners[k + 1][0] / wd);
        let (ng, nd) = (g.min(2048.0 - margin / tighten), d.max(2048.0 + margin / tighten));
        let (a, b) = (uv[k], uv[k + 1]);
        let en = |x: f32| std::array::from_fn(|c| a[c] + (b[c] - a[c]) * (x - g) / (d - g));
        (uv[k], uv[k + 1]) = (en(ng), en(nd));
        (corners[k][0], corners[k + 1][0]) = (ng * wg, nd * wd);
    }
}

/// Screen copy laid as a grid (no piece covers the screen): its vertices on the game screen edge, placed at the
/// half pixel, go to the exact edge, or to the new edge of a wide image; the copy is extended by as much.
fn widen_grid(corners: &mut [Homogeneous; 4], uv: &mut [[f32; 2]; 4], tighten: f32) {
    let edges = [SCREEN_SIZE[0] / 2.0, SCREEN_SIZE[1] / 2.0];
    for (c, t) in corners.iter_mut().zip(uv.iter_mut()).filter(|(c, _)| c[3] > 0.0) {
        for k in 0..2 {
            let x = c[k] / c[3] - 2048.0;
            if (x.abs() - edges[k]).abs() > 1.0 { continue; }
            let offset = x.signum() * if k == 0 { edges[0] / tighten } else { edges[1] } - x;
            c[k] += offset * c[3];
            t[k] += offset / 512.0;
        }
    }
}

/// Wide image: rays from the centre to the edge of the game's screen (`combat_traits::faces_rays`), enlarged to the new edge.
fn widen_rays(corners: &mut [Homogeneous; 4], uv: &mut [[f32; 2]; 4], tighten: f32) {
    let middle = [0.5, SCREEN_SIZE[1] / 1024.0];
    for (c, t) in corners.iter_mut().zip(uv.iter_mut()) {
        for k in 0..2 {
            c[k] = (c[k] - 2048.0 * c[3]) / tighten + 2048.0 * c[3];
            t[k] = (t[k] - middle[k]) / tighten + middle[k];
        }
    }
}

/// GPU instance: 4 corners in clip space, uv rectangle, modulation (112 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance {
    corners: [[f32; 4]; 4],
    uv: [[f32; 2]; 4],
    colors: [[u8; 4]; 4],
    mist: [[u8; 4]; 2],
}

/// Module hazes: fan quarters drawn with the same copy of the image, and number of copies per image
/// (each one cuts the pass, which costs on console GPUs).
const MISTS_PER_COPY: usize = 32;
const COPIES_MAX: usize = 6;

/// At most `COPIES_MAX - 1` retakes, spread out, the last one kept.
fn choose_resumes(r: Vec<usize>) -> Vec<usize> {
    let n = COPIES_MAX - 1;
    if r.len() <= n { return r; }
    (1..=n).map(|i| r[i * r.len() / n - 1]).collect()
}

/// An instanced draw: consecutive instances of the same texture and the same blend.
struct Batch {
    key_value: u64,
    mode: usize,
    repeat: bool,
    without_z: bool,
    write_z: bool,
    instances: std::ops::Range<u32>,
}

/// An MDC copy of a character has a few thousand faces.
const INSTANCES_MAX: usize = 24576;
const TEX0_KEY: u64 = 0x3fff | 0x3fff << 37;
/// With the buffer width and the dimensions.
const COMPLETE_KEY: u64 = TEX0_KEY | 0x3f << 14 | 0xff << 26;
/// Modes: additive, alpha, subtractive, strong alpha (beyond 1: three passes per sprite).
const STRONG: usize = 3;
const PASSES_STRONG: usize = 3;
/// ALPHA 0x88: colour x alpha in place of the background (Ifrit's rock columns).
const OPAQUE: usize = STRONG + PASSES_STRONG;
/// Refraction: the copied image, without its alpha.
const REFRACTION: usize = OPAQUE + 1;
/// Previous image added, then subtracted.
const SCREEN_ADD: usize = REFRACTION + 1;
const SCREEN_REMOVE: usize = SCREEN_ADD + 1;
/// Screen image in place of the background.
const OPAQUE_SCREEN: usize = SCREEN_REMOVE + 1;
/// ALPHA 0x41: background + (background - layer) * alpha (letters and the intro logo drawing), in two passes per sprite.
const GAP: usize = OPAQUE_SCREEN + 1;
const PASSES_GAP: usize = 2;
/// ALPHA 0x46: background x (1 - alpha), without colour: the black of smokes, under their additive flames.
const DARKENED: usize = GAP + PASSES_GAP;
const TUBES: usize = DARKENED + 1;
/// Beyond that, the strong alpha is capped at 1: three draws per sprite would cost too much.
const STRONG_MAX: usize = 1024;
fn mode(s: &Sprite) -> usize {
    if s.tex0 == TEX0_SCREEN { return if s.blend_value == crate::battle_lines::ADDITIVE_SCREEN { SCREEN_ADD } else { REFRACTION }; }
    if s.tex0 == TEX0_PREVIOUS || s.tex0 == TEX0_PHOTO { return match s.blend_value { 0x44 => REFRACTION, 0x42 => SCREEN_REMOVE, 0x88 => OPAQUE_SCREEN, _ => SCREEN_ADD }; }
    match s.blend_value { 0x44 if s.colors.iter().any(|c| c[3] > 128) => STRONG, 0x44 => 1, 0x42 => 2, 0x88 => OPAQUE, 0x41 => GAP, 0x46 => DARKENED, 0x48 => 0, other_value => { reading_blend(other_value); 0 } }
}
/// Tests (`FFX_MISSING_ENGINE`): each unforeseen game blend, once.
fn reading_blend(blend_value: u8) {
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Option<Mutex<std::collections::HashSet<u8>>>> = OnceLock::new();
    if let Some(v) = SEEN.get_or_init(|| std::env::var_os("FFX_MISSING_ENGINE").map(|_| Default::default())) {
        if v.lock().unwrap().insert(blend_value) { eprintln!("ENGINE unknown effect blend: {blend_value:#x}"); }
    }
}
/// Choice of the texture: TBP, CBP and dimension fields of the TEX0, or rank and image of the animation (bit 63).
fn key_value(s: &Sprite) -> u64 {
    match s.anime {
        Some((rank, image)) => 1 << 63 | (rank as u64) << 8 | image as u64,
        None => s.tex0 & COMPLETE_KEY,
    }
}

/// Effect textures being replaced by the player's pack.
#[derive(Default)]
struct EffectPack {
    /// Which pack the images were made with (0: none).
    seen: usize,
    /// Images waiting for each name being read, with the name's key.
    waiting: HashMap<u64, Vec<u64>>,
    loader: Option<ffx_packs::Loader>,
}

pub struct Effects {
    pack: EffectPack,
    /// [with, without depth test] without writing the depth, then with writing it.
    tubes: [[wgpu::RenderPipeline; TUBES]; 4],
    /// Copy of the image for the refraction (created at first need).
    screen: Option<(wgpu::Texture, [wgpu::BindGroup; 4])>,
    buffer_value: wgpu::Buffer,
    images: HashMap<u64, Option<([wgpu::BindGroup; 4], [f32; 2])>>,
    /// Images supplied by the GPU (screen, photo): already bound view, so the links are not redone on each frame.
    views: HashMap<u64, wgpu::TextureView>,
    batches: Vec<Batch>,
    /// Ranks of the batches before which the image is copied (module hazes), the first excluded.
    resumes: Vec<usize>,
    /// Instances of the image, memory reused from one image to the next.
    instances: Vec<Instance>,
}

/// Tests (`FFX_MISSING_ENGINE`): each effect texture not found, at the 1st, 100th and 1000th draw.
fn missing_reading(s: &Sprite, t: &Textures) {
    use std::sync::{Mutex, OnceLock};
    static VIEWS: OnceLock<Option<Mutex<HashMap<u64, u32>>>> = OnceLock::new();
    let views = VIEWS.get_or_init(|| std::env::var_os("FFX_MISSING_ENGINE").map(|_| Default::default()));
    let Some(v) = views else { return };
    let mut v = v.lock().unwrap();
    let times = v.entry(key_value(s)).or_insert(0);
    *times += 1;
    if matches!(*times, 1 | 100 | 1000) {
        // What is needed to recognise the layer: map textures (animations) or a module's, and what it knows.
        eprintln!("ENGINE missing texture count={times} tex0={:x} tbp={:x} format={:x} blend={:x} emitter={} images={} tbp_known={} palette_known={} animations={}",
            s.tex0, s.tex0 & 0x3fff, s.tex0 >> 20 & 0x3f, s.blend_value, s.emitter_value, t.images.len(), t.images.contains_key(&(s.tex0 as u32 & 0x3fff)),
            t.palettes.contains_key(&((s.tex0 >> 37) as u32 & 0x3fff)), t.animations.len());
    }
}

impl Effects {
    pub fn new_value(m: &Engine) -> Effects {
        let code = m.device.create_shader_module(wgpu::include_wgsl!("effects.wgsl"));
        let plan = m.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&m.plan_view, &m.plan_image], push_constant_ranges: &[] });
        use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
        let tubes = [(wgpu::CompareFunction::GreaterEqual, false), (wgpu::CompareFunction::Always, false), (wgpu::CompareFunction::GreaterEqual, true), (wgpu::CompareFunction::Always, true)].map(|(test, write_value)| [("additive", F::One, F::One, O::Add), ("alpha", F::SrcAlpha, F::OneMinusSrcAlpha, O::Add), ("additive", F::One, F::One, O::ReverseSubtract),
            ("strong_background", F::Zero, F::Src, O::Add), ("strong_removal", F::One, F::One, O::Subtract), ("strong_addition", F::One, F::One, O::Add), ("additive", F::One, F::Zero, O::Add), ("refraction", F::SrcAlpha, F::OneMinusSrcAlpha, O::Add), ("screen_add", F::One, F::One, O::Add), ("screen_add", F::One, F::One, O::ReverseSubtract), ("screen_add", F::One, F::Zero, O::Add),
            ("gap_removal", F::One, F::One, O::ReverseSubtract), ("gap_gain", F::Dst, F::One, O::Add), ("alpha", F::Zero, F::OneMinusSrcAlpha, O::Add)].map(|(input, src, dst, op)| {
            let constants_value = HashMap::from([("WRITE".to_string(), write_value as u8 as f64)]);
            m.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None, layout: Some(&plan),
                vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
                        6 => Unorm8x4, 7 => Unorm8x4, 8 => Unorm8x4, 9 => Unorm8x4, 10 => Unorm8x4, 11 => Unorm8x4] }] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                // Tested against the scenery and the characters; only the module meshes write the depth.
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: write_value,
                    depth_compare: test, stencil: Default::default(), bias: Default::default() }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(input),
                    compilation_options: wgpu::PipelineCompilationOptions { constants: &constants_value, ..Default::default() },
                    targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL,
                        blend: Some(wgpu::BlendState { color: B { src_factor: src, dst_factor: dst, operation: op }, alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } }) })] }),
                multiview: None, cache: None,
            })
        }));
        let buffer_value = m.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (INSTANCES_MAX * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Effects { pack: Default::default(), tubes, screen: None, buffer_value, images: HashMap::new(), views: HashMap::new(), batches: Vec::new(), resumes: Vec::new(), instances: Vec::new() }
    }

    /// A draw without surface with each tube: some drivers only finish a shader at its first draw, which would
    /// otherwise fall in the middle of a battle. At start-up, before any `prepare` (null instances).
    pub fn prime(&self, m: &Engine, p: &mut wgpu::RenderPass) {
        let image = m.send_image(&Image { width_value: 1, height_value: 1, rgba: vec![0; 4], key_value: Default::default(), name_value: None });
        p.set_bind_group(0, &m.link_view, &[]);
        p.set_bind_group(1, &image[0], &[]);
        p.set_vertex_buffer(0, self.buffer_value.slice(..));
        // Without depth (1 and 3): same shaders and same blends.
        for tube in self.tubes.iter().step_by(2).flatten() { p.set_pipeline(tube); p.draw(0..4, 0..1); }
    }

    /// True if the prepared image has nothing to draw.
    pub fn empty_value(&self) -> bool { self.batches.is_empty() }

    /// True if the prepared image refracts the screen: call `copy_screen` just before `draw_value`, outside the pass.
    pub fn refract(&self) -> bool { self.batches.iter().any(|l| l.key_value == TEX0_SCREEN & COMPLETE_KEY) }

    /// Image shown on the previous turn, for the `TEX0_PREVIOUS` sprites; `None`: they are ignored. Before `prepare`.
    pub fn pose_previous(&mut self, m: &Engine, view_value: Option<&wgpu::TextureView>) {
        self.pose_screen(m, TEX0_PREVIOUS & COMPLETE_KEY, view_value);
    }

    /// Screen photo, for the `TEX0_PHOTO` sprites; `None`: they are ignored. Before `prepare`.
    pub fn pose_photo(&mut self, m: &Engine, view_value: Option<&wgpu::TextureView>) {
        self.pose_screen(m, TEX0_PHOTO & COMPLETE_KEY, view_value);
    }

    fn pose_screen(&mut self, m: &Engine, key_value: u64, view_value: Option<&wgpu::TextureView>) {
        let Some(v) = view_value else {
            self.views.remove(&key_value);
            self.images.insert(key_value, None);
            return;
        };
        if self.views.get(&key_value) == Some(v) && matches!(self.images.get(&key_value), Some(Some(_))) { return; }
        self.views.insert(key_value, v.clone());
        self.images.insert(key_value, Some((m.links_image(v), SCREEN_SIZE)));
    }

    /// Image made on the GPU for this TEX0, if the game has loaded none. Before `prepare`.
    pub fn pose_image(&mut self, m: &Engine, textures: &Textures, tex0: u64, view_value: &wgpu::TextureView, size_value: [f32; 2]) {
        let key_value = tex0 & COMPLETE_KEY;
        let placed = self.views.get(&key_value);
        if placed == Some(view_value) && matches!(self.images.get(&key_value), Some(Some(_))) { return; }
        // Already placed with another image (other floor, other size): replace it.
        let placed = placed.is_some();
        let place = self.images.entry(key_value).or_insert(None);
        if (placed || place.is_none()) && textures.decode(tex0).is_none() {
            *place = Some((m.links_image(view_value), size_value));
            self.views.insert(key_value, view_value.clone());
        }
    }

    /// Copies the image already drawn (on the GPU) for the refraction.
    pub fn copy_screen(&mut self, m: &Engine, scene: &wgpu::Texture) {
        if self.screen.as_ref().map(|e| e.0.size()) != Some(scene.size()) {
            let t = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: scene.size(), mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: scene.format(), usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
            let links = m.links_image(&t.create_view(&Default::default()));
            self.screen = Some((t, links));
        }
        let mut e = m.device.create_command_encoder(&Default::default());
        e.copy_texture_to_texture(scene.as_image_copy(), self.screen.as_ref().unwrap().0.as_image_copy(), scene.size());
        m.file.submit([e.finish()]);
    }

    /// For the log: images sent to the GPU.
    pub fn sent(&self) -> usize { self.images.len() }

    /// The image of this TEX0 has been replaced in `Textures` (`add_image`): it will be sent back at the next `prepare`.
    pub fn forget_image(&mut self, tex0: u64) {
        let guard_value = |k: &u64| *k >> 63 != 0 || *k & TEX0_KEY != tex0 & TEX0_KEY;
        self.images.retain(|k, _| guard_value(k));
        self.views.retain(|k, _| guard_value(k));
    }

    /// Follows the pack option and puts the pack images that have arrived.
    fn receive_pack(&mut self, m: &Engine, pack: Option<&std::sync::Arc<ffx_packs::Pack>>) {
        let seen = pack.map_or(0, |p| std::sync::Arc::as_ptr(p) as usize);
        if self.pack.seen != seen {
            self.pack.seen = seen;
            self.forget_textures();
        }
        for (key, image) in self.pack.loader.as_mut().map(|l| l.received()).unwrap_or_default() {
            let (Some(users), Some(image)) = (self.pack.waiting.remove(&key), image) else { continue };
            let t = m.texture_hd(&image);
            // The size stays the disc one: sprite coordinates are in its texels.
            for key_value in users { if let Some(Some(i)) = self.images.get_mut(&key_value) { i.0 = m.links_hd(&t); } }
        }
    }

    fn request_pack(&mut self, m: &Engine, pack: &std::sync::Arc<ffx_packs::Pack>, textures: &Textures, key_value: u64, tex0: u64) {
        let Some(name) = textures.pack_name(pack, tex0) else { return };
        let key = ffx_packs::key(&name);
        let users = self.pack.waiting.entry(key).or_default();
        users.push(key_value);
        if users.len() > 1 { return; }
        let (pack, caps) = (pack.clone(), m.pack_caps());
        self.pack.loader.get_or_insert_with(Default::default).request_value(key, move || pack.read_data(&name, caps));
    }

    /// To call when the map changes.
    pub fn forget_textures(&mut self) {
        self.pack.waiting.clear();
        self.images.clear();
        self.views.clear();
    }

    /// Sends the instances of the image (and the textures still unknown). To call before `Engine::image`.
    /// Returns the number of sprites ignored for lack of a texture.
    pub fn prepare(&mut self, m: &Engine, textures: &Textures, sprites: &[Sprite], screen: [f32; 2]) -> usize {
        self.batches.clear();
        let pack = ffx_packs::active_value();
        self.receive_pack(m, pack.as_ref());
        let mut ignores = 0;
        let mut kept: Vec<&Sprite> = Vec::with_capacity(sprites.len());
        for s in sprites {
            if s.tex0 == TEX0_SCREEN && kept.len() < INSTANCES_MAX { kept.push(s); continue; }
            let new = !self.images.contains_key(&key_value(s));
            let image = self.images.entry(key_value(s)).or_insert_with(|| s.anime.and_then(|a| textures.decode_animation(a)).or_else(|| textures.decode(s.tex0)).map(|i| (m.send_image(&i), [i.width_value as f32, i.height_value as f32])));
            let found = image.is_some();
            if new && found && s.anime.is_none() { if let Some(pack) = &pack { self.request_pack(m, pack, textures, key_value(s), s.tex0); } }
            if found && kept.len() < INSTANCES_MAX { kept.push(s) } else { ignores += 1; if !found { missing_reading(s, textures); } }
        }
        // Additives among themselves (or subtractives, or darkeners among themselves) commute: grouped by texture. Not an additive with a
        // subtractive: each layer is bounded to [0, 1], the game's order matters. Nor those that write the depth.
        for next_here in kept.chunk_by_mut(|a, b| mode(a) == mode(b) && a.write_z == b.write_z) {
            if matches!(mode(next_here[0]), 0 | 2 | DARKENED) && !next_here[0].write_z { next_here.sort_by_key(|s| (key_value(s), s.repeat, s.without_z)); }
        }
        let tighten = crate::tighten();
        let clamp_strong = kept.iter().filter(|s| mode(s) == STRONG).count() > STRONG_MAX;
        let mut data_value = std::mem::take(&mut self.instances);
        data_value.clear();
        self.resumes.clear();
        // Each haze re-reads the image with everything before it: the image is copied again if something else, or enough other
        // hazes, have been drawn since the last copy.
        let (mut from_copy, mut other_value) = (0, false);
        for (n, s) in kept.iter().enumerate() {
            // A screen copy is already aligned pixel for pixel.
            let center = if s.tex0 == TEX0_SCREEN { 2048.0 } else { crate::CENTER };
            // The GS addresses 2^TW x 2^TH texels; the stored image may be smaller (64 for TW = 7).
            // The game screen occupies 512x416 of its 512x512 copy.
            let size_value = if s.tex0 == TEX0_SCREEN { &SCREEN_SIZE } else { let Some(Some((_, size_value))) = self.images.get(&key_value(s)) else { continue }; size_value };
            let scale_value = [26, 30].map(|d| (1u32 << ((s.tex0 >> d) & 15)) as f32);
            let (mut corners, mut uv) = (s.corners, frame_uv(s, scale_value, *size_value));
            widen(&mut corners, &mut uv, tighten);
            let mist = s.tex0 == TEX0_SCREEN && [crate::ripples::DRAWING_MIST, crate::refraction::DRAWING_REFRACTION].contains(&((s.ident >> 32) as u32));
            // Whole screen taken again and laid over (deformed grid, zoom): it shows everything that precedes it.
            let resume_value = s.tex0 == TEX0_SCREEN && s.without_z && s.blend_value == 0x44 && !mist;
            if s.tex0 == TEX0_SCREEN && s.without_z && s.corners[0][2] == crate::battle_lines::Z_RADIUS { widen_rays(&mut corners, &mut uv, tighten); }
            else if resume_value { widen_grid(&mut corners, &mut uv, tighten); }
            // Screen copies: the game screen is only the centre of them.
            if [TEX0_SCREEN, TEX0_PREVIOUS, TEX0_PHOTO].contains(&s.tex0) { for c in &mut uv { c[0] = (c[0] - 0.5) * tighten + 0.5; } }
            let corners = corners.map(|[x, y, z, w]| [(x - center * w) * 2.0 * tighten / screen[0], -(y - center * w) * 2.0 / screen[1], z / 16_777_216.0, w]);
            data_value.push(Instance { corners, uv, colors: s.colors, mist: [s.mist.color_value, s.mist.parts] });
            let (c, k, n) = (key_value(s), match mode(s) { STRONG if clamp_strong => 1, k => k }, n as u32);
            if !self.batches.is_empty() && (other_value && (mist || resume_value) || mist && from_copy >= MISTS_PER_COPY) {
                self.resumes.push(self.batches.len());
                (from_copy, other_value) = (0, false);
            }
            if s.tex0 == TEX0_SCREEN { from_copy += 1 } else { other_value = true }
            let cut = self.resumes.last() == Some(&self.batches.len());
            match self.batches.last_mut() {
                Some(l) if !cut && l.key_value == c && l.mode == k && l.repeat == s.repeat && l.without_z == s.without_z && l.write_z == s.write_z => l.instances.end = n + 1,
                _ => self.batches.push(Batch { key_value: c, mode: k, repeat: s.repeat, without_z: s.without_z, write_z: s.write_z, instances: n..n + 1 }),
            }
        }
        self.resumes = choose_resumes(std::mem::take(&mut self.resumes));
        m.file.write_buffer(&self.buffer_value, 0, bytes_value(&data_value));
        self.instances = data_value;
        ignores
    }

    /// Does piece `n` show the image? (otherwise `copy_screen` is useless before it)
    pub fn piece_refract(&self, n: usize) -> bool { self.batches[self.bounds(n)].iter().any(|l| l.key_value == TEX0_SCREEN & COMPLETE_KEY) }

    fn bounds(&self, n: usize) -> std::ops::Range<usize> {
        (if n == 0 { 0 } else { self.resumes[n - 1] })..self.resumes.get(n).copied().unwrap_or(self.batches.len())
    }

    /// Number of pieces to draw, `copy_screen` having to be called again outside the pass before each one.
    pub fn pieces(&self) -> usize { self.resumes.len() + 1 }

    /// Adds the effects to the pass, after the opaque layers. Returns the number of draw calls.
    pub fn draw_value(&self, m: &Engine, p: &mut wgpu::RenderPass) -> usize { self.draw_batches(m, p, 0..self.batches.len()) }

    /// Piece `n` only (see `pieces`).
    pub fn draw_piece(&self, m: &Engine, p: &mut wgpu::RenderPass, n: usize) -> usize {
        self.draw_batches(m, p, self.bounds(n))
    }

    fn draw_batches(&self, m: &Engine, p: &mut wgpu::RenderPass, batches: std::ops::Range<usize>) -> usize {
        let count_data = batches.len();
        p.set_bind_group(0, &m.link_view, &[]);
        p.set_vertex_buffer(0, self.buffer_value.slice(..));
        for l in &self.batches[batches] {
            let image = if l.key_value == TEX0_SCREEN & COMPLETE_KEY { self.screen.as_ref().map(|e| &e.1) } else { self.images.get(&l.key_value).and_then(|i| i.as_ref()).map(|i| &i.0) };
            let Some(image) = image else { continue };
            let tubes = &self.tubes[l.without_z as usize + 2 * l.write_z as usize];
            // Filter index: S and T clamp bits.
            p.set_bind_group(1, &image[if l.repeat { 0 } else { 3 }], &[]);
            let passes = match l.mode { STRONG => STRONG..OPAQUE, GAP => GAP..GAP + PASSES_GAP, _ => 0..0 };
            if !passes.is_empty() {
                // Sprite by sprite: the passes of two overlapping sprites must not intermingle.
                for i in l.instances.clone() {
                    for tube in &tubes[passes.clone()] { p.set_pipeline(tube); p.draw(0..4, i..i + 1); }
                }
                continue;
            }
            p.set_pipeline(&tubes[l.mode]);
            p.draw(0..4, l.instances.clone());
        }
        count_data
    }
}

#[cfg(test)]
mod trials_rejection {
    use super::*;

    #[test]
    fn rain_front_camera() {
        let mut ram = vec![0u8; 0x70_4000];
        let mut write_value = |a: usize, v: &[f32]| for (i, v) in v.iter().enumerate() { ram[a + 4 * i..][..4].copy_from_slice(&v.to_le_bytes()); };
        let unit: Vec<f32> = (0..16).map(|i| (i % 5 == 0) as u32 as f32).collect();
        write_value(CAMERA as usize, &unit);
        // w = z.
        let mut projection = unit.clone();
        (projection[11], projection[15]) = (1.0, 0.0);
        write_value(SCREEN_GAME as usize, &projection);
        write_value(0x3000, &[4.0, 6.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -4.0, 0.0, 0.0]);
        write_value(0x3030, &[4.0, 6.0, -2.0, 1.0]);
        for (a, v) in [(0x1000, 0x2000u32), (0x1004, 0x3000), (0x2008, 2)] { ram[a..a + 4].copy_from_slice(&v.to_le_bytes()); }
        let mut s = Vec::new();
        rain(&Ram(&ram), 0x1000, [90, 91, 92, 60], 0, &mut s);
        assert_eq!(s.len(), 1, "the drop behind the camera is culled");
        assert_eq!((s[0].corners[0], s[0].corners[3]), ([3.0, 6.0, 2.0, 2.0], [5.0, 2.0, 2.0, 2.0]));
        assert_eq!((s[0].colors[0][3], s[0].colors[3][3]), (60, 0));
    }

    #[test]
    fn fog_and_fading() {
        let mut ram = vec![0u8; 0x70_4000];
        ram[FOG as usize..][..3].copy_from_slice(&[10, 20, 30]);
        // Fog: 255 - w / 4, at least 155; fade: 8 w - 32, at most 128.
        for (i, v) in [-0.25f32, 155.0, 0.0, 255.0, 8.0, 0.0, -32.0, 128.0].iter().enumerate() { ram[FOG as usize + 0x10 + 4 * i..][..4].copy_from_slice(&v.to_le_bytes()); }
        let corner = |w: f32| [0.0, 0.0, 0.0, w];
        let mut s = [Sprite { corners: [corner(12.0), corner(200.0), corner(4.0), corner(1000.0)], uv: [[0.0; 2]; 4], colors: [[128; 4]; 4], repeat: false, tex0: 0, anime: None,
            blend_value: 0x44, emitter_value: 0, without_z: false, write_z: false, ident: 0, mist: Default::default() }];
        let r = Ram(&ram);
        scramble(&r, &mut s, true, true, true);
        assert_eq!((s[0].mist.color_value, s[0].mist.parts), ([10, 20, 30, 0], [3, 50, 1, 100]));
        assert_eq!(s[0].colors.map(|c| c[3]), [64, 128, 0, 128]);
        scramble(&r, &mut s, true, false, false);
        assert_eq!(s[0].mist.parts, [3; 4]);
    }

    #[test]
    fn grid_stretched_at_edge() {
        let mut c = [[1791.5, 1840.0, 0.0, 1.0], [1807.5, 1840.0, 0.0, 1.0], [1791.5, 1853.0, 0.0, 1.0], [1807.5, 1853.0, 0.0, 1.0]];
        let mut uv = [[0.0, 0.0], [0.03125, 0.0], [0.0, 0.03], [0.03125, 0.03]];
        widen_grid(&mut c, &mut uv, 0.75);
        assert!((c[0][0] - (2048.0 - 256.0 / 0.75)).abs() < 1e-2 && c[1][0] == 1807.5);
        // Same scale: one screen pixel per copy pixel.
        assert!(((uv[1][0] - uv[0][0]) * 512.0 - (c[1][0] - c[0][0])).abs() < 1e-2);
        // 4/3 image: the right edge, placed half a pixel too early, covers the last column.
        let mut c = [[2287.5, 1840.0, 0.0, 1.0], [2303.5, 1840.0, 0.0, 1.0], [2287.5, 1853.0, 0.0, 1.0], [2303.5, 1853.0, 0.0, 1.0]];
        let mut uv = [[0.5, 0.1]; 4];
        widen_grid(&mut c, &mut uv, 1.0);
        assert_eq!((c[0][0], c[1][0], c[1][1]), (2287.5, 2304.0, 1840.0));
        assert_eq!(uv[1], [0.5 + 0.5 / 512.0, 0.1]);
    }

    #[test]
    fn rays_enlarged_from_center() {
        let mut c = [[2048.0, 2048.0, 0.0, 1.0], [2048.0, 2048.0, 0.0, 1.0], [1792.0, 2048.0, 0.0, 1.0], [1792.0, 2100.0, 0.0, 1.0]];
        let mut uv = [[0.5, 0.40625], [0.5, 0.40625], [0.125, 0.40625], [0.0, 0.40625]];
        widen_rays(&mut c, &mut uv, 0.5);
        assert_eq!((c[0], uv[0]), ([2048.0, 2048.0, 0.0, 1.0], [0.5, 0.40625]));
        assert_eq!((c[2][0], uv[2][0], c[3][1]), (1536.0, -0.25, 2152.0));
    }

    #[test]
    fn resumes_bounded_and_spread_out() {
        assert_eq!(choose_resumes(vec![3, 8]), [3, 8]);
        assert_eq!(choose_resumes((1..=50).collect()), [10, 20, 30, 40, 50]);
        assert_eq!(choose_resumes((1..=6).collect()), [1, 2, 3, 4, 6]);
    }

    #[test]
    fn half_right_sheet() {
        // Sun halo (Besaid): TEX0 of 128 x 64, stored image of 64 x 64, u from 2080 / 4096 to 4064 / 4096.
        let mut s = Sprite { corners: [[0.0; 4]; 4], uv: [[0.5078125, 0.015625], [0.9921875, 0.015625], [0.5078125, 0.984375], [0.9921875, 0.984375]], colors: [[128; 4]; 4],
            repeat: false, tex0: 0, anime: None, blend_value: 0x48, emitter_value: 0, without_z: false, write_z: false, ident: 0, mist: Default::default() };
        assert_eq!(frame_uv(&s, [128.0, 64.0], [64.0, 64.0]), [[0.015625, 0.015625], [0.984375, 0.015625], [0.015625, 0.984375], [0.984375, 0.984375]]);
        // Left half, and image of the declared size: unchanged.
        s.uv = [[0.0, 0.0], [0.5, 0.0], [0.0, 1.0], [0.5, 1.0]];
        assert_eq!(frame_uv(&s, [128.0, 64.0], [64.0, 64.0])[3], [1.0, 1.0]);
        s.uv[0][0] = 1.5;
        assert_eq!(frame_uv(&s, [64.0, 64.0], [64.0, 64.0])[0], [1.5, 0.0]);
    }

    #[test]
    fn fixed_depth_behind_camera() {
        // Spotlight glint of the wreck: z / w of the right side, w corrected negative.
        let mut c = [[1.0, 1.0, 914_341.0 * 30.0, 30.0], [1.0, 1.0, -17_699_584.0 * 30.0, 30.0], [1.0, 1.0, 5_924_952.0 * 30.0, 30.0], [1.0, 1.0, 2.0e8 * 30.0, 30.0]];
        clamp_front(&mut c);
        assert_eq!(c.map(|c| (c[2] / c[3]) as i32), [914_341, 16_777_215, 5_924_952, 16_777_215]);
    }

    /// Test drawing area (centre 2048, 1000 inside, 1500 outside) and pixel -> centred screen matrix.
    fn memory() -> (Vec<u8>, M4) {
        let mut ram = vec![0u8; 0x0050_0000];
        for (i, v) in [2048.0, 2048.0, 8e6, 8e6, 0.0, 0.0, 0.0, 1000.0, 0.0, 0.0, 0.0, 1500.0f32].iter().enumerate() {
            let o = BOUNDS_DRAWING as usize + 4 * i;
            ram[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        let m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [2048.0, 2048.0, 8e6, 1.0]];
        (ram, m)
    }
    fn write_value(ram: &mut [u8], a: usize, v: &[u8]) { ram[a..a + v.len()].copy_from_slice(v); }

    #[test]
    fn shape_outside_zone_discarded_as_op_shape_draw() {
        let (mut ram, m) = memory();
        // A quadrilateral: x goes from 0 to `right_value`.
        for (p, right_value) in [(0x1000usize, 100i16), (0x2000, 1800)] {
            write_value(&mut ram, p, &8u16.to_le_bytes());
            write_value(&mut ram, p + 2, &1u16.to_le_bytes());
            write_value(&mut ram, p + 4, &0x100u32.to_le_bytes());
            for (i, (x, y)) in [(0, 0), (right_value, 0), (0, 100), (right_value, 100)].iter().enumerate() {
                write_value(&mut ram, p + 0x20 + 4 * i, &(x * 16).to_le_bytes());
                write_value(&mut ram, p + 0x22 + 4 * i, &(*y as i16 * 16).to_le_bytes());
            }
        }
        let r = Ram(&ram);
        let count_item = |p: u32, rejection: bool| {
            let mut s = Vec::new();
            if rejection { packet_sprites_z(&r, &m, None, p, [128; 4], 0, &mut s) } else { packet_sprites(&r, &m, p, [128; 4], 0, &mut s) }
            s.len()
        };
        assert_eq!((count_item(0x1000, true), count_item(0x2000, true), count_item(0x2000, false)), (1, 0, 1));
    }

    #[test]
    fn shape_color_on_eight_bits() {
        let (mut ram, m) = memory();
        let p = 0x1000usize;
        write_value(&mut ram, p, &8u16.to_le_bytes());
        write_value(&mut ram, p + 2, &1u16.to_le_bytes());
        write_value(&mut ram, p + 4, &0x100u32.to_le_bytes());
        for (i, (x, y)) in [(0i16, 0i16), (100, 0), (0, 100), (100, 100)].iter().enumerate() {
            write_value(&mut ram, p + 0x20 + 4 * i, &(x * 16).to_le_bytes());
            write_value(&mut ram, p + 0x22 + 4 * i, &(y * 16).to_le_bytes());
        }
        write_value(&mut ram, p + 0x100, &[128, 255, 200, 64]);
        let mut s = Vec::new();
        packet_sprites_z(&Ram(&ram), &m, None, p as u32, [128, 128, 220, 128], 0, &mut s);
        // 200 * 220 / 128 = 343, of which 87 remain.
        assert_eq!(s[0].colors, [[128, 255, 87, 64]; 4]);
    }

    #[test]
    fn fourth_corner_guard_first_depth() {
        let (mut ram, m) = memory();
        let p = 0x1000usize;
        write_value(&mut ram, p, &8u16.to_le_bytes());
        write_value(&mut ram, p + 2, &1u16.to_le_bytes());
        write_value(&mut ram, p + 4, &0x100u32.to_le_bytes());
        for (i, (x, y)) in [(0i16, 0i16), (100, 0), (0, 100), (100, 100)].iter().enumerate() {
            write_value(&mut ram, p + 0x20 + 4 * i, &(x * 16).to_le_bytes());
            write_value(&mut ram, p + 0x22 + 4 * i, &(y * 16).to_le_bytes());
        }
        // Second matrix: point behind the camera, very negative depth.
        let mut behind = m;
        behind[3][2] = 30_000_000.0;
        behind[3][3] = -1.0;
        for line_value in &mut behind[..3] { line_value[3] = 0.0; }
        let mut s = Vec::new();
        packet_sprites_z(&Ram(&ram), &m, Some(&behind), p as u32, [128; 4], 0, &mut s);
        assert_eq!(s.len(), 1);
        let z = s[0].corners.map(|c| c[2] / c[3]);
        assert_eq!(z[..3], [Z_FRONT; 3]);
        assert!(z[3] < Z_FRONT);
    }

    #[test]
    fn full_veil_screen() {
        let key_value = [0, 0x3000, 0x3400, 128, 64, 256, 208, 16, 0];
        let v = filter_screen(key_value, [0x200, 0x100], [128, 128, 128, 64], 0x44, 0).unwrap();
        assert_eq!((v.corners[0], v.corners[3]), ([1791.5, 1839.5, 0.0, 1.0], [2303.5, 2255.5, 0.0, 1.0]));
        assert_eq!((v.uv[0], v.uv[3]), ([2.0 / 128.0, 1.0 / 64.0], [258.0 / 128.0, 209.0 / 64.0]));
        assert_eq!((v.tex0 >> 20 & 63, v.tex0 >> 26 & 15, v.tex0 >> 30 & 15, v.tex0 >> 37 & 0x3fff), (0x13, 7, 6, 0x3400));
        assert!(filter_screen(key_value, [0, 0], [128, 128, 128, 0], 0x44, 0).is_none());
    }

    #[test]
    fn mesh_cut_non_rejected() {
        let (mut ram, m) = memory();
        // An untextured triangle overflowing the outer area.
        let omd = 0x1000usize;
        write_value(&mut ram, omd + 4, &0x20u32.to_le_bytes());
        write_value(&mut ram, omd + 8, &0x80u32.to_le_bytes());
        write_value(&mut ram, omd + 16, &1u16.to_le_bytes());
        write_value(&mut ram, omd + 0x22, &1u16.to_le_bytes());
        for (i, k) in [0u16, 1, 2].iter().enumerate() { write_value(&mut ram, omd + 0x30 + 12 + 2 * i, &k.to_le_bytes()); }
        for (i, v) in [[0i16, 0, 0], [2500, 0, 0], [0, 100, 0]].iter().enumerate() {
            for (j, c) in v.iter().enumerate() { write_value(&mut ram, omd + 0x80 + 6 * i + 2 * j, &c.to_le_bytes()); }
        }
        let r = Ram(&ram);
        let count_item = |slice_value: bool, without_dos: bool| {
            let skin_value = Skin { blend_value: 0x48, tint: [128; 4], scroll: [0.0; 2], anime: None, points: 0, without_dos, double: None, matrix_z: None, slice_value };
            let mut s = Vec::new();
            packet_model(&r, &r, &m, omd as u32, &skin_value, 0, &mut s);
            s.len()
        };
        // Whole rejection; cut path: kept. (0,0) (2500,0) (0,100) is seen from the front.
        assert_eq!((count_item(false, false), count_item(true, false), count_item(true, true)), (0, 1, 1));
    }

    #[test]
    fn face_folded_per_game_screen() {
        let screen: M4 = [[1787.0, 0.0, 0.0, 0.0], [0.0, 2084.0, 0.0, 0.0], [2048.0, 2048.0, 0.0, 1.0], [0.0; 4]];
        // Ground under the camera: bottom of the image at 45 degrees, beyond 4096.
        let point = |x: f32, y: f32, z: f32| -> Homogeneous { [x * 1787.0 + z * 2048.0, y * 2084.0 + z * 2048.0, 0.0, z] };
        let face = |y: f32| Sprite { corners: [point(-50.0, y, 1.0), point(50.0, y, 1.0), point(-50.0, y, 1000.0), point(50.0, y, 1000.0)],
            uv: [[0.0; 2]; 4], colors: [[128; 4]; 4], repeat: true, tex0: 0, anime: None, blend_value: 0x44, emitter_value: 0, without_z: false, write_z: false, ident: 0, mist: Default::default() };
        let mut s = vec![face(100.0)];
        fold_back(&screen, 0, &mut s);
        assert!(!s.is_empty() && s.iter().all(|s| s.corners.iter().all(|c| c[3] >= 1.0 && (0.0..4096.0).contains(&(c[1] / c[3])))));
        // The cut edge (4132) comes back to 36.
        assert!(s.iter().any(|s| s.corners.iter().any(|c| (c[1] / c[3] - 36.0).abs() < 1.0)));
        // Ordinary field: nothing changes.
        let mut calm = vec![face(100.0)];
        fold_back(&[[512.0, 0.0, 0.0, 0.0], [0.0, 512.0, 0.0, 0.0], [2048.0, 2048.0, 0.0, 1.0], [0.0; 4]], 0, &mut calm);
        assert_eq!((calm.len(), calm[0].corners), (1, face(100.0).corners));
    }

    #[test]
    fn emitter_frame_outside() {
        let view_value: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        assert!(!outside_view(&view_value, [0.0, 0.0, 100.0, 1.0], 1000.0, 10.0, 10.0));
        assert!(outside_view(&view_value, [0.0, -80.0, 100.0, 1.0], 1000.0, 10.0, 10.0)); // above the frame
        assert!(!outside_view(&view_value, [0.0, -60.0, 100.0, 1.0], 1000.0, 10.0, 10.0)); // cuts the edge
        assert!(outside_view(&view_value, [0.0, 0.0, -20.0, 1.0], 1000.0, 10.0, 10.0)); // behind
        assert!(outside_view(&view_value, [0.0, 0.0, 100.0, 1.0], 50.0, 10.0, 10.0)); // too far
        assert!(!outside_view(&view_value, [0.0, 0.0, 100.0, 1.0], -1.0, 10.0, 10.0)); // no limit
    }
}
