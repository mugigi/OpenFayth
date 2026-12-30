//! Characters and 3D objects of the game, by GPU skinning, in two steps.
//!
//! GAME thread: `reading` reads the EE RAM and returns an owned `CharactersState` (pose, light, visibility
//! of each drawn actor, plus the new models and textures, once only).
//! ENGINE thread: `CharacterGpu::prepare` sends to the GPU, `CharacterGpu::draw_value` adds the draws to the
//! open pass. EACH `CharactersState` must go through `prepare`, in order (the new items appear there only once).
//!
//! Origins (PAL decompilation ffxdecomp): actor list `Ch_DrawMain`, parameters per actor
//! `Ch_DrawSetPacketParams` (ch_10AD70.c:846), lights `Sg_LightSetChr` (sg_106440.c:154), batches
//! `Ch_CreateVu1Packet` (chr_10EA50.c), skin `Apply_Envelope` (ch_1074A8.c:296). Nothing is read from the
//! packets or from the deformed vertex banks, except the CLOTH vertices (braid, dresses, belts):
//! `Sg_ClothStep` (ch_113FF8.c:425) simulates them in ent->positions, we read them back on each frame.

use crate::{map::Image, clip_matrix, Engine, FORMAT, DEPTH};
use ffx_assets::{resident::{palette_from_clut, Tex0}, texture::decode_rgba, vram::{bits_stream, is_indexed, PSM_T8, PSM_T8H}};
use ffx_models::{format::Model, skin::{influences, product, Mat4, IDENTITY}, buffers::{InfluenceGpu, MeshGpu, GROUP_AT_REPOS}};
use std::{collections::{HashMap, HashSet}, sync::Arc};

pub mod detailed;

// --- EE addresses (PAL decompilation, config/symbol_addrs.txt) ---
const ACTORS_POINTER_ADDRESS: u32 = 0x0030_0664; // g_ChrPool
const ACTORS_COUNT_ADDRESS: u32 = 0x0030_0668; // g_ChrPoolCount
const ADDRESS_ACTIVE_CLOTH: u32 = 0x0030_36a4; // EnableClothSystem
const ADDRESS_SITUATION_DRAWING: u32 = 0x0057_eaf8; // g_ChrDrawSituation
/// Camera View x Projection (world -> screen).
pub const CAMERA_ADDRESS: u32 = 0x0057_ea10;
const ADDRESS_DIRECTIONS_GLOBAL: u32 = 0x0030_35c0; // g_SgLightDir0..2
const ADDRESS_GLOBAL_COLORS: u32 = 0x0030_35f0; // g_SgLightColor0..2
const ADDRESS_GLOBAL_AMBIENT: u32 = 0x0030_3620; // g_SgLightAmbientColor

// --- `Chr` structure (include/ffx/types_chr.h), size 0x840 ---
const ACTOR_SIZE: u32 = 0x840;
const ACTORS_MAX: u32 = 64;
const ACTIVE_ACTOR: u32 = 0x02;
// Round shadow (Ch_DrawShadow 0x10c798, Ch_DrawSingleShadow 0x10b230).
const ADDRESS_MODE_SHADOW: u32 = 0x0057_eaea; // g_ChrShadowMode: 0 = the actor's own, otherwise forced + 1
const ACTOR_NORMAL_FLOOR: u32 = 0x80;
const ACTOR_HEIGHT_FLOOR: u32 = 0x178; // groundY
const ACTOR_HEIGHT_SHADOW: u32 = 0x188;
const ACTOR_MODE_SHADOW: u32 = 0x18f;
const ACTOR_TYPE_MOVEMENT: u32 = 0x192;
const ACTOR_THICKNESS: u32 = 0x4f0;
const ACTOR_BOTTOM: u32 = 0x6a0;
const SHADOW_FLAG: u64 = 1 << 36;
/// Actor whose back faces are rejected (Ch_PacketSetCull), except for two-sided sub-meshes.
const FLAG_REJECTION_FACES: u64 = 1 << 19;
/// Actor with an enlarged volume (Ch_Vu1SetClipmode).
const FLAG_VOLUME_WIDE: u64 = 1 << 35;
/// Half-opening of the volume (Sg_CalcViewClipMatrix): a face with a vertex outside it disappears whole.
const VOLUME: [f32; 2] = [500.0, 3000.0];
const UNDER_MESH_TWO_FACES: u8 = 4;
/// "Two-sided" flag carried by the part byte of a vertex.
const MARK_TWO_FACES: u8 = 0x80;
// Reflection (second VU1 pass, vu1_prog1.vsm L_0aa8; Ch_PacketBuildSpecLight 0x10f818).
const UNDER_MESH_REFLECTION: u8 = 8;
const MARK_REFLECTION: u8 = 0x40;
const FORBIDDEN_REFLECTION_ADDRESS: u32 = 0x0030_36a7; // g_ChrDrawDisableSpec
const ADDRESS_REFLECTION_FORCE: u32 = 0x0030_36a6; // g_ChrDrawFourceSpec
const ACTOR_PARAMETERS: u32 = 0x1d0; // ChrParam
const PARAMETER_SIZE_REFLECTION: u32 = 0x58;
const PARAMETER_COEFF_REFLECTION: u32 = 0x5c;
const PARAMETER_COLOR_REFLECTION: u32 = 0x60; // r, g, b, a
const TWEEN_EFFECT: u32 = 6;
const ADDRESS_TEXTURE_REFLECTION: u32 = 0x0057_f7b0; // g_ChrSpecularInfo (TEX0 at +0x18)
const ADDRESS_IMAGE_REFLECTION: u32 = 0x0057_f6d0; // g_ChrSpecularImageUpload
const ADDRESS_PALETTE_REFLECTION: u32 = 0x0057_f740; // g_ChrSpecularClutUpload
const MODE_SHADOW_ROUND: u8 = 1;
// Projected shadow (Ch_DrawSetPacketParams ch_10AD70.c:905-940): modes 2 (vertical) and 3 (grazing light);
// the mesh is flattened by sceVu0DropShadowMatrix onto the plane y = -1/3, in opaque solid colour.
const MODE_VERTICAL_SHADOW: u8 = 2;
const MODE_SHADOW_DIRECTED: u8 = 3;
const PLAN_SHADOW_Y: f32 = -3.0; // plan b.y = 1
const FRAMED_SHADOW_ADDRESS: u32 = 0x0057_eaeb; // g_ChrShadowSemi: one line out of two (SCANMSK)
const SHADOW_COLOR_ADDRESS: u32 = 0x0057_eaec; // g_ChrShadowColor r, g, b
const AZIMUTH_SHADOW_ADDRESS: u32 = 0x0057_eaf0; // g_ChrShadowDirAngle, degres
const ELEVATION_SHADOW_ADDRESS: u32 = 0x0057_eaf4; // g_ChrShadowDirElev, degres
const ACTOR_AZIMUTH_SHADOW: u32 = 0x6e4; // shadowDirH, 0 = global
const SEGMENTS_SHADOW: usize = 12;
/// GS alpha of the centre of a shadow (edge: 0).
const ALPHA_SHADOW: f32 = 104.0;
const SHADOWS_MAX: usize = ACTORS_MAX as usize;
const ACTOR_TINT: u32 = 0xc0; // shadeEffect R,G,B
const ACTOR_MASKING: u32 = 0x18c; // hideFlags
const ACTOR_SITUATION: u32 = 0x193; // drawSituation
const ACTOR_LIGHTS_CLEAN: u32 = 0x194; // bits 0-2: light k, bit 3: ambient
pub(crate) const ACTOR_FLAGS: u32 = 0x1a0;
const ACTOR_PARTS: u32 = 0x1c8; // ChrEnt[modelCount]
const ACTOR_MODEL: u32 = 0x1cc; // ChrHdr (header of the M model)
const ACTOR_MATRIX: u32 = 0x1f0; // rootBone.matrix10 (with scale)
const ACTOR_ROTATION: u32 = 0x230; // rootBone.matrix50 (rotation only)
const ACTOR_OS: u32 = 0x320; // ChrSlot[]
const ACTOR_TWEENS: u32 = 0x328; // FloatTween[7] of 12 bytes: tint R,G,B, alpha, scale, linked scale
const ACTOR_COLORS_LIGHT: u32 = 0x380;
const ACTOR_DIRECTIONS_LIGHT: u32 = 0x3c0;
const ACTOR_DEPTH: u32 = 0x6e0; // drawOrderZ
const OS_SIZE: u32 = 0x140;
const OS_MATRIX: u32 = 0x90;
const OS_SCALE: u32 = 0x110;
/// Tidus (actor 1): a disc movement (file 822, sword raised at Besaid) flattens the bone of the corner of the mouth, and the
/// teeth pierce the cheek, on PS2 too. The bone then goes back to its rest place relative to the head.
const TIDUS: u16 = 1;
const OS_HEAD: u16 = 61;
const OS_CORNER_MOUTH: u16 = 64;
const CORNER_MOUTH_REPOS: Mat4 = [[0.99458, -0.10412, -0.00077, 0.0], [0.10412, 0.99458, 0.00077, 0.0], [0.00068, -0.00084, 0.99489, 0.0], [400.0, 150.0, 0.0, 1.0]];

/// Matrix of a bone, corner of the mouth flattened corrected.
fn os_matrix(ram: &[u8], actor: u32, os_ram: u32, o: u16) -> Mat4 {
    let os = |o: u16| os_ram + o as u32 * OS_SIZE;
    if o == OS_CORNER_MOUTH && u16_(ram, actor) == TIDUS && f32_(ram, os(o) + OS_SCALE + 8) == 0.0 {
        return product(&CORNER_MOUTH_REPOS, &matrix_(ram, os(OS_HEAD) + OS_MATRIX));
    }
    matrix_(ram, os(o) + OS_MATRIX)
}
const PART_SIZE: u32 = 0x30;
const PART_ALPHA: u32 = 0x14;
const HIDDEN_PART: u32 = 0x18;
const PART_NORMALS: u32 = 0x04; // ChrEnt: normals (vec4)
const PART_POSITIONS: u32 = 0x08; // ChrEnt: positions (vec4 per vertex)
/// The cloth is simulated when these two flags are set (bits 21 and 22).
pub(crate) const CLOTH_FLAGS: u64 = (1 << 21) | (1 << 22);
// Cloth groups (part header +0x18 count, +0x1c table; step 0x24).
const PART_HEADER_SIZE: u32 = 0x28;
const CLOTH_COUNT_GROUPS: u32 = 0x18;
const CLOTH_GROUPS: u32 = 0x1c;
const CLOTH_GROUP_SIZE: u32 = 0x24;
const PINNED_COUNT_GROUP: u32 = 0x00; // s16 h0
const INDICES_GROUP: u32 = 0x08; // u16[]: pins then simulated vertices
const VERTICES_COUNT_GROUP: u32 = 0x1c; // s16 h1C
/// Actor flags that exclude the drawing (Ch_DrawMain: bits 13 and 37).
const FLAGS_NON_DRAW: u64 = (1 << 13) | (1 << 37);

// --- Actor textures ---
const ACTOR_LINKS_TEXTURE: u32 = 0x6ec; // ChrTextureInfo[] of 32 bytes
const ACTOR_TABLE_PALETTES: u32 = 0x6f0;
const ACTOR_COUNT_PALETTES: u32 = 0x6f4;
const ACTOR_TABLE_IMAGES: u32 = 0x6f8;
const ACTOR_COUNT_IMAGES: u32 = 0x6fc;
const ACTOR_COUNT_LINKS: u32 = 0x700;
const LINK_SIZE: u32 = 32;
const LINK_TEX0: u32 = 0x18;
const LINK_BLEND: u32 = 0x11; // alphaMode: low half of the ALPHA register
const ADDITIVE_BLEND: u8 = 0x48; // Cs x As + Cd
const SENDING_SIZE: u32 = 112;
const SENDING_SOURCE: u32 = 96;
const SENDING_SLOT: u32 = 106;
const SENDING_BLOCKS: u32 = 102;
// --- Animated textures (chr_texanim_draw): small pictures stuck on the actor's texture ---
const ACTOR_TEXTURE_ANIMATED: u32 = 0x708; // header, 0 = none
const ACTOR_RANK_ANIMATION: u32 = 0x70c;
const FLAG_TEXTURE_ANIMATED: u64 = 1 << 40;
const ANIMATIONS_ADDRESS: u32 = 0x0078_d898; // g_TexAnimSlots[64]
const ANIMATION_SIZE: u32 = 0x30;
const CHANNEL_SIZE: u32 = 0x34;
/// Mode in which the game writes into the base texture itself (scrolling).
const CHANNEL_SCROLLING: u16 = 3;

/// Bases that the battle modules give to `Ch_TextureSetImageBase` and `Ch_TextureSetClutBase`.
const BASE_IMAGES_MODULES: u32 = 0x3c00;
const BASE_PALETTES_MODULES: u32 = 0x2ee0;
/// Slot of a send not yet placed in VRAM: the RAM data is valid, nothing to compare.
const SLOT_NON_ALLOCATE: u32 = 0x3fff;

// --- GLES 3.0 limits (uniform <= 16 KiB per binding); same values in characters.wgsl ---
const MATRICES_PER_BATCH: usize = 255;
const PARTS_MAX: usize = 64;
const COLORS_MAX: usize = 32;
const BATCH_STEP: u64 = 16_384;
const PALETTE_SIZE: u64 = (MATRICES_PER_BATCH * 64) as u64;
/// Simulated vertices (cloth) per actor; 350 at most measured (Yuna).
const SIMULATED_MAX: usize = 700;
const VEC4_HEAD: usize = 4 + 4 * PARTS_MAX + COLORS_MAX + 3;
const VEC4_INSTANCE: usize = VEC4_HEAD + SIMULATED_MAX;
/// Number of frames without use before a model or texture is freed.
const LIFE_DURATION: u64 = 300;
/// Same thing as long as the map stays the same: an actor that leaves the screen and comes back is not rebuilt.
const DURATION_ON_MAP: u64 = 4500;
/// Memory of the texture arrays beyond which the least recent ones go.
const ARRAYS_MAX: u64 = 32 << 20;
/// Memory of the decoded textures beyond which the least recent ones go. The eyes, the brows and the mouth of a face move
/// separately: every mix of them is a whole texture, and a long scene shows hundreds.
const TEXTURES_MAX: u64 = 32 << 20;
/// With a texture pack, a texture that comes back is read from the disk again: more are kept.
const TEXTURES_MAX_PACK: u64 = 256 << 20;
/// Pictures during which a texture is never freed for lack of room: the engine may still be drawing it.
const RECENT: u64 = 30;

// ------------------------------------------------------------------ RAM reads

fn slice_value(ram: &[u8], address_value: u32, n: usize) -> Option<&[u8]> {
    let o = crate::place(address_value);
    ram.get(o..o + n)
}
fn u8_(ram: &[u8], a: u32) -> u8 { slice_value(ram, a, 1).map_or(0, |b| b[0]) }
fn u16_(ram: &[u8], a: u32) -> u16 { slice_value(ram, a, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) }
fn u32_(ram: &[u8], a: u32) -> u32 { slice_value(ram, a, 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }
fn u64_(ram: &[u8], a: u32) -> u64 { u32_(ram, a) as u64 | (u32_(ram, a.wrapping_add(4)) as u64) << 32 }
fn f32_(ram: &[u8], a: u32) -> f32 { f32::from_bits(u32_(ram, a)) }
fn vec4_(ram: &[u8], a: u32) -> [f32; 4] { std::array::from_fn(|i| f32_(ram, a.wrapping_add(4 * i as u32))) }
fn matrix_(ram: &[u8], a: u32) -> Mat4 {
    let mut m = IDENTITY;
    if let Some(b) = slice_value(ram, a, 64) {
        for (i, v) in b.chunks_exact(4).enumerate() { m[i / 4][i % 4] = f32::from_le_bytes(v.try_into().unwrap()); }
    }
    m
}
/// Pointer of a model header in RAM: relocated address, or relative to M.
fn target_model(m: u32, v: u32) -> u32 {
    if (v & 0x01ff_ffff) >= (m & 0x01ff_ffff) { v } else { m.wrapping_add(v) }
}

/// One step of a fast fingerprint (not cryptographic).
#[inline(always)]
pub(crate) fn blend_value(h: u64, word_value: u64) -> u64 { (h.rotate_left(5) ^ word_value).wrapping_mul(0x517c_c1b7_2722_0a95) }

/// Fast fingerprint by 8-byte words, four independent lanes so as not to wait on each multiplication.
pub(crate) fn fingerprint(h: u64, bytes_value: &[u8]) -> u64 {
    let word_value = |o: &[u8]| u64::from_le_bytes(o.try_into().unwrap());
    let mut files = [h, h ^ 0x9e37_79b9_7f4a_7c15, h ^ 0xc2b2_ae3d_27d4_eb4f, h ^ 0x1656_67b1_9e37_79f9];
    let mut blocks = bytes_value.chunks_exact(32);
    for b in &mut blocks {
        for (i, f) in files.iter_mut().enumerate() { *f = blend_value(*f, word_value(&b[8 * i..8 * i + 8])); }
    }
    let mut h = files.into_iter().fold(bytes_value.len() as u64, blend_value);
    let mut words_value = blocks.remainder().chunks_exact(8);
    for m in &mut words_value { h = blend_value(h, word_value(m)); }
    for &o in words_value.remainder() { h = blend_value(h, o as u64); }
    h
}

// ------------------------------------------------------------------ game thread

/// Model decoded once from the RAM, with the lists of what must be read per frame.
pub struct PlanModel {
    pub model: Model,
    /// Bones whose matrix is read (order of `InstanceState::os`).
    pub os: Vec<u16>,
    /// Vertices simulated by the cloth: (part, position index).
    pub simulated: Vec<(u8, u16)>,
    /// Distinct material indices (b2): one texture layer each.
    pub materials: Vec<u8>,
    /// Size of the TEX0 of each material (the uv depend on it).
    pub dimensions: Vec<(u32, u32)>,
    /// Distinct base colour indices (b1).
    pub colors: Vec<u8>,
    /// Watched RAM areas: the game's memory is reused from one scene to the next.
    zones: Vec<(u32, usize)>,
}

/// What is needed to draw an actor at this frame.
#[derive(Clone)]
pub struct InstanceState {
    /// Place in the game's actor list (identifies the instance from one frame to the next).
    pub actor: u32,
    pub model: u32,
    /// Texture of each material of the plan (0 = white).
    pub textures: Vec<u32>,
    pub os: Vec<Mat4>,
    pub object: Mat4,
    pub rotation: Mat4,
    /// Normal matrices, one per `Model::groups_normal`, as at the game's last recalculation (see
    /// `note_envelope`); `None`: recalculated on each frame, the current pose.
    pub normals: Option<Arc<Vec<Mat4>>>,
    /// Alpha of each part (0 = hidden).
    pub parts_value: Vec<f32>,
    /// Read positions of the `PlanModel::simulated` (empty: no cloth, the skin is enough).
    pub cloth: Vec<[f32; 4]>,
    /// Base colours 0..255 (material x actor tint), order of `PlanModel::colors`.
    pub colors: Vec<[f32; 4]>,
    /// Directions of the 3 lights in the world frame (sceVu0NormalLightMatrix).
    pub directions: Mat4,
    /// Colours of the 3 lights and the ambient one.
    pub light: [[f32; 4]; 4],
    /// Actor alpha (< 1: drawn after the opaques).
    pub alpha: f32,
    pub depth_value: i32,
    pub reject_faces: bool,
    /// Half-opening of the volume outside which the faces are removed.
    pub volume: f32,
    /// Additive materials (bit k: material k of the plan). They write depth like the opaques.
    pub additive: u32,
    /// Reflection: colour (0..255), size and coefficient; zero colour = no reflection.
    pub reflection: [f32; 3],
    pub reflection_size: f32,
    pub coeff_reflection: f32,
    pub projected_shadow: Option<ProjectedShadow>,
    /// Depth multiplier (1 = none): below 1, the actor goes behind an effect the game puts too far away.
    pub depth_scale: f32,
}

/// Silhouette of the mesh laid on the ground.
#[derive(Clone, Copy)]
pub struct ProjectedShadow {
    /// World -> world flattened onto the ground plane, along the light.
    pub flat_area: Mat4,
    /// Colour 0..1; w = 1: one line out of two.
    pub color_value: [f32; 4],
}

/// sceVu0DropShadowMatrix under parallel light: p' = p - l (n.p - 1) / (n.l), plane n.p = 1 with n = (0, b, 0).
pub fn flat_area_matrix(l: [f32; 3], b: f32) -> Option<Mat4> {
    let d = b * l[1];
    if d.abs() < 1e-6 { return None; }
    let mut m = IDENTITY;
    for j in 0..3 { m[1][j] -= b * l[j] / d; m[3][j] = l[j] / d; }
    Some(m)
}

/// Ch_IsShadowHidden: in battle, the game may remove all round shadows.
fn shadow_hidden_round(ram: &[u8], actor: u32) -> bool {
    (u8_(ram, BATTLE_STATE_ADDRESS) != 0 || u8_(ram, ADDRESS_REQUEST_BATTLE) != 0)
        && !matches!(u8_(ram, actor + ACTOR_TYPE_MOVEMENT), 2 | 3) && u8_(ram, ADDRESS_HIDDEN_SHADOWS) != 0
}

/// Shadow mode of an actor. Round one hidden: Ch_DrawSetPacketParams replaces it with the directed shadow.
fn mode_shadow(ram: &[u8], actor: u32) -> u8 {
    if shadow_hidden_round(ram, actor) { return MODE_SHADOW_DIRECTED; }
    match u8_(ram, ADDRESS_MODE_SHADOW) { 0 => u8_(ram, actor + ACTOR_MODE_SHADOW), impose => impose - 1 }
}

fn reading_projected_shadow(ram: &[u8], actor: u32) -> Option<ProjectedShadow> {
    let mode = mode_shadow(ram, actor);
    let light = match mode {
        MODE_VERTICAL_SHADOW => [0.0, -1.0, 0.0],
        MODE_SHADOW_DIRECTED => {
            // Sg_CreateVectorFromHV.
            let azimuth = match u32_(ram, actor + ACTOR_AZIMUTH_SHADOW) { 0 => u32_(ram, AZIMUTH_SHADOW_ADDRESS), a => a };
            let (a, b) = ((azimuth as i32 as f32).to_radians(), (u32_(ram, ELEVATION_SHADOW_ADDRESS) as i32 as f32).to_radians());
            [a.sin() * b.cos(), b.sin(), a.cos() * b.cos()]
        }
        _ => return None,
    };
    let color_value = std::array::from_fn(|i| if i < 3 { u8_(ram, SHADOW_COLOR_ADDRESS + i as u32) as f32 / 255.0 }
        else if u8_(ram, FRAMED_SHADOW_ADDRESS) != 0 { 1.0 } else { 0.0 });
    Some(ProjectedShadow { flat_area: flat_area_matrix(light, PLAN_SHADOW_Y)?, color_value })
}

/// Round shadow laid on the ground under an actor.
#[derive(Clone)]
pub struct ShadowState {
    /// (x of the actor's base, ground height, z of the base).
    pub base: [f32; 3],
    /// Ground normal (upwards: negative y).
    pub normal: [f32; 3],
    pub radius_value: f32,
    pub height_value: f32,
    /// Opacity at the centre, 0..1.
    pub alpha: f32,
}

/// Texture not yet decoded: bytes copied from the RAM, decoded on the engine thread.
#[derive(Clone)]
pub struct TextureRaw { tex0: Tex0, tcc: bool, palette: Vec<u8>, image: Vec<u8>, layers_value: Vec<Layer<Vec<u8>>> }

impl TextureRaw {
    pub fn decode(&self) -> Option<Image> {
        decode_texture(&SourceTexture { tex0: self.tex0, tcc: self.tcc, palette: &self.palette, image: &self.image,
            layers_value: self.layers_value.iter().map(|c| Layer { x: c.x, y: c.y, width_value: c.width_value, texels: &c.texels[..] }).collect() })
    }

    /// Pack image for this texture: name, and layers still to be laid on it (composed image absent from the pack).
    pub fn pack_name(&self, pack: &ffx_packs::Pack) -> Option<(ffx_packs::Name, Vec<([usize; 4], Vec<[u8; 4]>)>)> {
        let t = &self.tex0;
        if !is_indexed(t.psm) { return None; }
        let palette = palette_from_clut(t, &self.palette)?;
        let mut indices: Vec<u8> = if matches!(t.psm, PSM_T8 | PSM_T8H) { self.image.clone() } else { self.image.iter().flat_map(|b| [b & 15, b >> 4]).collect() };
        if indices.len() != t.width_value * t.height_value { return None; }
        let find_value = |indices: &[u8]| pack.find_value(&ffx_packs::Texture { psm: t.psm, width_value: t.width_value, height_value: t.height_value, indices, palette: &palette }, &[[0, 0, t.width_value, t.height_value]]).map(|n| n.0);
        if self.layers_value.is_empty() { return Some((find_value(&indices)?, vec![])); }
        let nu = indices.clone();
        let mut poses = vec![];
        for c in &self.layers_value {
            let h = c.texels.len() / c.width_value;
            if c.x + c.width_value > t.width_value || c.y + h > t.height_value { continue; }
            for (rank, line_value) in c.texels.chunks_exact(c.width_value).enumerate() {
                let start_data = (c.y + rank) * t.width_value + c.x;
                indices[start_data..start_data + c.width_value].copy_from_slice(line_value);
            }
            let rgba = c.texels.iter().map(|&i| { let mut p = palette[i as usize % palette.len()]; if !self.tcc { p[3] = 128; } p }).collect();
            poses.push(([c.x, c.y, c.width_value, h], rgba));
        }
        if let Some(n) = find_value(&indices) { return Some((n, vec![])); }
        Some((find_value(&nu)?, poses))
    }
}

/// Owned data of an image, to be handed to the engine thread.
pub struct CharactersState {
    pub camera: Mat4,
    pub screen: [f32; 2],
    pub new_models: Vec<(u32, Arc<PlanModel>)>,
    pub textures_new: Vec<(u32, TextureRaw)>,
    /// Actors off the screen, prepared in advance: model, textures.
    pub planned: Vec<(u32, Vec<u32>)>,
    pub models_freed: Vec<u32>,
    pub textures_freed: Vec<u32>,
    pub instances: Vec<InstanceState>,
    /// Common reflection texture, sent when it changes.
    pub texture_reflection: Option<Arc<Image>>,
    pub shadows_value: Vec<ShadowState>,
    /// Round shadows laid after the whole scenery (Ch_IsShadowDrawDeferred), otherwise between the two halves.
    pub shadows_after: bool,
}

struct ModelTracking { id: u32, fingerprint: u64, plan: Arc<PlanModel>, vu: u64 }

/// Game thread memory: models and textures already sent.
#[derive(Default)]
pub struct TrackingCharacters {
    image: u64,
    last_id: u32,
    /// Current map and the image where it appeared.
    map_value: (Option<u32>, u64),
    /// (actor, model) already prepared off the screen.
    planned: HashSet<(u32, u32)>,
    models: HashMap<u32, ModelTracking>,
    /// Key -> (number, last picture that used it, memory once decoded).
    textures: HashMap<u64, (u32, u64, u64)>,
    refuses: HashSet<(u32, u64)>,
    /// Last texture read per (model, material): kept when its send is no longer readable.
    last_value: HashMap<(u32, u8), u64>,
    reflection_key: u64,
    /// Frozen normals per actor (address).
    normals: HashMap<u32, NormalsActor>,
    detailed: detailed::Sent,
}

/// Normals of an actor: model, last pose if they are recalculated on each frame, frozen matrices otherwise.
struct NormalsActor { model: u32, os: Vec<Mat4>, frozen: Option<Arc<Vec<Mat4>>>, vu: u64 }

const ADDRESS_NORMALS_ALL: u32 = 0x0057_e9d8; // g_ChrGuiCalcNormal
const ADDRESS_NORMALS_REQUEST: u32 = 0x0057_e9dc; // g_ChrCalcNormalRequest
const NORMALS_ALWAYS: u32 = 1; // Ch_SetCalcNorm
const NORMALS_RESERVED: u32 = 8; // Ch_ReserveCalcNorm: one actor per frame
const NORMALS_IMMEDIATE: u32 = 0x10; // Ch_ReserveCalcNorm2

/// Actors whose normals the game has recalculated since the last read.
static RECOMPUTED: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
/// True: on the first view of an actor, its frozen normals are read back from RAM (state coming from the original game).
pub static NORMALS_IN_RAM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Flags of `Apply_Envelope` (0x107ec8): the game only recalculates a character's normals on request; in the meantime
/// its lighting keeps the old pose. Updates the flags like it does and notes the actor.
pub fn note_envelope(ram: &mut [u8], actor: u32) {
    let (flags_value, request_value) = (u32_(ram, actor + ACTOR_FLAGS), u32_(ram, ADDRESS_NORMALS_REQUEST));
    let reserve = flags_value & NORMALS_RESERVED != 0;
    if u32_(ram, ADDRESS_NORMALS_ALL) == 0 && flags_value & (NORMALS_ALWAYS | NORMALS_IMMEDIATE) == 0 && !(reserve && request_value != 0) { return; }
    let mut write_value = |a: u32, v: u32| ram[a as usize & 0x01ff_ffff..][..4].copy_from_slice(&v.to_le_bytes());
    if reserve { write_value(ADDRESS_NORMALS_REQUEST, request_value.wrapping_sub(1)); }
    write_value(actor + ACTOR_FLAGS, flags_value & !(NORMALS_RESERVED | NORMALS_IMMEDIATE));
    let mut r = RECOMPUTED.lock().unwrap();
    if !r.contains(&actor) { r.push(actor); }
}

/// Normal matrices of a model for a pose (`os` in the order of `PlanModel::os`).
fn palette_normals(plan: &PlanModel, os: &[Mat4]) -> Vec<Mat4> {
    let de = |o: u16| plan.os.binary_search(&o).map_or(IDENTITY, |k| os[k]);
    let mut inverses: HashMap<u16, Mat4> = HashMap::new();
    plan.model.groups_normal.iter().map(|g| product(&de(g.os), inverses.entry(g.os_ref).or_insert_with(|| inverse_rigid(&de(g.os_ref))))).collect()
}

/// Direct frame carried by two non-parallel directions.
fn frame_of_reference(a: [f32; 3], b: [f32; 3]) -> Option<[[f32; 3]; 3]> {
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |v: [f32; 3]| { let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(); (n > 1e-6).then(|| v.map(|x| x / n)) };
    let (a, b) = (unit(a)?, unit(b)?);
    let c = cross(a, b);
    if c.iter().map(|x| x * x).sum::<f32>() < 0.02 { return None; }
    let c = unit(c)?;
    Some([a, cross(c, a), c])
}

/// Normal matrices recovered from the normals the game left in RAM: per bone, the rotation that takes the
/// rigid normals of the file to those of the bank. Bone without rigid normal: current pose.
fn ram_normals(ram: &[u8], actor: u32, plan: &PlanModel, os: &[Mat4]) -> Vec<Mat4> {
    let inputs = u32_(ram, actor + ACTOR_PARTS);
    let mut pairs_value: HashMap<(u16, u16), Vec<([f32; 3], [f32; 3])>> = HashMap::new();
    for (p, vertices) in influences(&plan.model, true).iter().enumerate() {
        let bank = u32_(ram, inputs + p as u32 * PART_SIZE + PART_NORMALS);
        for (v, list_value) in vertices.iter().enumerate() {
            let [i] = list_value.as_slice() else { continue };
            let g = &plan.model.groups_normal[i.group as usize];
            let n = vec4_(ram, bank + 16 * v as u32);
            pairs_value.entry((g.os, g.os_ref)).or_default().push((i.local, [n[0], n[1], n[2]]));
        }
    }
    let found_value: HashMap<(u16, u16), Mat4> = pairs_value.into_iter().filter_map(|(key_value, v)| {
        let (l0, n0) = v[0];
        let (de, to_value) = v[1..].iter().find_map(|&(l, n)| Some((frame_of_reference(l0, l)?, frame_of_reference(n0, n)?)))?;
        let mut m = IDENTITY;
        for i in 0..3 { for j in 0..3 { m[i][j] = (0..3).map(|k| de[k][i] * to_value[k][j]).sum(); } }
        Some((key_value, m))
    }).collect();
    plan.model.groups_normal.iter().zip(palette_normals(plan, os)).map(|(g, m)| found_value.get(&(g.os, g.os_ref)).copied().unwrap_or(m)).collect()
}

/// Normals to draw for an actor: `None` if they follow the pose.
fn normals_actor(ram: &[u8], tracking: &mut HashMap<u32, NormalsActor>, actor: u32, model: u32, plan: &PlanModel, os: &[Mat4], recompute: bool, image: u64) -> Option<Arc<Vec<Mat4>>> {
    let always_value = u32_(ram, actor + ACTOR_FLAGS) & NORMALS_ALWAYS != 0 || u32_(ram, ADDRESS_NORMALS_ALL) != 0;
    if tracking.get(&actor).is_some_and(|n| n.model != model) { tracking.remove(&actor); }
    if always_value {
        let n = tracking.entry(actor).or_insert_with(|| NormalsActor { model, os: Vec::new(), frozen: None, vu: image });
        (n.frozen, n.vu) = (None, image);
        n.os.clear();
        n.os.extend_from_slice(os);
        return None;
    }
    if recompute { tracking.insert(actor, NormalsActor { model, os: Vec::new(), frozen: Some(Arc::new(palette_normals(plan, os))), vu: image }); }
    if !tracking.contains_key(&actor) {
        if !NORMALS_IN_RAM.load(std::sync::atomic::Ordering::Relaxed) { return None; }
        tracking.insert(actor, NormalsActor { model, os: Vec::new(), frozen: Some(Arc::new(ram_normals(ram, actor, plan, os))), vu: image });
    }
    let n = tracking.get_mut(&actor).unwrap();
    n.vu = image;
    if n.frozen.is_none() { n.frozen = Some(Arc::new(palette_normals(plan, &n.os))); }
    n.frozen.clone()
}

/// `Ch_DrawMainSituation(situation)`: a spell script makes the actors it put in this situation draw themselves.
pub const CH_DRAW_MAIN_SITUATION: u32 = 0x0010_3788;
/// Situations requested by the scripts, one bit per byte value (-1 = 255): [last frame, current frame].
static SITUATIONS: std::sync::Mutex<[[u64; 4]; 2]> = std::sync::Mutex::new([[0; 4]; 2]);

pub fn note_situation(situation: u32) {
    let s = situation as u8 as usize;
    SITUATIONS.lock().unwrap()[1][s / 64] |= 1 << (s % 64);
}

/// End of the game's frame.
pub fn clot_situations() {
    let mut s = SITUATIONS.lock().unwrap();
    s[0] = std::mem::take(&mut s[1]);
}

fn situation_requested(situation: u8) -> bool {
    let s = situation as usize;
    SITUATIONS.lock().unwrap()[0][s / 64] >> (s % 64) & 1 != 0
}

/// Reason why the game does not draw an active actor (`None` = draws).
pub fn reason_masking(ram: &[u8], actor: u32) -> Option<&'static str> {
    if u8_(ram, actor + ACTOR_MASKING) != 0 { return Some("hideFlags"); }
    if u64_(ram, actor + ACTOR_FLAGS) & FLAGS_NON_DRAW != 0 { return Some("flags 13/37"); }
    if f32_(ram, actor + ACTOR_TWEENS + 3 * 12) == 0.0 { return Some("zero alpha"); }
    let situation = u8_(ram, actor + ACTOR_SITUATION);
    if situation != u8_(ram, ADDRESS_SITUATION_DRAWING) && !situation_requested(situation) { return Some("situation"); }
    None
}

/// Fingerprint of the stable areas of a model in RAM (header, part table, vertices, groups).
pub(crate) fn fingerprint_zones(ram: &[u8], zones: &[(u32, usize)]) -> u64 {
    zones.iter().fold(0x9e37_79b9_7f4a_7c15, |h, &(a, n)| fingerprint(h, slice_value(ram, a, n).unwrap_or(&[])))
}

pub(crate) fn zones_model(ram: &[u8], m: u32) -> Vec<(u32, usize)> {
    let parts_value = u16_(ram, m + 6).min(PARTS_MAX as u16) as u32;
    let table = target_model(m, u32_(ram, m + 0x10));
    let step = ffx_models::format::part_header_step(u16_(ram, m + 4)) as u32;
    let mut zones = vec![(m, 0x30), (table, (parts_value * step) as usize)];
    for p in [0, parts_value.saturating_sub(1)] {
        zones.push((target_model(m, u32_(ram, table + p * step + 8)), 96));
    }
    zones.push((target_model(m, u32_(ram, m + 0x14)), 96));
    zones
}

/// Indices of the cloth groups: [h0, h1C[ are simulated (`pinned` false), [0, h1C[ are all the
/// vertices the simulation reads in ent->positions (the first h0 are pins).
pub(crate) fn vertices_cloth(ram: &[u8], m: u32, model: &Model, pinned: bool) -> Vec<(u8, u16)> {
    let table = target_model(m, u32_(ram, m + 0x10));
    let mut seen_value = HashSet::new();
    let mut list_value = Vec::new();
    if ffx_models::format::part_header_step(u16_(ram, m + 4)) as u32 != PART_HEADER_SIZE { return list_value; } // old models: no cloth
    for (p, part) in model.parts_value.iter().enumerate().take(PARTS_MAX) {
        let header = table + p as u32 * PART_HEADER_SIZE;
        let count_data = u16_(ram, header + CLOTH_COUNT_GROUPS).min(64) as u32;
        if count_data == 0 { continue; }
        let groups = target_model(m, u32_(ram, header + CLOTH_GROUPS));
        for g in 0..count_data {
            let group = groups + g * CLOTH_GROUP_SIZE;
            let start_data = if pinned { 0 } else { (u16_(ram, group + PINNED_COUNT_GROUP) as i16).max(0) as u32 };
            let end_value = (u16_(ram, group + VERTICES_COUNT_GROUP) as i16).max(0) as u32;
            let indices = target_model(m, u32_(ram, group + INDICES_GROUP));
            for k in start_data..end_value {
                let v = u16_(ram, indices + 2 * k);
                if v < part.vertices_count && seen_value.insert((p, v)) { list_value.push((p as u8, v)); }
            }
        }
    }
    list_value
}

/// TEX0 of material b2 of an actor (0 = no link).
fn tex0_material(ram: &[u8], actor: u32, b2: u8) -> u64 {
    let links = u32_(ram, actor + ACTOR_LINKS_TEXTURE);
    if links == 0 || b2 as u32 >= u32_(ram, actor + ACTOR_COUNT_LINKS) { return 0; }
    u64_(ram, links + b2 as u32 * LINK_SIZE + LINK_TEX0)
}

/// Size of the textures of each material: it sets the scale of the mesh's texture coordinates.
fn dimensions_materials(ram: &[u8], actor: u32, materials: &[u8]) -> Vec<(u32, u32)> {
    materials.iter().map(|&b2| {
        let t = Tex0::from_u64(tex0_material(ram, actor, b2));
        (t.width_value.max(1) as u32, t.height_value.max(1) as u32)
    }).collect()
}

fn plan_model(ram: &[u8], actor: u32, m: u32) -> Option<PlanModel> {
    let model = match Model::decode_ram(ram, m) {
        Ok(model) => model,
        Err(e) => { eprintln!("ENGINE model 0x{:x} (0x{m:x}) rejected, character invisible: {e:?}", u16_(ram, actor)); return None; }
    };
    let mut os: Vec<u16> = model.parts_value.iter().map(|p| p.os)
        .chain(model.groups_position.iter().flat_map(|g| [g.os, g.os_ref]))
        .chain(model.groups_normal.iter().flat_map(|g| [g.os, g.os_ref])).collect();
    os.sort_unstable();
    os.dedup();
    let inputs = || model.parts_value.iter().flat_map(|p| p.under_meshes.iter()).filter(|s| !s.strips.is_empty());
    let mut materials: Vec<u8> = inputs().map(|s| s.bytes_material[1]).collect();
    let mut colors: Vec<u8> = inputs().map(|s| s.bytes_material[0]).collect();
    materials.sort_unstable();
    materials.dedup();
    colors.sort_unstable();
    colors.dedup();
    colors.truncate(COLORS_MAX);
    let zones = zones_model(ram, m);
    let dimensions = dimensions_materials(ram, actor, &materials);
    let mut simulated = vertices_cloth(ram, m, &model, false);
    simulated.truncate(SIMULATED_MAX);
    Some(PlanModel { os, simulated, materials, dimensions, colors, zones, model })
}

/// RAM sources of a material texture: TEX0, image, palette.
struct SourceTexture<'a> { tex0: Tex0, tcc: bool, palette: &'a [u8], image: &'a [u8], layers_value: Vec<Layer<&'a [u8]>> }

/// 8-bit image piece laid on a texture: eyelids, mouth, shining wings.
#[derive(Clone)]
struct Layer<T> { x: usize, y: usize, width_value: usize, texels: T }

impl SourceTexture<'_> {
    fn to_owned_raw(&self) -> TextureRaw {
        TextureRaw { tex0: self.tex0, tcc: self.tcc, palette: self.palette.to_vec(), image: self.image.to_vec(),
            layers_value: self.layers_value.iter().map(|c| Layer { x: c.x, y: c.y, width_value: c.width_value, texels: c.texels.to_vec() }).collect() }
    }
}

/// Current layers for image `rank` of the actor, in the order the game lays them.
fn layers_value(ram: &[u8], actor: u32, rank: u16) -> Vec<Layer<&[u8]>> {
    let animation = u32_(ram, actor + ACTOR_RANK_ANIMATION);
    if u32_(ram, actor + ACTOR_TEXTURE_ANIMATED) == 0 || u64_(ram, actor + ACTOR_FLAGS) & FLAG_TEXTURE_ANIMATED == 0 || animation >= 64 { return vec![]; }
    let a = ANIMATIONS_ADDRESS + animation * ANIMATION_SIZE;
    let (header, work_value) = (u32_(ram, a), u32_(ram, a + 4));
    if header == 0 || work_value == 0 || u8_(ram, header) != 2 { return vec![]; }
    // Two formats: number of channels, first channel, table of the channels used.
    let (count_data, channels, table) = if u8_(ram, a + 0xd) == 1 {
        if u32_(ram, work_value + 0xd48) != 0 { return vec![]; }
        (u32_(ram, work_value).min(32), work_value + 8, work_value + 0xd08)
    } else {
        (u32_(ram, work_value + 0x400).min(8), work_value + 0x408, work_value + 0x5a8)
    };
    (0..count_data).filter_map(|i| {
        let c = channels + i * CHANNEL_SIZE;
        let source = u32_(ram, c);
        if u8_(ram, table + i) == 0xff || source == 0 || u16_(ram, c + 0x1e) != 0 || u16_(ram, c + 0x1c) == CHANNEL_SCROLLING || u16_(ram, c + 0x20) != rank { return None; }
        let [x, y, width_value, height_value] = [8, 0xa, 0xc, 0xe].map(|d| u16_(ram, c + d) as usize);
        if width_value == 0 { return None; }
        Some(Layer { x, y, width_value, texels: slice_value(ram, source + 0x20, width_value * height_value)? })
    }).collect()
}

/// Material link b2 -> entries of the send tables (image and palette in RAM), controlled slots.
fn source_texture(ram: &[u8], actor: u32, b2: u8) -> Option<SourceTexture<'_>> {
    let tex0 = Tex0::from_u64(tex0_material(ram, actor, b2));
    let slot = |p: (u32, u32), expected: u32| p.1 == expected || p.1 == SLOT_NON_ALLOCATE;
    let (image, palette) = sendings(ram, actor, b2)?;
    (slot(image, tex0.tbp) && slot(palette, tex0.cbp)).then(|| read_texture(ram, actor, b2, image.0, palette.0)).flatten()
}

/// Send entries (image, palette) of a material.
fn sendings(ram: &[u8], actor: u32, b2: u8) -> Option<((u32, u32), (u32, u32))> {
    if tex0_material(ram, actor, b2) == 0 { return None; }
    let link_value = u32_(ram, actor + ACTOR_LINKS_TEXTURE) + b2 as u32 * LINK_SIZE;
    // (entry, current slot)
    let sending = |table: u32, count_data: u32, index: u16| -> Option<(u32, u32)> {
        let t = u32_(ram, actor + table);
        if t == 0 || index as i32 >= u16_(ram, actor + count_data) as i16 as i32 { return None; }
        let e = t + index as u32 * SENDING_SIZE;
        Some((e, u16_(ram, e + SENDING_SLOT) as u32 & 0x3fff))
    };
    Some((sending(ACTOR_TABLE_IMAGES, ACTOR_COUNT_IMAGES, u16_(ram, link_value + 2))?, sending(ACTOR_TABLE_PALETTES, ACTOR_COUNT_PALETTES, u16_(ram, link_value))?))
}

fn read_texture(ram: &[u8], actor: u32, b2: u8, image: u32, palette: u32) -> Option<SourceTexture<'_>> {
    let raw_value = tex0_material(ram, actor, b2);
    let tex0 = Tex0::from_u64(raw_value);
    let bits = bits_stream(tex0.psm)? as usize;
    if tex0.width_value == 0 || tex0.height_value == 0 { return None; }
    let input_size = if tex0.cpsm <= 1 { 4 } else { 2 };
    let inputs = if !is_indexed(tex0.psm) { 0 } else if matches!(tex0.psm, PSM_T8 | PSM_T8H) || !tex0.csm2 { 256 } else { 16 };
    Some(SourceTexture {
        tex0, tcc: raw_value >> 34 & 1 != 0,
        palette: slice_value(ram, u32_(ram, palette + SENDING_SOURCE), inputs * input_size)?,
        image: slice_value(ram, u32_(ram, image + SENDING_SOURCE), tex0.width_value * tex0.height_value * bits / 8)?,
        layers_value: if tex0.psm == PSM_T8 { layers_value(ram, actor, u16_(ram, u32_(ram, actor + ACTOR_LINKS_TEXTURE) + b2 as u32 * LINK_SIZE + 2)) } else { vec![] },
    })
}

/// Decoded texture of an actor designated by its TEX0 (TBP and CBP), as an effect packet takes it back.
/// The battle modules move the textures (`Ch_TextureSetBase`) before making their copy: the TEX0 of the
/// materials then no longer matches, so we compare the send slots.
pub(crate) fn texture_tex0(ram: &[u8], actor: u32, tex0: u64) -> Option<Image> {
    const KEY: u64 = 0x3fff | 0x3fff << 37;
    let materials = || 0..u32_(ram, actor + ACTOR_COUNT_LINKS).min(64) as u8;
    if let Some(b2) = materials().find(|&b| tex0_material(ram, actor, b) & KEY == tex0 & KEY) { return decode_texture(&source_texture(ram, actor, b2)?); }
    let wanted = (tex0 as u32 & 0x3fff, (tex0 >> 37) as u32 & 0x3fff);
    // Placement one after the other from a base: sum of the sizes of the previous sends.
    let place = |table: u32, e: u32, base: u32| { let t = u32_(ram, actor + table); (0..(e - t) / SENDING_SIZE).fold(base, |p, k| p + u16_(ram, t + k * SENDING_SIZE + SENDING_BLOCKS) as u32) };
    materials().find_map(|b| {
        let (i, p) = sendings(ram, actor, b)?;
        let current = (i.1, p.1) == wanted;
        let base = || (place(ACTOR_TABLE_IMAGES, i.0, BASE_IMAGES_MODULES), place(ACTOR_TABLE_PALETTES, p.0, BASE_PALETTES_MODULES)) == wanted;
        (current || base()).then(|| decode_texture(&read_texture(ram, actor, b, i.0, p.0)?)).flatten()
    })
}

/// Attempts: per material, TBP:CBP of the TEX0, then current slots and send sizes (image, palette).
pub(crate) fn slots(ram: &[u8], actor: u32) -> String {
    (0..u32_(ram, actor + ACTOR_COUNT_LINKS).min(64) as u8).map(|b| {
        let t = tex0_material(ram, actor, b);
        let e = sendings(ram, actor, b).map_or("-".into(), |(i, p)| format!("{:x}/{:x}+{:x}/{:x}", i.1, u16_(ram, i.0 + SENDING_BLOCKS), p.1, u16_(ram, p.0 + SENDING_BLOCKS)));
        format!("[{b} {:x}:{:x} {e}]", t & 0x3fff, t >> 37 & 0x3fff)
    }).collect()
}

/// Reflection texture of the game (Ch_TextureSpecInitAll).
fn source_reflection(ram: &[u8]) -> Option<SourceTexture<'_>> {
    let raw_value = u64_(ram, ADDRESS_TEXTURE_REFLECTION + LINK_TEX0);
    let tex0 = Tex0::from_u64(raw_value);
    let bits = bits_stream(tex0.psm)? as usize;
    if raw_value == 0 || !is_indexed(tex0.psm) { return None; }
    let inputs = if matches!(tex0.psm, PSM_T8 | PSM_T8H) { 256 } else { 16 };
    Some(SourceTexture {
        tex0, tcc: raw_value >> 34 & 1 != 0,
        palette: slice_value(ram, u32_(ram, ADDRESS_PALETTE_REFLECTION + SENDING_SOURCE), inputs * if tex0.cpsm <= 1 { 4 } else { 2 })?,
        image: slice_value(ram, u32_(ram, ADDRESS_IMAGE_REFLECTION + SENDING_SOURCE), tex0.width_value * tex0.height_value * bits / 8)?,
        layers_value: vec![],
    })
}

/// Textures to free, least recent first, to come back under `max` bytes.
fn too_many(textures: &HashMap<u64, (u32, u64, u64)>, max: u64, image: u64) -> Vec<u64> {
    let mut total: u64 = textures.values().map(|t| t.2).sum();
    if total <= max { return Vec::new(); }
    let mut old: Vec<_> = textures.iter().filter(|(_, t)| image - t.1 >= RECENT).map(|(k, t)| (t.1, t.0, *k, t.2)).collect();
    old.sort_unstable();
    old.into_iter().take_while(|t| { let go = total > max; if go { total -= t.3; } go }).map(|t| t.2).collect()
}

/// Identity of a texture: register, whole palette and one row of texels out of 4 (eyes, mouth).
fn texture_key(s: &SourceTexture) -> u64 {
    let t = &s.tex0;
    let register_value = [t.tbp as u64, t.cbp as u64, t.psm as u64, t.width_value as u64, t.height_value as u64, s.tcc as u64];
    let mut h = register_value.iter().fold(0u64, |h, &v| fingerprint(h, &v.to_le_bytes()));
    h = fingerprint(h, s.palette);
    let line_value = (s.image.len() / t.height_value.max(1)).max(1);
    for l in s.image.chunks(line_value).step_by(4) { h = fingerprint(h, l); }
    for c in &s.layers_value {
        h = fingerprint(h, &((c.x as u64) << 32 | (c.y as u64) << 16 | c.width_value as u64).to_le_bytes());
        h = fingerprint(h, c.texels);
    }
    h
}

fn decode_texture(s: &SourceTexture) -> Option<Image> {
    let palette = if is_indexed(s.tex0.psm) { Some(palette_from_clut(&s.tex0, s.palette)?) } else { None };
    let mut image = std::borrow::Cow::Borrowed(s.image);
    for c in &s.layers_value {
        for (rank, line_value) in c.texels.chunks_exact(c.width_value).enumerate() {
            let start_data = (c.y + rank) * s.tex0.width_value + c.x;
            if c.x + c.width_value > s.tex0.width_value || c.y + rank >= s.tex0.height_value { continue; }
            image.to_mut()[start_data..start_data + c.width_value].copy_from_slice(line_value);
        }
    }
    let mut rgba = decode_rgba(&image, s.tex0.psm, s.tex0.width_value, s.tex0.height_value, palette.as_deref())?;
    // TCC = 0: the texture's alpha does not count (code 128 = opaque).
    if !s.tcc { rgba.chunks_exact_mut(4).for_each(|p| p[3] = 128); }
    Some(Image { width_value: s.tex0.width_value as u32, height_value: s.tex0.height_value as u32, rgba, key_value: Default::default(), name_value: None })
}

/// sceVu0NormalLightMatrix: directions towards the lights, normalised, stored in columns.
fn directions_matrix(l: [[f32; 4]; 3]) -> Mat4 {
    let t = l.map(|v| {
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let inverse = if n > 1e-12 { -1.0 / n } else { 0.0 };
        [v[0] * inverse, v[1] * inverse, v[2] * inverse]
    });
    let mut m = [[0.0; 4]; 4];
    for i in 0..3 { m[i] = [t[0][i], t[1][i], t[2][i], 0.0]; }
    m[3][3] = 1.0;
    m
}

/// Stadium entrance in Zanarkand: the game's own data puts the water curtain of the gate far behind the people who walk through
/// it, so they stay sharp in front of it (same picture with the original renderer). Past the threshold, where the walkway
/// becomes flat, their depth goes between the painted corridor (3390) and the curtain (15 500), order among them kept.
const STADIUM_MAP: u32 = 10308;
const STADIUM_THRESHOLD: f32 = 805.0;
const STADIUM_SCALE: f32 = 0.46;
fn depth_scale(map: Option<u32>, position: [f32; 4]) -> f32 {
    if map == Some(STADIUM_MAP) && position[2] < STADIUM_THRESHOLD { STADIUM_SCALE } else { 1.0 }
}

/// Tint of an actor (Ch_DrawCalcShade).
fn tint_actor(ram: &[u8], actor: u32) -> [f32; 3] {
    let tween = |k: u32| f32_(ram, actor + ACTOR_TWEENS + 12 * k);
    let scale_value = tween(4) * if u32_(ram, ADDRESS_ACTIVE_CLOTH) != 0 { tween(5) } else { 1.0 };
    std::array::from_fn(|c| tween(c as u32) * scale_value * f32_(ram, actor + ACTOR_TINT + 4 * c as u32))
}

/// Additive materials (bit k: material k of the plan).
fn additive_materials(ram: &[u8], actor: u32, plan: &PlanModel) -> u32 {
    plan.materials.iter().enumerate().take(COLORS_MAX)
        .filter(|(_, &b2)| tex0_material(ram, actor, b2) != 0 && u8_(ram, u32_(ram, actor + ACTOR_LINKS_TEXTURE) + b2 as u32 * LINK_SIZE + LINK_BLEND) == ADDITIVE_BLEND)
        .fold(0, |bits, (k, _)| bits | 1 << k)
}

/// Reads an actor to be drawn. `plan` and `textures` are already resolved.
fn reading_instance(ram: &[u8], actor: u32, rank: u32, id: u32, plan: &PlanModel, textures: Vec<u32>) -> InstanceState {
    let tween = |k: u32| f32_(ram, actor + ACTOR_TWEENS + 12 * k);
    let alpha_actor = tween(3);
    let inputs = u32_(ram, actor + ACTOR_PARTS);
    let parts_value = (0..plan.model.parts_value.len().min(PARTS_MAX) as u32).map(|i| {
        let e = inputs + i * PART_SIZE;
        if u8_(ram, e + HIDDEN_PART) != 0 { return 0.0; }
        // Whole GS alpha: (ent->alpha x tween) x 128 (Ch_EffectSetAlpha).
        ((f32_(ram, e + PART_ALPHA) * alpha_actor * 128.0) as i32).clamp(0, 128) as f32 / 128.0
    }).collect();
    // Tint (Ch_DrawCalcShade) then colour of the material x tint x 2 (Ch_PacketSetMaterialColor).
    let tint = tint_actor(ram, actor);
    let m = u32_(ram, actor + ACTOR_MODEL);
    let materials = target_model(m, u32_(ram, m + 0x18));
    let colors = plan.colors.iter().map(|&b1| {
        let p = u32_(ram, materials + 4 * b1 as u32);
        let mut c = [255.0; 4];
        if p != 0 { for k in 0..3 { c[k] = u8_(ram, p + 4 + k as u32) as f32 * tint[k] * 2.0; } }
        c
    }).collect();
    // Lights: global ones, replaced one by one by the actor's own (Sg_LightSetChr).
    let clean = u8_(ram, actor + ACTOR_LIGHTS_CLEAN);
    let choose = |bit: u8, a_it: u32, global_value: u32| vec4_(ram, if clean & bit != 0 { actor + a_it } else { global_value });
    let directions = directions_matrix(std::array::from_fn(|k| choose(1 << k, ACTOR_DIRECTIONS_LIGHT + 16 * k as u32, ADDRESS_DIRECTIONS_GLOBAL + 16 * k as u32)));
    let light = std::array::from_fn(|k| if k < 3 {
        choose(1 << k, ACTOR_COLORS_LIGHT + 16 * k as u32, ADDRESS_GLOBAL_COLORS + 16 * k as u32)
    } else {
        choose(8, ACTOR_COLORS_LIGHT + 48, ADDRESS_GLOBAL_AMBIENT)
    });
    // Reflection: colour of the parameter x EFFECT tween (Ch_DrawSetPacketParams).
    let parameters = u32_(ram, actor + ACTOR_PARAMETERS);
    let effect = tween(TWEEN_EFFECT);
    let active_value = u8_(ram, ADDRESS_REFLECTION_FORCE) != 0 || (u8_(ram, FORBIDDEN_REFLECTION_ADDRESS) == 0 && effect != 0.0);
    let reflection = std::array::from_fn(|k| if active_value { ((u8_(ram, parameters + PARAMETER_COLOR_REFLECTION + k as u32) as f32 * effect) as i32 & 0xff) as f32 } else { 0.0 });
    let os_ram = u32_(ram, actor + ACTOR_OS);
    let simulate = u64_(ram, actor + ACTOR_FLAGS) & CLOTH_FLAGS == CLOTH_FLAGS;
    let cloth = if !simulate { Vec::new() } else {
        plan.simulated.iter().map(|&(p, v)| {
            let positions = u32_(ram, inputs + p as u32 * PART_SIZE + PART_POSITIONS);
            vec4_(ram, positions + 16 * v as u32)
        }).collect()
    };
    InstanceState {
        actor: rank, model: id, textures, parts_value, cloth, colors, directions, light,
        os: plan.os.iter().map(|&o| os_matrix(ram, actor, os_ram, o as u16)).collect(),
        object: matrix_(ram, actor + ACTOR_MATRIX),
        rotation: matrix_(ram, actor + ACTOR_ROTATION),
        normals: None,
        alpha: alpha_actor.clamp(0.0, 1.0),
        depth_value: u32_(ram, actor + ACTOR_DEPTH) as i32,
        reject_faces: u64_(ram, actor + ACTOR_FLAGS) & FLAG_REJECTION_FACES != 0,
        // In 16:9 the edge of the image moves away: the volume too, otherwise faces are missing on the sides.
        volume: VOLUME[(u64_(ram, actor + ACTOR_FLAGS) & FLAG_VOLUME_WIDE != 0) as usize] / crate::tighten(),
        additive: additive_materials(ram, actor, plan),
        projected_shadow: reading_projected_shadow(ram, actor),
        reflection, reflection_size: f32_(ram, parameters + PARAMETER_SIZE_REFLECTION), coeff_reflection: f32_(ram, parameters + PARAMETER_COEFF_REFLECTION),
        depth_scale: depth_scale(crate::map::file_from_ram(ram), vec4_(ram, actor + ACTOR_MATRIX + 48)),
    }
}

/// g_BtlStatus, g_BtlEncountRequest (MsBattleCheck) and byte 0xD2 of the save data (TkGetSaveEventAddress).
pub(crate) const BATTLE_STATE_ADDRESS: u32 = 0x0031_7300;
pub(crate) const ADDRESS_REQUEST_BATTLE: u32 = 0x0031_7302;
/// g_YiRenderWork + 0x67F20 (yiGetRenderStatus): bit 14, set by the maps that have a background in advance.
const SCENERY_STATE_ADDRESS: u32 = 0x005f_fe20;
const ADDRESS_HIDDEN_SHADOWS: u32 = 0x0031_95a2;

/// Round shadow of an actor, under the conditions of Ch_DrawShadow (independent of hideFlags).
/// The projected shadows (modes 2 and 3) are drawn with the mesh.
fn reading_shadow(ram: &[u8], actor: u32) -> Option<ShadowState> {
    if u8_(ram, actor + ACTIVE_ACTOR) == 0 || u64_(ram, actor + ACTOR_FLAGS) & SHADOW_FLAG == 0 { return None; }
    if matches!(u8_(ram, actor + ACTOR_TYPE_MOVEMENT), 2 | 3) { return None; }
    if mode_shadow(ram, actor) != MODE_SHADOW_ROUND { return None; }
    let alpha = (f32_(ram, actor + ACTOR_TWEENS + 3 * 12) * ALPHA_SHADOW).clamp(0.0, 128.0) as u32;
    if alpha == 0 { return None; }
    // NPCs 7 and 0x6B have a fixed radius.
    let radius_value = match u16_(ram, actor) { 7 | 0x6b => 3.9, _ => f32_(ram, actor + ACTOR_THICKNESS) * 1.3 };
    Some(ShadowState {
        base: [f32_(ram, actor + ACTOR_BOTTOM), f32_(ram, actor + ACTOR_HEIGHT_FLOOR), f32_(ram, actor + ACTOR_BOTTOM + 8)],
        normal: std::array::from_fn(|k| f32_(ram, actor + ACTOR_NORMAL_FLOOR + 4 * k as u32)),
        radius_value, height_value: f32_(ram, actor + ACTOR_HEIGHT_SHADOW), alpha: alpha as f32 / 128.0,
    })
}

/// Shadow vertex: clipped position + opacity.
#[repr(C)]
#[derive(Clone, Copy)]
struct ShadowVertex { position: [f32; 4], alpha: f32 }

/// Triangle fan (list) of a shadow, like Ch_ShadowBuildCirclePacket.
fn triangles_shadow(o: &ShadowState, clip: &Mat4, output: &mut Vec<ShadowVertex>) {
    let point = |x: f32, y: f32, z: f32| {
        let n = o.normal;
        let world = [x + o.base[0], o.base[1] + n[0] * x + n[1] * y + n[2] * z, z + o.base[2]];
        std::array::from_fn(|k| world[0] * clip[0][k] + world[1] * clip[1][k] + world[2] * clip[2][k] + clip[3][k])
    };
    let edge = |i: usize| {
        let angle = i as f32 * std::f32::consts::TAU / SEGMENTS_SHADOW as f32;
        ShadowVertex { position: point(angle.cos() * o.radius_value, o.height_value, angle.sin() * o.radius_value), alpha: 0.0 }
    };
    let center = ShadowVertex { position: point(0.0, o.height_value, 0.0), alpha: o.alpha };
    for i in 0..SEGMENTS_SHADOW { output.extend([center, edge(i), edge(i + 1)]); }
}

/// Game thread: reads the actors that the game draws on this frame.
pub fn reading(ram: &[u8], tracking: &mut TrackingCharacters) -> CharactersState {
    tracking.image += 1;
    let image = tracking.image;
    let mut state_value = CharactersState {
        planned: Vec::new(),
        camera: matrix_(ram, CAMERA_ADDRESS), screen: [512.0, 416.0],
        new_models: Vec::new(), textures_new: Vec::new(), models_freed: Vec::new(), textures_freed: Vec::new(), instances: Vec::new(), shadows_value: Vec::new(), texture_reflection: None,
        shadows_after: u32_(ram, SCENERY_STATE_ADDRESS) & 1 << 14 != 0,
    };
    let base = u32_(ram, ACTORS_POINTER_ADDRESS);
    let count_data = if base == 0 { 0 } else { u32_(ram, ACTORS_COUNT_ADDRESS).min(ACTORS_MAX) };
    let mut recomputed = RECOMPUTED.lock().unwrap();
    for rank in 0..count_data {
        let actor = base + rank * ACTOR_SIZE;
        if let Some(shadow) = reading_shadow(ram, actor) { state_value.shadows_value.push(shadow); }
        if u8_(ram, actor + ACTIVE_ACTOR) == 0 { continue; }
        let m = u32_(ram, actor + ACTOR_MODEL);
        // Masked only because it is off the screen (8) or too far (0x20): prepared in advance, one per frame, so that
        // its arrival costs nothing.
        let cache = u8_(ram, actor + ACTOR_MASKING);
        let planned_value = cache != 0 && cache & !0x28 == 0 && state_value.planned.is_empty() && !tracking.planned.contains(&(actor, m));
        if !planned_value && reason_masking(ram, actor).is_some() { continue; }
        if m == 0 || u32_(ram, actor + ACTOR_OS) == 0 || u32_(ram, actor + ACTOR_PARTS) == 0 { continue; }
        // Model: decoded once; decoded again if the memory has been reused.
        let valid = tracking.models.get(&m).is_some_and(|s| fingerprint_zones(ram, &s.plan.zones) == s.fingerprint
            // The game fills the texture links after the model: as long as they are missing, the sizes are wrong.
            && (s.plan.dimensions == dimensions_materials(ram, actor, &s.plan.materials) || tex0_material(ram, actor, *s.plan.materials.first().unwrap_or(&0)) == 0));
        if !valid {
            if let Some(old_data) = tracking.models.remove(&m) { state_value.models_freed.push(old_data.id); }
            let h = fingerprint_zones(ram, &zones_model(ram, m));
            if tracking.refuses.contains(&(m, h)) { continue; }
            let Some(plan) = plan_model(ram, actor, m) else { tracking.refuses.insert((m, h)); continue };
            let plan = Arc::new(plan);
            tracking.last_id += 1;
            state_value.new_models.push((tracking.last_id, plan.clone()));
            tracking.models.insert(m, ModelTracking { id: tracking.last_id, fingerprint: h, plan, vu: image });
        }
        let s = tracking.models.get_mut(&m).unwrap();
        s.vu = image;
        let (id, plan) = (s.id, s.plan.clone());
        let textures = plan.materials.iter().map(|&b2| {
            let Some(source) = source_texture(ram, actor, b2) else {
                // VRAM place taken over by another texture: we keep the one we had.
                let Some(t) = tracking.last_value.get(&(id, b2)).and_then(|c| tracking.textures.get_mut(c)) else { return 0 };
                t.1 = image;
                return t.0;
            };
            let key_value = texture_key(&source);
            tracking.last_value.insert((id, b2), key_value);
            if let Some(t) = tracking.textures.get_mut(&key_value) { t.1 = image; return t.0; }
            tracking.last_id += 1;
            state_value.textures_new.push((tracking.last_id, source.to_owned_raw()));
            tracking.textures.insert(key_value, (tracking.last_id, image, 4 * (source.tex0.width_value * source.tex0.height_value) as u64));
            tracking.last_id
        }).collect::<Vec<u32>>();
        if planned_value {
            tracking.planned.insert((actor, m));
            state_value.planned.push((id, textures));
            continue;
        }
        let mut instance = reading_instance(ram, actor, rank, id, &plan, textures);
        let recompute = recomputed.iter().position(|&a| a == actor).map(|k| recomputed.swap_remove(k)).is_some();
        instance.normals = normals_actor(ram, &mut tracking.normals, actor, id, &plan, &instance.os, recompute, image);
        detailed::dress(ram, actor, &plan, &mut instance, &mut tracking.detailed, &mut tracking.last_id, &mut state_value);
        state_value.instances.push(instance);
    }
    // Actor hidden in the meantime: keeps its request; list bounded by the number of actors.
    recomputed.retain(|a| (base..base + count_data * ACTOR_SIZE).contains(a));
    drop(recomputed);
    tracking.normals.retain(|_, n| image - n.vu < LIFE_DURATION);
    if let Some(source) = source_reflection(ram) {
        let key_value = texture_key(&source);
        if key_value != tracking.reflection_key {
            if let Some(t) = decode_texture(&source) {
                tracking.reflection_key = key_value;
                state_value.texture_reflection = Some(Arc::new(t));
            }
        }
    }
    // Freeing of what has not been used for a long time.
    let map_value = crate::map::file_from_ram(ram);
    if map_value != tracking.map_value.0 { tracking.map_value = (map_value, image); }
    let input = tracking.map_value.1;
    let useful = |vu: u64| image - vu < if vu >= input { DURATION_ON_MAP } else { LIFE_DURATION };
    tracking.models.retain(|_, s| { let guard_value = useful(s.vu); if !guard_value { state_value.models_freed.push(s.id); } guard_value });
    tracking.textures.retain(|_, t| { let guard_value = useful(t.1); if !guard_value { state_value.textures_freed.push(t.0); } guard_value });
    let max = if ffx_packs::active_value().is_some() { TEXTURES_MAX_PACK } else { TEXTURES_MAX };
    for key in too_many(&tracking.textures, max, image) { if let Some(t) = tracking.textures.remove(&key) { state_value.textures_freed.push(t.0); } }
    let textures = &tracking.textures;
    tracking.last_value.retain(|_, c| textures.contains_key(c));
    let models = &tracking.models;
    tracking.planned.retain(|(_, m)| models.contains_key(m));
    state_value
}

// ------------------------------------------------------------------ cloth envelope (game thread)

/// A vertex read by the simulation: part, index, influences (rank of the bone pair, weight, local).
struct ClothVertex { part: u8, vertex_value: u16, influences: Vec<(u16, f32, [f32; 3])> }

/// Distinct bone pairs (bone, reference bone) of a model and vertices to recompute.
type PlanCloth = (Vec<(u16, u16)>, Vec<ClothVertex>);

/// Per-model cache of `envelope_cloth`.
#[derive(Default)]
pub struct EnvelopeCloth { models: HashMap<u32, (u64, Vec<(u32, usize)>, PlanCloth)> }

/// Rank of a bone pair, added at the first encounter.
pub(crate) fn rank_pair(ranks_value: &mut HashMap<(u16, u16), u16>, pairs_value: &mut Vec<(u16, u16)>, pair: (u16, u16)) -> u16 {
    *ranks_value.entry(pair).or_insert_with(|| { pairs_value.push(pair); (pairs_value.len() - 1) as u16 })
}

/// For a game that skips `Sg_EnvelopeVtex*`: writes into ent->positions the ONLY vertices that the
/// cloth reads (`Sg_ClothStep`: pins on each frame; `Ch_ClothReset2`: all). To call in place of
/// `Apply_Envelope`, before `Sg_ClothStep`. Returns the number of vertices written.
pub fn envelope_cloth(ram: &mut [u8], actor: u32, cache: &mut EnvelopeCloth) -> usize {
    if u64_(ram, actor + ACTOR_FLAGS) & CLOTH_FLAGS != CLOTH_FLAGS { return 0; }
    let (m, os_ram, inputs) = (u32_(ram, actor + ACTOR_MODEL), u32_(ram, actor + ACTOR_OS), u32_(ram, actor + ACTOR_PARTS));
    if m == 0 || os_ram == 0 || inputs == 0 { return 0; }
    let valid = cache.models.get(&m).is_some_and(|(h, zones, _)| fingerprint_zones(ram, zones) == *h);
    if !valid {
        let zones = zones_model(ram, m);
        let plan: PlanCloth = Model::decode_ram(ram, m).map(|model| {
            let skin_value = influences(&model, false);
            let (mut ranks_value, mut pairs_value) = (HashMap::new(), Vec::new());
            let vertices: Vec<ClothVertex> = vertices_cloth(ram, m, &model, true).into_iter().filter_map(|(part, vertex_value)| {
                let influences: Vec<_> = skin_value[part as usize][vertex_value as usize].iter().map(|i| {
                    let g = &model.groups_position[i.group as usize];
                    (rank_pair(&mut ranks_value, &mut pairs_value, (g.os, g.os_ref)), i.weight, i.local)
                }).collect();
                (!influences.is_empty()).then_some(ClothVertex { part, vertex_value, influences })
            }).collect();
            (pairs_value, vertices)
        }).unwrap_or_default();
        cache.models.insert(m, (fingerprint_zones(ram, &zones), zones, plan));
    }
    let (pairs_value, list_value) = &cache.models[&m].2;
    let matrix = |ram: &[u8], o: u16| matrix_(ram, os_ram + o as u32 * OS_SIZE + OS_MATRIX);
    let mut matrices: Vec<Mat4> = Vec::with_capacity(pairs_value.len());
    for &(os, os_ref) in pairs_value { matrices.push(product(&matrix(ram, os), &inverse_rigid(&matrix(ram, os_ref)))); }
    for s in list_value {
        let mut p = [0f32; 4];
        for &(pair, weight, l) in &s.influences {
            let mg = &matrices[pair as usize];
            for k in 0..4 { p[k] += weight * (l[0] * mg[0][k] + l[1] * mg[1][k] + l[2] * mg[2][k] + mg[3][k]); }
        }
        let positions = u32_(ram, inputs + s.part as u32 * PART_SIZE + PART_POSITIONS);
        let o = (positions.wrapping_add(16 * s.vertex_value as u32) & 0x01ff_ffff) as usize;
        if let Some(target_value) = ram.get_mut(o..o + 12) {
            for k in 0..3 { target_value[4 * k..4 * k + 4].copy_from_slice(&p[k].to_le_bytes()); }
        }
    }
    list_value.len()
}

// ------------------------------------------------------------------ engine thread

/// GPU vertex (148 bytes). The groups are indices into the batch palette.
#[repr(C)]
#[derive(Clone, Copy)]
struct CharacterVertex {
    local_pos: [[f32; 4]; 4],
    local_nor: [[f32; 4]; 4],
    groups_pos: [u8; 4],
    groups_nor: [u8; 4],
    uv: [f32; 2],
    /// part, base colour, texture layer, sub-mesh rank.
    ids: [u8; 4],
    /// Cloth: (rank in the list of simulated + 1, 0 = skin; matrix of the part in the palette).
    simulate: [u16; 2],
}

/// Entry of a position palette: skin group, or rest of a part (vertex without group).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Input { Group(u16), Repos(u8) }

/// Sequence of sub-meshes drawn in one call: their palettes fit in a uniform.
#[derive(Default)]
struct Batch {
    positions: Vec<Input>,
    /// `GROUP_AT_REPOS` = identity.
    normals: Vec<u16>,
    indices: std::ops::Range<u32>,
    /// Box of the points tied to each entry of `positions` (centre, half-sizes).
    boxes: Vec<BoxValue>,
    /// Simulated vertices: (entry of `positions`, rank in `InstanceState::cloth`).
    cloth: Vec<(u8, u16)>,
    pieces: Vec<Piece>,
}

type BoxValue = [[f32; 3]; 2];

/// Neighbouring sub-meshes of the file that are drawn the same way.
#[derive(Clone, PartialEq, Debug)]
struct Piece { indices: std::ops::Range<u32>, part: u8, layer_value: u8, two_faces: bool }

/// Character tubes: bit 0 = back faces culled, bit 1 = solid (no blending nor rejected pixel).
const TUBE_WITHOUT_BACK: u8 = 1;
const TUBE_FULL: u8 = 2;

/// Points of a palette matrix facing the screen.
#[derive(Clone, Copy)]
struct Frame { /** Edges (left, right, bottom, top, behind) that all the points have passed. */ outside_value: u8, /** All inside the character volume. */ inside_value: bool }

impl Frame {
    /// `volume`: `InstanceState::volume`. A vertex is a weighted average of palette-entry points, in homogeneous
    /// coordinates: if all of them pass the same edge, so does it.
    fn de(m: &Mat4, [c, h]: &BoxValue, volume: f32) -> Frame {
        // Range of a.x + b.y + c.w over the box.
        let extent = |fx: f32, fy: f32, fw: f32| {
            let g = |k: usize| fx * m[k][0] + fy * m[k][1] + fw * m[k][3];
            let middle = c[0] * g(0) + c[1] * g(1) + c[2] * g(2) + g(3);
            let radius_value = h[0] * g(0).abs() + h[1] * g(1).abs() + h[2] * g(2).abs();
            (middle - radius_value, middle + radius_value)
        };
        let edges = [(1.0, 0.0, 1.0), (-1.0, 0.0, 1.0), (0.0, 1.0, 1.0), (0.0, -1.0, 1.0), (0.0, 0.0, 1.0)];
        let outside_value = edges.iter().enumerate().map(|(k, &(x, y, w))| ((extent(x, y, w).1 < 0.0) as u8) << k).sum();
        // Same bounds as `sort_du_volume`, slightly tighter: the GPU does not round quite the same way.
        let (bx, by) = (0.8 / 256.0 * volume * 0.998, 14.0 / 15.0 / 208.0 * volume * 0.998);
        let (pres, far) = extent(0.0, 0.0, 1.0);
        let inside_value = pres >= 1.01 && far <= 16_600_000.0 && [(1.0, 0.0, bx), (-1.0, 0.0, bx), (0.0, 1.0, by), (0.0, -1.0, by)].iter().all(|&(x, y, w)| extent(x, y, w).0 >= 0.0);
        Frame { outside_value, inside_value }
    }
    fn et(self, o: Frame) -> Frame { Frame { outside_value: self.outside_value & o.outside_value, inside_value: self.inside_value && o.inside_value } }

    /// All the points of a batch; `matrices` follows the order of `Batch::positions`.
    fn of_batch(batch_value: &Batch, matrices: &[Mat4], cloth: &[[f32; 4]], volume: f32) -> Frame {
        let skin_value = batch_value.boxes.iter().zip(matrices).filter(|(b, _)| b[1][0] >= 0.0).map(|(b, m)| Frame::de(m, b, volume));
        let cloth = batch_value.cloth.iter().filter_map(|&(e, k)| Some(Frame::de(matrices.get(e as usize)?, &[cloth.get(k as usize)?[..3].try_into().unwrap(), [0.0; 3]], volume)));
        skin_value.chain(cloth).reduce(Frame::et).unwrap_or(Frame { outside_value: 0, inside_value: false })
    }
}

struct Mesh { vertices: wgpu::Buffer, indices: wgpu::Buffer, batches: Vec<Batch> }

struct ModelGpu { plan: Arc<PlanModel>, mesh: Option<Mesh> }

/// Actor of the current frame: its places in the common buffer.
struct ActorReady {
    model: u32,
    params: u32,
    /// First of its batches in `CharacterGpu::places` (one per batch of the mesh).
    places: usize,
    projected: bool,
    /// Binding of its texture array (shared handle).
    images: std::sync::Arc<[wgpu::BindGroup]>,
    /// Its draws in `CharacterGpu::random_draws`.
    random_draws: std::ops::Range<usize>,
}

/// One draw call: batch of the mesh, indices, tube.
#[derive(Clone, PartialEq, Debug)]
struct RandomDraw { batch_value: usize, indices: std::ops::Range<u32>, tube: u8, /** Material bound alone (pack images), otherwise 0. */ layer_value: u8 }

/// Draws of an actor: what is off the screen or hidden is left out, what is solid passes without blending.
fn random_draws(mesh: &Mesh, places: &[Places], e: &InstanceState, full_data: &[bool], per_layer: bool, output: &mut Vec<RandomDraw>) {
    for (rank, (batch_value, place)) in mesh.batches.iter().zip(places).enumerate().filter(|(_, (_, p))| p.frame_value.outside_value == 0) {
        for m in &batch_value.pieces {
            let alpha = e.parts_value.get(m.part as usize).copied().unwrap_or(0.0);
            if alpha <= 0.0 { continue; }
            let additive_value = m.layer_value < 32 && e.additive >> m.layer_value & 1 != 0;
            let full_value = place.frame_value.inside_value && alpha >= 1.0 && !additive_value && full_data.get(m.layer_value as usize) == Some(&true);
            let tube = if e.reject_faces && !m.two_faces { TUBE_WITHOUT_BACK } else { 0 } | if full_value { TUBE_FULL } else { 0 };
            let layer_value = if per_layer { m.layer_value } else { 0 };
            match output.last_mut() {
                Some(t) if t.batch_value == rank && t.tube == tube && t.layer_value == layer_value && t.indices.end == m.indices.start => t.indices.end = m.indices.end,
                _ => output.push(RandomDraw { batch_value: rank, indices: m.indices.clone(), tube, layer_value }),
            }
        }
    }
}

/// Palettes of a batch in the common buffer: positions, normals, flattened positions of the projected shadow.
#[derive(Clone, Copy)]
struct Places { positions: u32, normals: u32, flattened: u32, frame_value: Frame, /** Projected shadow entirely off the screen. */ shadow_outside: bool }

/// Matrices and parameters of all the actors of a frame.
struct CommonBuffer { buffer_value: wgpu::Buffer, link_palettes: wgpu::BindGroup, link_params: wgpu::BindGroup }

/// One layer per material, at the size of the largest. With pack images, each material has its own binding of one
/// single layer (the layer index is then brought back to 0 by the GPU).
struct Array { links: std::sync::Arc<[wgpu::BindGroup]>, /** Layers without any transparent texel. */ full_data: Vec<bool>, bytes_value: u64, /** Last image that uses it. */ vu: u64 }

/// Layers of a pack texture bound as an array: OpenGL turns a single layer into a plain 2D texture.
fn array_layers(m: &Engine) -> u32 { if m.adapter.get_info().backend == wgpu::Backend::Gl { 2 } else { 1 } }

/// Engine character layer.
pub struct CharacterGpu {
    /// The game's shadows (round, projected) give way to the shadow map.
    pub without_game_shadows: bool,
    /// Shadow map, then place of the characters in the picture.
    tubes_sun: [wgpu::RenderPipeline; 2],
    /// See `TUBE_FULL`.
    tubes: [wgpu::RenderPipeline; 4],
    random_draws: Vec<RandomDraw>,
    tube_shadow: wgpu::RenderPipeline,
    tube_projected: wgpu::RenderPipeline,
    shadows_value: wgpu::Buffer,
    vertices_shadow_count: u32,
    shadows_after: bool,
    plan_palettes: wgpu::BindGroupLayout,
    plan_params: wgpu::BindGroupLayout,
    plan_layers: wgpu::BindGroupLayout,
    filter_value: wgpu::Sampler,
    filter_clamp: wgpu::Sampler,
    texture_reflection: wgpu::TextureView,
    models: HashMap<u32, ModelGpu>,
    textures: HashMap<u32, Image>,
    /// Texture arrays, shared by the actors that have the same textures.
    arrays: HashMap<Vec<u32>, Array>,
    /// Pack images per texture (`None`: being read).
    hd: HashMap<u32, Option<wgpu::Texture>>,
    loader: Option<ffx_packs::Loader>,
    /// Last pack image shown by (model, material).
    last_hd: HashMap<(u32, usize), u32>,
    /// Prepared images.
    image: u64,
    /// Only one write per frame (each send costs a GL buffer); two buffers alternating, so as not to
    /// rewrite the one the GPU is still reading.
    common_value: [Option<CommonBuffer>; 2],
    /// Common buffer of the current frame.
    turn: usize,
    /// Content of the common buffer (memory reused from one frame to the next).
    data_value: Vec<u8>,
    /// Alignment of the places in the common buffer.
    alignment_value: usize,
    places: Vec<Places>,
    /// Actors of the current frame, in drawing order.
    actors: Vec<ActorReady>,
}

/// Adds an aligned block to the common buffer and returns its place.
fn add_value<T: Copy>(data_value: &mut Vec<u8>, alignment_value: usize, block_value: &[T]) -> u32 {
    let start_data = data_value.len().next_multiple_of(alignment_value);
    data_value.resize(start_data, 0);
    data_value.extend_from_slice(crate::bytes_value(block_value));
    start_data as u32
}

/// Inverse of a rotation + translation matrix (sceVu0InversMatrix, as the game does).
fn inverse_rigid(m: &Mat4) -> Mat4 {
    let mut r = IDENTITY;
    for i in 0..3 { for j in 0..3 { r[i][j] = m[j][i]; } }
    for j in 0..3 { r[3][j] = -(m[3][0] * r[0][j] + m[3][1] * r[1][j] + m[3][2] * r[2][j]); }
    r
}

/// Palette entries used by a sub-mesh (positions, normals).
fn inputs_under_mesh(t: &MeshGpu, simulated: &HashMap<(u8, u16), u16>) -> (Vec<Input>, Vec<u16>) {
    let (mut pos, mut nor) = (Vec::new(), Vec::new());
    let (mut seen_pos, mut seen_nor) = (HashSet::new(), HashSet::new());
    for s in &t.vertices {
        // A simulated vertex is in the part frame: it needs the matrix of the part.
        if simulated.contains_key(&(t.part as u8, s.position_index)) {
            let e = Input::Repos(t.part as u8);
            if seen_pos.insert(e) { pos.push(e); }
        }
        for i in s.positions.iter().filter(|i| i.weight != 0.0) {
            let e = if i.group == GROUP_AT_REPOS { Input::Repos(t.part as u8) } else { Input::Group(i.group) };
            if seen_pos.insert(e) { pos.push(e); }
        }
        for i in s.normals.iter().filter(|i| i.weight != 0.0) {
            if seen_nor.insert(i.group) { nor.push(i.group); }
        }
    }
    (pos, nor)
}

/// Box (min, max) with no point at all.
const EMPTY: BoxValue = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];

/// Builds the static buffers of a model: sub-meshes in file order, split
/// into batches when a palette would exceed 255 matrices.
fn build_mesh(m: &Engine, plan: &PlanModel) -> Mesh {
    let mut vertices: Vec<CharacterVertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut batches: Vec<Batch> = vec![Batch::default()];
    let (mut place_pos, mut place_nor): (HashMap<Input, u8>, HashMap<u16, u8>) = (HashMap::new(), HashMap::new());
    let simulated: HashMap<(u8, u16), u16> = plan.simulated.iter().enumerate().map(|(k, &s)| (s, k as u16 + 1)).collect();
    for (rank, t) in plan.model.buffers_gpu().iter().enumerate() {
        if t.part >= PARTS_MAX || t.indices.is_empty() { continue; }
        let (pos, nor) = inputs_under_mesh(t, &simulated);
        let batch_value = batches.last().unwrap();
        let addition_pos = pos.iter().filter(|e| !place_pos.contains_key(e)).count();
        let addition_nor = nor.iter().filter(|g| !place_nor.contains_key(g)).count();
        if batch_value.positions.len() + addition_pos > MATRICES_PER_BATCH || batch_value.normals.len() + addition_nor > MATRICES_PER_BATCH {
            let end_value = indices.len() as u32;
            batches.push(Batch { indices: end_value..end_value, ..Default::default() });
            place_pos.clear();
            place_nor.clear();
        }
        let batch_value = batches.last_mut().unwrap();
        for e in pos { place_pos.entry(e).or_insert_with(|| { batch_value.positions.push(e); (batch_value.positions.len() - 1).min(MATRICES_PER_BATCH - 1) as u8 }); }
        for g in nor { place_nor.entry(g).or_insert_with(|| { batch_value.normals.push(g); (batch_value.normals.len() - 1).min(MATRICES_PER_BATCH - 1) as u8 }); }

        let sm = &plan.model.parts_value[t.part].under_meshes[t.under_mesh];
        let layer_value = plan.materials.iter().position(|&v| v == sm.bytes_material[1]).unwrap_or(0);
        let color_value = plan.colors.iter().position(|&v| v == sm.bytes_material[0]).unwrap_or(0);
        let (w, h) = plan.dimensions.get(layer_value).copied().unwrap_or((256, 256));
        // The texcoords are /4096; the game reads them in texels/16 (FST): /(16 x dimension).
        let scale_value = [256.0 / w.max(1) as f32, 256.0 / h.max(1) as f32];
        let base = vertices.len() as u32;
        for s in &t.vertices {
            for i in s.positions.iter().take(4).filter(|i| i.weight != 0.0) {
                let e = place_pos[&if i.group == GROUP_AT_REPOS { Input::Repos(t.part as u8) } else { Input::Group(i.group) }] as usize;
                // Stored first as (min, max), turned into (centre, half-size) at the end.
                batch_value.boxes.resize(batch_value.boxes.len().max(e + 1), EMPTY);
                let b = &mut batch_value.boxes[e];
                for k in 0..3 { (b[0][k], b[1][k]) = (b[0][k].min(i.local[k]), b[1][k].max(i.local[k])); }
            }
            if let Some(&k) = simulated.get(&(t.part as u8, s.position_index)) { batch_value.cloth.push((place_pos[&Input::Repos(t.part as u8)], k - 1)); }
        }
        for s in &t.vertices {
            let pack_value = |infs: &[InfluenceGpu], place: &dyn Fn(u16) -> u8| {
                let (mut local_value, mut groups) = ([[0f32; 4]; 4], [0u8; 4]);
                for (k, i) in infs.iter().enumerate().take(4).filter(|(_, i)| i.weight != 0.0) {
                    local_value[k] = [i.local[0], i.local[1], i.local[2], i.weight];
                    groups[k] = place(i.group);
                }
                (local_value, groups)
            };
            let (local_pos, groups_pos) = pack_value(&s.positions, &|g| {
                place_pos[&if g == GROUP_AT_REPOS { Input::Repos(t.part as u8) } else { Input::Group(g) }]
            });
            let (local_nor, groups_nor) = pack_value(&s.normals, &|g| place_nor[&g]);
            let simulate = simulated.get(&(t.part as u8, s.position_index))
                .map_or([0, 0], |&k| [k, place_pos[&Input::Repos(t.part as u8)] as u16]);
            vertices.push(CharacterVertex { simulate, local_pos, local_nor, groups_pos, groups_nor,
                uv: [s.texcoord[0] * scale_value[0], s.texcoord[1] * scale_value[1]],
                ids: [t.part as u8 | if sm.flags_value & UNDER_MESH_TWO_FACES != 0 { MARK_TWO_FACES } else { 0 }
                    | if sm.flags_value & UNDER_MESH_REFLECTION != 0 { MARK_REFLECTION } else { 0 }, color_value as u8, layer_value as u8, rank.min(255) as u8] });
        }
        let start_data = indices.len() as u32;
        indices.extend(t.indices.iter().map(|&i| base + i));
        let batch_value = batches.last_mut().unwrap();
        batch_value.indices.end = indices.len() as u32;
        batch_value.pieces.push(Piece { indices: start_data..batch_value.indices.end, part: t.part as u8, layer_value: layer_value as u8, two_faces: sm.flags_value & UNDER_MESH_TWO_FACES != 0 });
    }
    for batch_value in &mut batches {
        batch_value.cloth.sort_unstable();
        batch_value.cloth.dedup();
        // Entry without point (cloth part matrix): negative half-size, ignored by `of_batch`.
        batch_value.boxes.resize(batch_value.positions.len(), EMPTY);
        for b in &mut batch_value.boxes {
            *b = [std::array::from_fn(|k| (b[0][k] + b[1][k]) * 0.5), std::array::from_fn(|k| (b[1][k] - b[0][k]) * 0.5)];
        }
    }
    Mesh { vertices: m.buffer_value(&vertices, wgpu::BufferUsages::VERTEX), indices: m.buffer_value(&indices, wgpu::BufferUsages::INDEX), batches }
}

fn send_reflection(m: &Engine, t: &Image) -> wgpu::TextureView {
    let size_value = wgpu::Extent3d { width: t.width_value, height: t.height_value, depth_or_array_layers: 1 };
    let texture = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: size_value, mip_level_count: 1, sample_count: 1,
        dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
    m.file.write_texture(texture.as_image_copy(), &t.rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * t.width_value), rows_per_image: None }, size_value);
    texture.create_view(&Default::default())
}

/// Number of layers of the array: under OpenGL ES, wgpu takes 1 layer for a simple texture and
/// a multiple of 6 for a cube.
fn layers_count(materials: usize) -> u32 {
    let n = materials.max(2) as u32;
    if n % 6 == 0 { n + 1 } else { n }
}

impl CharacterGpu {
    pub fn new_value(m: &Engine) -> CharacterGpu {
        let uniform = |binding, visibility, dynamic, size_value: u64| wgpu::BindGroupLayoutEntry { binding, visibility, count: None,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: std::num::NonZeroU64::new(size_value) } };
        let d = &m.device;
        let plan_palettes = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            uniform(0, wgpu::ShaderStages::VERTEX, true, PALETTE_SIZE), uniform(1, wgpu::ShaderStages::VERTEX, true, PALETTE_SIZE)] });
        let plan_params = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT, true, 16 * VEC4_INSTANCE as u64)] });
        let plan_layers = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false } },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) },
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } },
            wgpu::BindGroupLayoutEntry { binding: 3, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) }] });
        // The game's reflection texture is clamped (CLAMP_1); black until it has arrived.
        let filter_clamp = d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let texture_reflection = send_reflection(m, &Image { width_value: 1, height_value: 1, rgba: vec![0; 4], key_value: Default::default(), name_value: None });
        let filter_value = d.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: wgpu::AddressMode::Repeat, address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let code = d.create_shader_module(wgpu::include_wgsl!("characters.wgsl"));
        let plan = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None,
            bind_group_layouts: &[&m.plan_view, &plan_palettes, &plan_params, &plan_layers], push_constant_ranges: &[] });
        use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
        let tubes: [wgpu::RenderPipeline; 4] = std::array::from_fn(|n| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&plan),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<CharacterVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
                    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint8x4, 9 => Uint8x4, 10 => Float32x2, 11 => Uint8x4, 12 => Uint16x2] }] },
            // Game front face: clockwise on the screen.
            primitive: wgpu::PrimitiveState { front_face: wgpu::FrontFace::Cw, cull_mode: (n as u8 & TUBE_WITHOUT_BACK != 0).then_some(wgpu::Face::Back), ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::GreaterEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(if n as u8 & TUBE_FULL != 0 { "fragment_full" } else { "fragment" }), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL, blend: (n as u8 & TUBE_FULL == 0).then_some(wgpu::BlendState {
                    color: B { src_factor: F::One, dst_factor: F::OneMinusSrcAlpha, operation: O::Add },
                    alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } }) })] }),
            multiview: None, cache: None }));
        // Projected shadow: the flattened mesh, solid colour, tested against the scenery without writing depth.
        let tube_projected = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&plan),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<CharacterVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
                    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint8x4, 9 => Uint8x4, 10 => Float32x2, 11 => Uint8x4, 12 => Uint16x2] }] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::GreaterEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some("fragment_projected"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL, blend: None })] }),
            multiview: None, cache: None });
        // Shadow map: the same vertices, all the faces.
        let tubes_sun = ["fragment_sun", "fragment_place"].map(|name| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&plan),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("sun_vertex"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<CharacterVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
                    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Uint8x4, 9 => Uint8x4, 10 => Float32x2, 11 => Uint8x4, 12 => Uint16x2] }] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::GreaterEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(name), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL, blend: None })] }),
            multiview: None, cache: None }));
        // Shadows: without binding nor depth write, black blended by the alpha.
        let tube_shadow = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None,
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[], push_constant_ranges: &[] })),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("shadow_vertex"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<ShadowVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32] }] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::GreaterEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some("fragment_shadow"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL, blend: Some(wgpu::BlendState {
                    color: B { src_factor: F::SrcAlpha, dst_factor: F::OneMinusSrcAlpha, operation: O::Add },
                    alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } }) })] }),
            multiview: None, cache: None });
        let shadows_value = d.create_buffer(&wgpu::BufferDescriptor { label: None, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
            size: (SHADOWS_MAX * SEGMENTS_SHADOW * 3 * std::mem::size_of::<ShadowVertex>()) as u64 });
        CharacterGpu { without_game_shadows: false, tubes_sun, tube_projected, filter_clamp, texture_reflection, tube_shadow, shadows_value, vertices_shadow_count: 0, shadows_after: false, tubes, random_draws: Vec::new(), plan_palettes, plan_params, plan_layers, filter_value, models: HashMap::new(), textures: HashMap::new(), arrays: HashMap::new(), hd: HashMap::new(), loader: None, last_hd: HashMap::new(), image: 0,
            common_value: [None, None], turn: 0, data_value: Vec::new(), alignment_value: (d.limits().min_uniform_buffer_offset_alignment as usize).max(16), places: Vec::new(), actors: Vec::new() }
    }

    fn create_common(&self, m: &Engine, size_value: u64) -> CommonBuffer {
        let d = &m.device;
        let buffer_value = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: size_value, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let window = |size_value: u64| wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buffer_value, offset: 0, size: std::num::NonZeroU64::new(size_value) });
        let link_palettes = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan_palettes, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: window(PALETTE_SIZE) }, wgpu::BindGroupEntry { binding: 1, resource: window(PALETTE_SIZE) }] });
        let link_params = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan_params, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: window(16 * VEC4_INSTANCE as u64) }] });
        CommonBuffer { buffer_value, link_palettes, link_params }
    }

    fn create_array(&self, m: &Engine, textures: &[u32]) -> Array {
        if textures.iter().any(|id| self.hd.contains_key(id)) { return self.create_array_hd(m, textures); }
        let d = &m.device;
        let (w, h) = textures.iter().filter_map(|id| self.textures.get(id)).fold((1, 1), |a, t| (a.0.max(t.width_value), a.1.max(t.height_value)));
        let layers = d.create_texture(&wgpu::TextureDescriptor { label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: layers_count(textures.len()) },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        for (k, &id) in textures.iter().enumerate() { self.write_layer(m, &layers, k as u32, id); }
        let link_value = self.link_layers(m, &layers, &self.filter_value);
        Array { links: [link_value].into(), full_data: self.full_data(textures), bytes_value: 4 * (w * h) as u64 * layers_count(textures.len()) as u64, vu: self.image }
    }

    fn full_data(&self, textures: &[u32]) -> Vec<bool> {
        textures.iter().map(|id| self.textures.get(id).is_none_or(|t| t.rgba.chunks_exact(4).all(|p| p[3] >= 128))).collect()
    }

    fn link_layers(&self, m: &Engine, t: &wgpu::Texture, filter_value: &wgpu::Sampler) -> wgpu::BindGroup {
        let view_value = t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan_layers, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view_value) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(filter_value) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.texture_reflection) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.filter_clamp) }] })
    }

    fn create_array_hd(&self, m: &Engine, textures: &[u32]) -> Array {
        let filter_value = m.filters_pack()[0].clone();
        let mut bytes_value = 0;
        let links = textures.iter().map(|id| {
            if let Some(Some(t)) = self.hd.get(id) { return self.link_layers(m, t, &filter_value); }
            // Absent from the pack: the disc image, at its size.
            let (w, h) = self.textures.get(id).map_or((1, 1), |t| (t.width_value, t.height_value));
            let t = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: array_layers(m) },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
            for layer in 0..array_layers(m) { self.write_layer(m, &t, layer, *id); }
            bytes_value += 4 * (w * h) as u64;
            self.link_layers(m, &t, &self.filter_value)
        }).collect::<Vec<_>>();
        Array { links: links.into(), full_data: self.full_data(textures), bytes_value, vu: self.image }
    }

    /// Asks the pack for the image of a new texture.
    fn request_hd(&mut self, caps: ffx_packs::Caps, pack: &std::sync::Arc<ffx_packs::Pack>, id: u32, t: &TextureRaw) {
        let Some((name_value, poses)) = t.pack_name(pack) else { return };
        let (pack, width, alpha) = (pack.clone(), t.tex0.width_value, t.tcc);
        self.hd.insert(id, None);
        self.loader.get_or_insert_with(Default::default).request_value(id as u64, move || pack.read_touched_up(&name_value, caps, true, |format, base, l, _| {
            if !alpha { ffx_packs::opaque(format, base); }
            // Animated patches (eyes, mouth) need a whole scale factor, else the disc texture stays.
            poses.iter().all(|(zone, rgba)| l % width == 0 && ffx_packs::pose(format, base, l, l / width, *zone, rgba))
        }));
    }

    /// Receives the pack images that have arrived.
    fn receive_hd(&mut self, m: &Engine) {
        for (id, image) in self.loader.as_mut().map(|c| c.received()).unwrap_or_default() {
            let id = id as u32;
            if !self.hd.contains_key(&id) { continue; } // texture freed in the meantime
            match image { Some(i) => { self.hd.insert(id, Some(m.texture_hd_layers(&i, array_layers(m)))); } None => { self.hd.remove(&id); } }
            self.arrays.retain(|key_value, _| !key_value.contains(&id));
        }
    }

    /// Textures to show: until that of an expression is read, the previous one of the same material stays.
    fn shown_item(&mut self, model: u32, textures: &[u32]) -> Vec<u32> {
        textures.iter().enumerate().map(|(k, &id)| match self.hd.get(&id) {
            Some(Some(_)) => { self.last_hd.insert((model, k), id); id }
            Some(None) => self.last_hd.get(&(model, k)).copied().filter(|a| self.hd.get(a).is_some_and(Option::is_some)).unwrap_or(id),
            None => id,
        }).collect()
    }

    /// Writes a layer; a smaller image is enlarged (the repetition stays exact).
    fn write_layer(&self, m: &Engine, layers: &wgpu::Texture, layer_value: u32, id: u32) {
        let (w, h) = (layers.width(), layers.height());
        let white = Image { width_value: 1, height_value: 1, rgba: vec![255, 255, 255, 128], key_value: Default::default(), name_value: None };
        let t = self.textures.get(&id).unwrap_or(&white);
        let enlarged;
        let rgba = if (t.width_value, t.height_value) == (w, h) { &t.rgba } else {
            // The sizes are powers of 2: each texel is repeated, row by row.
            let (fx, fy) = ((w / t.width_value.max(1)).max(1), (h / t.height_value.max(1)).max(1));
            let mut output = Vec::with_capacity((w * h * 4) as usize);
            for line_value in t.rgba.chunks_exact(4 * t.width_value as usize) {
                let start_data = output.len();
                for texel in line_value.chunks_exact(4) { for _ in 0..fx { output.extend_from_slice(texel); } }
                let end_value = output.len();
                for _ in 1..fy { output.extend_from_within(start_data..end_value); }
            }
            output.resize((w * h * 4) as usize, 0);
            enlarged = output;
            &enlarged
        };
        m.file.write_texture(wgpu::TexelCopyTextureInfo { texture: layers, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: layer_value }, aspect: wgpu::TextureAspect::All },
            rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: None },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
    }

    /// For the log: models, decoded textures and texture arrays held, with the memory of the last two in MB.
    pub fn memory(&self) -> String {
        let decoded: usize = self.textures.values().map(|t| t.rgba.len()).sum();
        let arrays: u64 = self.arrays.values().map(|t| t.bytes_value).sum();
        format!("models={} textures={}/{}MB arrays={}/{}MB", self.models.len(), self.textures.len(), decoded >> 20, self.arrays.len(), arrays >> 20)
    }

    /// Engine thread: sends the new items and the pose of the image.
    pub fn prepare(&mut self, m: &Engine, state_value: &CharactersState) {
        self.image += 1;
        for id in &state_value.models_freed { self.models.remove(id); }
        for id in &state_value.textures_freed { self.textures.remove(id); self.hd.remove(id); }
        if !state_value.models_freed.is_empty() { self.last_hd.retain(|c, _| !state_value.models_freed.contains(&c.0)); }
        for (id, plan) in &state_value.new_models { self.models.insert(*id, ModelGpu { plan: plan.clone(), mesh: None }); }
        if let Some(t) = &state_value.texture_reflection {
            self.texture_reflection = send_reflection(m, t);
            self.arrays.clear(); // their bindings point to the old texture
        }
        let pack = ffx_packs::active_value();
        for (id, t) in &state_value.textures_new {
            if let Some(image) = t.decode() {
                self.textures.insert(*id, image);
                if let Some(pack) = &pack { self.request_hd(m.pack_caps(), pack, *id, t); }
            }
        }
        if pack.is_none() && !self.hd.is_empty() { self.hd.clear(); self.arrays.clear(); }
        self.receive_hd(m);
        for (id, textures) in &state_value.planned {
            if let Some(model) = self.models.get_mut(id) {
                if model.mesh.is_none() { model.mesh = Some(build_mesh(m, &model.plan)); }
            }
            if textures.iter().all(|t| *t != 0) && !self.arrays.contains_key(textures) {
                let array_value = self.create_array(m, textures);
                self.arrays.insert(textures.clone(), array_value);
            }
        }
        let clip = clip_matrix(&state_value.camera, state_value.screen);
        let mut vertices = Vec::new();
        for o in state_value.shadows_value.iter().take(SHADOWS_MAX) { triangles_shadow(o, &clip, &mut vertices); }
        self.vertices_shadow_count = vertices.len() as u32;
        self.shadows_after = state_value.shadows_after;
        if !vertices.is_empty() { m.file.write_buffer(&self.shadows_value, 0, crate::bytes_value(&vertices)); }
        // From back to front (Ch_CompareDrawOrder): all the actors blend with what is already drawn (hair fringes,
        // fades, additive materials).
        let mut order: Vec<&InstanceState> = state_value.instances.iter().collect();
        order.sort_by_key(|e| (e.depth_value, e.actor));
        self.actors.clear();
        self.places.clear();
        self.random_draws.clear();
        self.data_value.clear();
        for e in order {
            let Some(model) = self.models.get_mut(&e.model) else { continue };
            if model.mesh.is_none() { model.mesh = Some(build_mesh(m, &model.plan)); }
            let Some(mesh) = &model.mesh else { continue };
            let places = self.places.len();
            let params = write_pose(&mut self.data_value, self.alignment_value, &mut self.places, &model.plan, mesh, e, &state_value.camera, state_value.screen);
            let shown_item = if self.hd.is_empty() { None } else { Some(self.shown_item(e.model, &e.textures)) };
            let textures = shown_item.as_ref().unwrap_or(&e.textures);
            if !self.arrays.contains_key(textures) {
                let array_value = self.create_array(m, textures);
                self.arrays.insert(textures.clone(), array_value);
            }
            if let Some(t) = self.arrays.get_mut(textures) { t.vu = self.image; }
            let array_value = &self.arrays[textures];
            let start_data = self.random_draws.len();
            if let Some(mesh) = self.models.get(&e.model).and_then(|m| m.mesh.as_ref()) { random_draws(mesh, &self.places[places..], e, &array_value.full_data, array_value.links.len() > 1, &mut self.random_draws); }
            self.actors.push(ActorReady { model: e.model, params, places, projected: e.projected_shadow.is_some(), images: array_value.links.clone(), random_draws: start_data..self.random_draws.len() });
        }
        if !self.data_value.is_empty() {
            self.turn ^= 1;
            // A palette window open at the last place must fit in the buffer.
            let size_value = self.data_value.len() as u64 + BATCH_STEP;
            if self.common_value[self.turn].as_ref().is_none_or(|c| c.buffer_value.size() < size_value) { self.common_value[self.turn] = Some(self.create_common(m, size_value.next_power_of_two())); }
            if let Some(c) = &self.common_value[self.turn] { m.file.write_buffer(&c.buffer_value, 0, &self.data_value); }
        }
        // Arrays that no actor shows any more (eyes, mouth: one variant per expression is kept
        // as long as its textures exist).
        let textures = &self.textures;
        self.arrays.retain(|key_value, _| key_value.iter().all(|id| *id == 0 || textures.contains_key(id)));
        let mut total: u64 = self.arrays.values().map(|t| t.bytes_value).sum();
        while total > ARRAYS_MAX {
            let Some((key_value, vu, bytes_value)) = self.arrays.iter().map(|(k, t)| (k, t.vu, t.bytes_value)).min_by_key(|t| t.1) else { break };
            if self.image - vu < RECENT { break; }
            total -= bytes_value;
            let key_value = key_value.clone();
            self.arrays.remove(&key_value);
        }
    }

    /// Adds the characters to the open pass. Returns the number of draw calls.
    pub fn draw_value(&self, m: &Engine, pass: &mut wgpu::RenderPass) -> usize {
        pass.set_bind_group(0, &m.link_view, &[]);
        // Projected shadows before all the actors, which cover them.
        let mut n = 0;
        if !self.without_game_shadows && self.actors.iter().any(|a| a.projected) { n += self.draw_actors(pass, true); }
        n += self.draw_actors(pass, false);
        // Round shadows after the actors, as in Ch_DrawMain: a fading actor does not let its own show through.
        if !self.shadows_after { n += self.draw_shadows(pass); }
        n
    }

    /// Round shadows of the maps that lay them on the finished scenery; no effect elsewhere.
    pub fn draw_after_scenery(&self, m: &Engine, pass: &mut wgpu::RenderPass) -> usize {
        if !self.shadows_after { return 0; }
        pass.set_bind_group(0, &m.link_view, &[]);
        self.draw_shadows(pass)
    }

    fn draw_shadows(&self, pass: &mut wgpu::RenderPass) -> usize {
        if self.vertices_shadow_count == 0 || self.without_game_shadows { return 0; }
        pass.set_pipeline(&self.tube_shadow);
        pass.set_vertex_buffer(0, self.shadows_value.slice(..));
        pass.draw(0..self.vertices_shadow_count, 0..1);
        1
    }

    /// All the actors into the shadow map (`Shadows::prepare`), or (`in_picture`) where they are in the picture.
    pub(crate) fn draw_for_shadow(&self, m: &Engine, pass: &mut wgpu::RenderPass, in_picture: bool) {
        let Some(common_data) = &self.common_value[self.turn] else { return };
        pass.set_bind_group(0, &m.link_view, &[]);
        pass.set_pipeline(&self.tubes_sun[in_picture as usize]);
        for a in self.actors.iter().filter(|a| !a.random_draws.is_empty()) {
            let Some(mesh) = self.models.get(&a.model).and_then(|m| m.mesh.as_ref()) else { continue };
            pass.set_bind_group(2, &common_data.link_params, &[a.params]);
            pass.set_bind_group(3, &a.images[0], &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            for (batch_value, place) in mesh.batches.iter().zip(&self.places[a.places..]).filter(|(l, _)| !l.indices.is_empty()) {
                pass.set_bind_group(1, &common_data.link_palettes, &[place.positions, place.normals]);
                if a.images.len() == 1 { pass.draw_indexed(batch_value.indices.clone(), 0, 0..1); continue; }
                for piece in &batch_value.pieces {
                    pass.set_bind_group(3, &a.images[(piece.layer_value as usize).min(a.images.len() - 1)], &[]);
                    pass.draw_indexed(piece.indices.clone(), 0, 0..1);
                }
            }
        }
    }

    fn draw_actors(&self, pass: &mut wgpu::RenderPass, projected_value: bool) -> usize {
        let Some(common_data) = &self.common_value[self.turn] else { return 0 };
        let mut n = 0;
        if projected_value { pass.set_pipeline(&self.tube_projected); }
        let mut pose = None;
        for a in self.actors.iter().filter(|a| if projected_value { a.projected } else { !a.random_draws.is_empty() }) {
            let Some(mesh) = self.models.get(&a.model).and_then(|m| m.mesh.as_ref()) else { continue };
            pass.set_bind_group(2, &common_data.link_params, &[a.params]);
            pass.set_bind_group(3, &a.images[0], &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            if projected_value {
                for (batch_value, place) in mesh.batches.iter().zip(&self.places[a.places..]).filter(|(l, p)| !l.indices.is_empty() && !p.shadow_outside) {
                    pass.set_bind_group(1, &common_data.link_palettes, &[place.flattened, place.normals]);
                    pass.draw_indexed(batch_value.indices.clone(), 0, 0..1);
                    n += 1;
                }
                continue;
            }
            let mut batch_value = None;
            for t in &self.random_draws[a.random_draws.clone()] {
                if a.images.len() > 1 { pass.set_bind_group(3, &a.images[(t.layer_value as usize).min(a.images.len() - 1)], &[]); }
                if pose != Some(t.tube) { pass.set_pipeline(&self.tubes[t.tube as usize]); pose = Some(t.tube); }
                if batch_value != Some(t.batch_value) {
                    let place = &self.places[a.places + t.batch_value];
                    pass.set_bind_group(1, &common_data.link_palettes, &[place.positions, place.normals]);
                    batch_value = Some(t.batch_value);
                }
                pass.draw_indexed(t.indices.clone(), 0, 0..1);
                n += 1;
            }
        }
        n
    }
}

/// Projection centre of a world -> screen matrix in row-vector form: the point P such that
/// (P, 1) x M has zero x, y and w.
pub(crate) fn position_camera(m: &Mat4) -> [f32; 3] {
    let lines_value: [[f64; 4]; 3] = [0, 1, 3].map(|c| [m[0][c] as f64, m[1][c] as f64, m[2][c] as f64, -(m[3][c] as f64)]);
    let det = |a: usize, b: usize, c: usize| {
        let l = |r: usize| [lines_value[r][a], lines_value[r][b], lines_value[r][c]];
        let (x, y, z) = (l(0), l(1), l(2));
        x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0]) + x[2] * (y[0] * z[1] - y[1] * z[0])
    };
    let d = det(0, 1, 2);
    if d.abs() < 1e-9 { return [0.0; 3]; }
    [(det(3, 1, 2) / d) as f32, (det(0, 3, 2) / d) as f32, (det(0, 1, 3) / d) as f32]
}

/// Rows of the local light matrix of a part: (bone x rotation of the actor) x directions
/// (ch_10AD70.c:925-927).
pub fn light_part(os: &Mat4, rotation: &Mat4, directions: &Mat4) -> [[f32; 4]; 3] {
    let m = product(&product(os, rotation), directions);
    std::array::from_fn(|r| [m[r][0], m[r][1], m[r][2], 0.0])
}

/// Adds to the common buffer the palettes (Mg x part x camera x clip) of an instance, one place per batch, then its
/// parameters, whose place is returned.
#[allow(clippy::too_many_arguments)]
fn write_pose(data_value: &mut Vec<u8>, alignment_value: usize, places: &mut Vec<Places>, plan: &PlanModel, mesh: &Mesh, e: &InstanceState, camera: &Mat4, screen: [f32; 2]) -> u32 {
    let model = &plan.model;
    let rank = |o: u16| plan.os.binary_search(&o).ok();
    let os = |o: u16| rank(o).map_or(IDENTITY, |k| e.os[k]);
    let inverses: Vec<Mat4> = e.os.iter().map(inverse_rigid).collect();
    let mg = |group: &ffx_models::format::SkinGroup| product(&os(group.os), &rank(group.os_ref).map_or(IDENTITY, |k| inverses[k]));
    let clips: Vec<Mat4> = model.parts_value.iter().map(|p| clip_matrix(&product(&product(&os(p.os), &e.object), camera), screen)).map(|mut c| { for l in &mut c { l[2] *= e.depth_scale; } c }).collect();
    let pos: Vec<Mat4> = model.groups_position.iter().map(|g| product(&mg(g), clips.get(g.part as usize).unwrap_or(&IDENTITY))).collect();
    let vivid: Vec<Mat4>;
    let nor: &[Mat4] = match &e.normals { Some(n) => n, None => { vivid = model.groups_normal.iter().map(mg).collect(); &vivid } };
    let mut buffer_value: Vec<Mat4> = Vec::with_capacity(MATRICES_PER_BATCH);
    // Projected shadow: same position palettes, the flattening inserted between the world and the camera.
    let flattened: Option<Vec<Mat4>> = e.projected_shadow.map(|shadow| {
        let to_screen = product(&shadow.flat_area, camera);
        model.parts_value.iter().map(|p| clip_matrix(&product(&product(&os(p.os), &e.object), &to_screen), screen)).collect()
    });
    for batch_value in &mesh.batches {
        let mut place = Places { positions: 0, normals: 0, flattened: 0, frame_value: Frame { outside_value: 0, inside_value: false }, shadow_outside: false };
        if !batch_value.positions.is_empty() {
            buffer_value.clear();
            buffer_value.extend(batch_value.positions.iter().take(MATRICES_PER_BATCH).map(|input| match *input {
                Input::Group(g) => pos.get(g as usize).copied().unwrap_or(IDENTITY),
                Input::Repos(p) => clips[p as usize],
            }));
            place.frame_value = Frame::of_batch(batch_value, &buffer_value, &e.cloth, e.volume);
            place.positions = add_value(data_value, alignment_value, &buffer_value);
        }
        if !batch_value.normals.is_empty() {
            buffer_value.clear();
            buffer_value.extend(batch_value.normals.iter().take(MATRICES_PER_BATCH).map(|&g| nor.get(g as usize).copied().unwrap_or(IDENTITY)));
            place.normals = add_value(data_value, alignment_value, &buffer_value);
        }
        if let (Some(flattened), false) = (&flattened, batch_value.positions.is_empty()) {
            buffer_value.clear();
            buffer_value.extend(batch_value.positions.iter().take(MATRICES_PER_BATCH).map(|input| match *input {
                Input::Group(g) => model.groups_position.get(g as usize)
                    .map_or(IDENTITY, |g| product(&mg(g), flattened.get(g.part as usize).unwrap_or(&IDENTITY))),
                Input::Repos(p) => flattened[p as usize],
            }));
            place.shadow_outside = Frame::of_batch(batch_value, &buffer_value, &e.cloth, e.volume).outside_value != 0;
            place.flattened = add_value(data_value, alignment_value, &buffer_value);
        }
        places.push(place);
    }
    let mut u = vec![[0f32; 4]; VEC4_HEAD + e.cloth.len()];
    // Camera position in the world frame: a point whose screen image is at w = 0 (used for the reflection).
    let oeil = position_camera(camera);
    u[..4].copy_from_slice(&e.light);
    for (k, p) in model.parts_value.iter().enumerate().take(PARTS_MAX) {
        u[4 + 4 * k..7 + 4 * k].copy_from_slice(&light_part(&os(p.os), &e.rotation, &e.directions));
        // Camera direction seen from the part, in the local frame: R^T (camera - T) normalised.
        let world = product(&os(p.os), &e.object);
        let d: [f32; 3] = std::array::from_fn(|i| oeil[i] - world[3][i]);
        let v: [f32; 3] = std::array::from_fn(|i| world[i][0] * d[0] + world[i][1] * d[1] + world[i][2] * d[2]);
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        u[7 + 4 * k] = [e.parts_value.get(k).copied().unwrap_or(0.0), v[0] / n, v[1] / n, v[2] / n];
    }
    for (k, c) in e.colors.iter().enumerate().take(COLORS_MAX) { u[4 + 4 * PARTS_MAX + k] = *c; }
    for k in 0..COLORS_MAX { u[4 + 4 * PARTS_MAX + k][3] = (e.additive >> k & 1) as f32; }
    u[VEC4_HEAD - 1] = e.projected_shadow.map_or([0.0; 4], |o| o.color_value);
    u[VEC4_HEAD - 3] = [e.reflection[0], e.reflection[1], e.reflection[2], e.reflection_size];
    u[VEC4_HEAD - 2] = [e.volume, if e.cloth.is_empty() { 0.0 } else { 1.0 }, if e.reject_faces { 1.0 } else { 0.0 }, e.coeff_reflection];
    u[VEC4_HEAD..VEC4_HEAD + e.cloth.len()].copy_from_slice(&e.cloth);
    add_value(data_value, alignment_value, &u)
}

#[cfg(test)]
mod tests {
    #[test]
    fn textures_stay_under_the_limit() {
        // (number, last use, bytes): 4 textures of 10 bytes, the last one just used.
        let t: std::collections::HashMap<u64, (u32, u64, u64)> = [(1, (1, 5, 10)), (2, (2, 3, 10)), (3, (3, 60, 10)), (4, (4, 99, 10))].into();
        assert!(super::too_many(&t, 40, 100).is_empty());
        assert_eq!(super::too_many(&t, 25, 100), [2, 1]);
        assert_eq!(super::too_many(&t, 0, 100), [2, 1, 3], "what is on the screen stays, whatever the limit");
    }

    use super::*;

    /// Apply_Envelope: one reserve per frame (requested), the immediate and the permanent always; flags consumed.
    #[test]
    fn stadium_curtain_hides_only_those_past_the_threshold() {
        assert_eq!(depth_scale(Some(STADIUM_MAP), [0.0, -41.0, 716.0, 1.0]), STADIUM_SCALE);
        assert_eq!(depth_scale(Some(STADIUM_MAP), [0.0, -37.0, 817.0, 1.0]), 1.0);
        assert_eq!(depth_scale(Some(STADIUM_MAP + 2), [0.0, -41.0, 716.0, 1.0]), 1.0);
        // Between the painted corridor and the curtain, from the farthest place reached to the threshold.
        assert!(20_000.0 * STADIUM_SCALE > 3390.0 && 33_300.0 * STADIUM_SCALE < 15_500.0);
    }

    #[test]
    fn normals_recomputed_on_request() {
        let actor = 0x0060_1000u32;
        let mut ram = vec![0u8; 0x0070_0000];
        let pose_word = |ram: &mut Vec<u8>, a: u32, v: u32| ram[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes());
        let mut trial = |flags_value: u32, request_value: u32| {
            RECOMPUTED.lock().unwrap().retain(|&a| a != actor);
            pose_word(&mut ram, actor + ACTOR_FLAGS, flags_value);
            pose_word(&mut ram, ADDRESS_NORMALS_REQUEST, request_value);
            note_envelope(&mut ram, actor);
            (RECOMPUTED.lock().unwrap().contains(&actor), u32_(&ram, actor + ACTOR_FLAGS), u32_(&ram, ADDRESS_NORMALS_REQUEST))
        };
        assert_eq!(trial(0x80, 1), (false, 0x80, 1));
        assert_eq!(trial(0x88, 1), (true, 0x80, 0));
        assert_eq!(trial(0x88, 0), (false, 0x88, 0));
        assert_eq!(trial(0x90, 0), (true, 0x80, 0));
        assert_eq!(trial(0x81, 0), (true, 0x81, 0));
        // Rotation found between two directions and their images.
        let (de, to_value) = (frame_of_reference([1.0, 0.0, 0.0], [0.0, 2.0, 0.0]).unwrap(), frame_of_reference([0.0, 1.0, 0.0], [-3.0, 0.0, 0.0]).unwrap());
        let z: [f32; 3] = std::array::from_fn(|j| (0..3).map(|k| de[k][0] * to_value[k][j]).sum());
        assert_eq!(z, [0.0, 1.0, 0.0]);
        assert!(frame_of_reference([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]).is_none());
    }

    fn battle(hidden: u8) -> (Vec<u8>, u32) {
        let (mut ram, actor) = (vec![0u8; 0x0080_0000], 0x0070_0000u32);
        ram[BATTLE_STATE_ADDRESS as usize] = 1;
        ram[ADDRESS_HIDDEN_SHADOWS as usize] = hidden;
        ram[(actor + ACTOR_MODE_SHADOW) as usize] = MODE_SHADOW_ROUND;
        ram[AZIMUTH_SHADOW_ADDRESS as usize] = 225;
        ram[ELEVATION_SHADOW_ADDRESS as usize] = 45;
        (ram, actor)
    }

    #[test]
    fn situations_requested_for_image() {
        note_situation(1);
        note_situation(-1i32 as u32);
        assert!(!situation_requested(1));
        clot_situations();
        assert!(situation_requested(1) && situation_requested(255) && !situation_requested(2));
        clot_situations();
        assert!(!situation_requested(1) && !situation_requested(255));
    }

    #[test]
    fn shadow_hidden_round_replaced_per_directed() {
        let (ram, actor) = battle(0);
        assert_eq!(mode_shadow(&ram, actor), MODE_SHADOW_ROUND);
        assert!(reading_projected_shadow(&ram, actor).is_none());
        let (mut ram, actor) = battle(1);
        assert!(reading_projected_shadow(&ram, actor).is_some());
        // Motion types 2 and 3 are not concerned.
        ram[(actor + ACTOR_TYPE_MOVEMENT) as usize] = 2;
        assert_eq!(mode_shadow(&ram, actor), MODE_SHADOW_ROUND);
    }

    /// Clipping at w = z: a point (x, y, z) is on screen if |x| and |y| <= z.
    const PERSPECTIVE: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [0.0; 4]];

    #[test]
    fn frame_box() {
        let frame_value = |c: [f32; 3], h: f32| Frame::de(&PERSPECTIVE, &[c, [h; 3]], 500.0);
        let c = frame_value([0.0, 0.0, 100.0], 5.0);
        assert!(c.outside_value == 0 && c.inside_value);
        // Straddling the right edge: drawn, still inside the game's volume (1.56 x the screen).
        let c = frame_value([100.0, 0.0, 100.0], 5.0);
        assert!(c.outside_value == 0 && c.inside_value);
        // Off the screen, to the right and then behind the camera.
        assert_eq!(frame_value([130.0, 0.0, 100.0], 5.0).outside_value, 2);
        assert_ne!(frame_value([0.0, 0.0, -100.0], 5.0).outside_value, 0);
        // Crosses the camera: neither outside nor sure to be inside.
        let c = frame_value([0.0, 0.0, 0.0], 5.0);
        assert!(c.outside_value == 0 && !c.inside_value);
        // Two halves on either side of the screen: the actor stays drawn.
        assert_eq!(frame_value([130.0, 0.0, 100.0], 5.0).et(frame_value([-130.0, 0.0, 100.0], 5.0)).outside_value, 0);
    }

    #[test]
    fn places_buffer_aligned_common() {
        let mut data_value = Vec::new();
        assert_eq!(add_value(&mut data_value, 256, &[1f32; 3]), 0);
        assert_eq!(add_value(&mut data_value, 256, &[IDENTITY; 5]), 256);
        assert_eq!(add_value(&mut data_value, 256, &[2f32]), 768);
        assert_eq!((data_value.len(), &data_value[768..772]), (772, &2f32.to_le_bytes()[..]));
    }

    #[test]
    fn os_pairs_without_duplicate() {
        let (mut ranks_value, mut pairs_value) = (HashMap::new(), Vec::new());
        let r: Vec<u16> = [(1, 2), (3, 2), (1, 2)].into_iter().map(|p| rank_pair(&mut ranks_value, &mut pairs_value, p)).collect();
        assert_eq!((r, pairs_value), (vec![0, 1, 0], vec![(1, 2), (3, 2)]));
    }
}
