//! Lens halos and flares (pppKeLns*) and rain (pppDrawRain*) of the map effects.
//! Everything is computed AT THE INSTANT of the game's drawing (matrices and ppp work reused afterwards) and rendered as quads in the
//! `effects_value` layer. No GS packet is read.
//!
//! Occlusion: the game RE-READS the depth around the source (pppKeLnsLpTOtDraw, 0x28bd28) and multiplies the intensity by the
//! share of pixels where the source is in front. Here the function is replaced ([`measurement`]): it notes the source, and the
//! `weather.wgsl` shader makes the same measurement on the engine's depth ([`HalosLayer`]). As in the game, only the
//! drawings made AFTER the measurement (`Ot` variants, same list, order of addition) are attenuated.
//!
//! Halos: the game's logic (KeLnsLp_Update: position, intensity; KeLns*_Draw: size, colour) still runs;
//! all its drawings go through `KeLnsShpPlay_Draw` -> `op_shape_draw`. The spell layer ignores the shapes of the
//! map data: they are taken back here, recognised by their return address.
//! Rain: `pppDrawRainLines` (0x274fb0) only emits a line packet; it is replaced by [`rain`].
//! Origin: ref/ffxdecomp src/game/particle/ke_27F2E8.c; MIPS code 0x274fb0..0x275320.
use crate::effects::{packet_sprites_z, Homogeneous, Ram, Sprite, Textures};
use crate::module_particles::TEX0_POINT;
use crate::{bytes_value, Engine, FORMAT};
use std::collections::HashMap;

/// Return address of the `jal op_shape_draw` of KeLnsShpPlay_Draw (0x27f3a0).
pub const RETURN_VALUE_SHAPE_HALO: u32 = 0x0027_f400;
/// pppDrawRainLines(ScriptWork *, message, T6_PrEnt *)
pub const PPP_DRAW_RAIN_LINES: u32 = 0x0027_4fb0;
const MANAGER_PARTICLES: u32 = 0x006a_3920; // ppvMng: colour scale at +0x70
const CAMERA_MATRIX: u32 = 0x006a_3970; // g_pppCameraMatrix
const SCREEN_MATRIX: u32 = 0x006a_3a70; // g_pppScreenMatrix
const DROPS_MAX: u32 = 4096;
const DROP_STEP: u32 = 48;
/// ALPHA set by the rain packet (register 0x42 = 0x44): alpha blend.
const ALPHA_RAIN: u8 = 0x44;
/// ShapeDrawParams: colour, matrix.
const SHAPE_COLOR: u32 = 4;
const SHAPE_MATRIX: u32 = 0x10;
/// pppKeLnsLpTOtDraw(ParticleLensEmitter *, int, int)
pub const PPP_LENS_MEASUREMENT: u32 = 0x0028_bd28;
/// g_pppOtList.u.head.frame
const IMAGE_LIST: u32 = 0x0036_f1fe;
/// ParticleLensEmitter.
const LENS_INTENSITY: u32 = 0x7c;
const LENS_PROJECT: u32 = 0xc0;
const LENS_IMAGE: u32 = 0xcc;
const LENS_SIZE: u32 = 0xd0;
/// Game screen, GS coordinates.
const SCREEN_GS: [[f32; 2]; 2] = [[1792.0, 2304.0], [1840.0, 2256.0]];
/// Measurement points per side at most (the game: one per pixel, 16x8 on the suns noted).
const POINTS_MAX: f32 = 16.0;

/// Source of a measured lens: projected point (GS coordinates, z / 2^24) and rectangle in game pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source { pub x: f32, pub y: f32, pub z: f32, pub l: f32, pub h: f32 }

/// A halo quad and, if its lens is measured, its source.
#[derive(Clone, Copy)]
pub struct Halo { pub sprite: Sprite, pub source: Option<Source> }

/// Replaces `pppKeLnsLpTOtDraw(lens)`: same effect on the intensity, without the re-read. Returns the source to measure.
pub fn measurement(lens: u32, lw: impl Fn(u32) -> u32, mut sw: impl FnMut(u32, u32)) -> Option<Source> {
    let half_value = |a: u32| (lw(a & !3) >> (8 * (a & 2))) & 0xffff;
    if half_value(lens + LENS_IMAGE) != half_value(IMAGE_LIST) { sw(lens + LENS_INTENSITY, 0); return None; }
    if f32::from_bits(lw(lens + LENS_INTENSITY)) == 0.0 { return None; }
    let [x, y, z] = [0, 4, 8].map(|o| f32::from_bits(lw(lens + LENS_PROJECT + o)));
    let size_value = lw(lens + LENS_SIZE);
    let (l, h) = ((size_value & 0xff) as f32, (size_value >> 8 & 0xff) as f32);
    let [ex, ey] = SCREEN_GS;
    // Empty rectangle or entirely off the screen: the game switches the lens off.
    if !(l > 0.0 && h > 0.0 && x + l / 2.0 > ex[0] && x - l / 2.0 < ex[1] && y + h / 2.0 > ey[0] && y - h / 2.0 < ey[1]) {
        sw(lens + LENS_INTENSITY, 0);
        return None;
    }
    // Unsigned comparison of the game: a negative depth passes in front of everything.
    let z = if z.trunc() < 0.0 { 2.0 } else { z.trunc() / 16_777_216.0 };
    Some(Source { x, y, z, l, h })
}

/// Lens of the drawing in progress, at the entry of `op_shape_draw` called by KeLnsShpPlay_Draw: `sp` is the stack of this
/// last one (its caller's s0 at +0, return address at +16). Line keeps it in s1, the other three in s0.
pub fn lens(sp: u32, s1: u32, lw: impl Fn(u32) -> u32) -> u32 {
    match lw(sp + 16) {
        0x0027_fbfc => s1,
        0x0027_fee0 | 0x0028_0128 | 0x0028_0384 => lw(sp),
        _ => 0,
    }
}

/// Shape of a halo, at the entry of `op_shape_draw(packet, parameters)`. `lw` reads a word of the game (the request and the
/// matrix are on the stack, perhaps in the scratchpad); `ram` contains the shape packet (map data).
pub fn halo(ram: &[u8], packet: u32, parameters: u32, lw: impl Fn(u32) -> u32, source: Option<Source>, output: &mut Vec<Halo>) {
    let tint = lw(parameters + SHAPE_COLOR).to_le_bytes().map(u32::from);
    if tint[3] == 0 { return; }
    let m = lw(parameters + SHAPE_MATRIX);
    let matrix = std::array::from_fn(|i| std::array::from_fn(|j| f32::from_bits(lw(m + 16 * i as u32 + 4 * j as u32))));
    let mut sprites = Vec::new();
    packet_sprites_z(&Ram(ram), &matrix, None, packet, tint, 0, &mut sprites);
    crate::effects::identify(&mut sprites, (parameters as u64) << 32 | packet as u64);
    // The game draws these shapes without depth test (flags 0xb0): only the measurement masks them.
    output.extend(sprites.into_iter().map(|mut s| { s.without_z = true; Halo { sprite: s, source } }));
}

/// GPU instance: quad (as the effects layer), then source and measurement rectangle.
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance { corners: [[f32; 4]; 4], uv: [[f32; 2]; 4], colors: [[u8; 4]; 4], source: [f32; 4], rect: [f32; 4] }

/// Halos at most per image.
const HALOS_MAX: usize = 1024;

/// Halo layer: a SEPARATE pass, without depth attachment, after the 3D. Created at the first halo only.
pub struct HalosLayer {
    /// Additive, alpha, subtractive.
    tubes: [wgpu::RenderPipeline; 3],
    plan: wgpu::BindGroupLayout,
    /// Link to the depth, kept as long as the view is the same.
    link_value: std::sync::Mutex<Option<(wgpu::TextureView, wgpu::BindGroup)>>,
    buffer_value: wgpu::Buffer,
    images: HashMap<u64, Option<([wgpu::BindGroup; 4], [f32; 2])>>,
    /// (texture, repeated, blend, instances)
    batches: Vec<(u64, bool, usize, std::ops::Range<u32>)>,
}

const KEY: u64 = 0x3fff | 0x3fff << 37 | 0x3f << 14 | 0xff << 26;

impl HalosLayer {
    pub fn new_data(m: &Engine) -> HalosLayer {
        let code = m.device.create_shader_module(wgpu::include_wgsl!("weather.wgsl"));
        // The depth is read as an unfiltered float texture (texelFetch under OpenGL ES).
        let plan = m.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0, visibility: wgpu::ShaderStages::VERTEX, count: None,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } }, wgpu::BindGroupLayoutEntry {
            binding: 1, visibility: wgpu::ShaderStages::VERTEX, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering) }] });
        let disposition = m.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan, &m.plan_image], push_constant_ranges: &[] });
        use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
        let tubes = [("additive", F::One, F::One, O::Add), ("alpha", F::SrcAlpha, F::OneMinusSrcAlpha, O::Add), ("additive", F::One, F::One, O::ReverseSubtract)].map(|(input, src, dst, op)| {
            m.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None, layout: Some(&disposition),
                vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
                        6 => Unorm8x4, 7 => Unorm8x4, 8 => Unorm8x4, 9 => Unorm8x4, 10 => Float32x4, 11 => Float32x4] }] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(input), compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::ALL,
                        blend: Some(wgpu::BlendState { color: B { src_factor: src, dst_factor: dst, operation: op }, alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } }) })] }),
                multiview: None, cache: None,
            })
        });
        let buffer_value = m.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (HALOS_MAX * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        HalosLayer { tubes, plan, link_value: Default::default(), buffer_value, images: HashMap::new(), batches: Vec::new() }
    }

    /// To call when the map changes.
    pub fn forget_textures(&mut self) { self.images.clear(); }

    /// Sends the halos of the image; returns the number of quads kept (texture found).
    pub fn prepare(&mut self, m: &Engine, textures: &Textures, halos: &[Halo], screen: [f32; 2]) -> usize {
        self.batches.clear();
        let mut data_value: Vec<Instance> = Vec::with_capacity(halos.len().min(HALOS_MAX));
        let tighten = crate::tighten();
        let ndc = |x: f32, y: f32| [(x - crate::CENTER) * 2.0 * tighten / screen[0], -(y - crate::CENTER) * 2.0 / screen[1]];
        for h in halos.iter().take(HALOS_MAX) {
            let s = &h.sprite;
            let key_value = s.tex0 & KEY;
            let image = self.images.entry(key_value).or_insert_with(|| textures.decode(s.tex0).map(|i| (m.send_image(&i), [i.width_value as f32, i.height_value as f32])));
            let Some((_, size_value)) = image else { continue };
            let scale_value = [26, 30].map(|d| (1u32 << ((s.tex0 >> d) & 15)) as f32);
            let (source, rect) = h.source.map_or(([0.0; 4], [0.0; 4]), |q| {
                let [x, y] = ndc(q.x, q.y);
                ([x, y, q.z, 0.0], [q.l * tighten / screen[0], q.h / screen[1], q.l.min(POINTS_MAX), q.h.min(POINTS_MAX)])
            });
            let n = data_value.len() as u32;
            data_value.push(Instance { corners: s.corners.map(|[x, y, z, w]| [(x - crate::CENTER * w) * 2.0 * tighten / screen[0], -(y - crate::CENTER * w) * 2.0 / screen[1], z / 16_777_216.0, w]),
                uv: crate::effects::frame_uv(s, scale_value, *size_value), colors: s.colors, source, rect });
            let mode = match s.blend_value { 0x44 => 1, 0x42 => 2, _ => 0 };
            match self.batches.last_mut() {
                Some(l) if (l.0, l.1, l.2) == (key_value, s.repeat, mode) => l.3.end = n + 1,
                _ => self.batches.push((key_value, s.repeat, mode, n..n + 1)),
            }
        }
        m.file.write_buffer(&self.buffer_value, 0, bytes_value(&data_value));
        data_value.len()
    }

    /// A drawing without surface with each tube (see `Effects::prime`).
    pub fn prime(&mut self, m: &Engine, target_value: &wgpu::TextureView, depth_value: &wgpu::TextureView) {
        let image = m.send_image(&crate::map::Image { width_value: 1, height_value: 1, rgba: vec![0; 4], key_value: Default::default(), name_value: None });
        self.images.insert(0, Some((image, [1.0; 2])));
        self.batches = (0..self.tubes.len()).map(|n| (0, false, n, 0..1)).collect();
        self.draw_value(m, target_value, depth_value);
        self.batches.clear();
        self.images.clear();
    }

    /// Halo pass over the image already drawn. `depth_value` must have been kept (StoreOp::Store) by the 3D pass.
    pub fn draw_value(&self, m: &Engine, target_value: &wgpu::TextureView, depth_value: &wgpu::TextureView) {
        if self.batches.is_empty() { return; }
        let mut guard_value = self.link_value.lock().unwrap();
        if guard_value.as_ref().is_none_or(|g| g.0 != *depth_value) {
            *guard_value = Some((depth_value.clone(), m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth_value) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&m.device.create_sampler(&Default::default())) }] })));
        }
        let link_value = &guard_value.as_ref().unwrap().1;
        let mut e = m.device.create_command_encoder(&Default::default());
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, ..Default::default() });
            p.set_bind_group(0, link_value, &[]);
            p.set_vertex_buffer(0, self.buffer_value.slice(..));
            for (key_value, repeat, mode, instances) in &self.batches {
                let Some(Some((image, _))) = self.images.get(key_value) else { continue };
                p.set_bind_group(1, &image[if *repeat { 0 } else { 3 }], &[]);
                p.set_pipeline(&self.tubes[*mode]);
                p.draw(0..4, instances.clone());
            }
        }
        m.file.submit([e.finish()]);
    }
}

/// Drops of `pppDrawRainLines`: a one-pixel line per drop, of the colour (alpha of the message) at zero alpha.
pub fn rain(ram: &[u8], base: u32, message: u32, context: u32, output: &mut Vec<Sprite>) {
    let r = Ram(ram);
    let places = r.u32(context.wrapping_add(12));
    let (p0, p1) = (r.u32(places), r.u32(places.wrapping_add(4)));
    let drops = r.u32(base.wrapping_add(p1).wrapping_add(0xa4));
    if drops == 0 { return; }
    let tint = base.wrapping_add(p0).wrapping_add(0xa0);
    let scale_value = r.u32(MANAGER_PARTICLES).wrapping_add(0x70);
    let c: [u8; 4] = std::array::from_fn(|i| (r.s16(tint + 2 * i as u32).wrapping_mul(r.u16(scale_value + 2 * i as u32) as i32) >> 19) as u8);
    if c[3] == 0 { return; }
    let (camera, screen) = (r.matrix(CAMERA_MATRIX), r.matrix(SCREEN_MATRIX));
    let apply = |m: &[[f32; 4]; 4], v: [f32; 4]| -> Homogeneous { std::array::from_fn(|j| (0..4).map(|i| v[i] * m[i][j]).sum()) };
    let m: [[f32; 4]; 4] = std::array::from_fn(|i| apply(&screen, camera[i]));
    // sceVu0ClipScreen: a point behind the camera or outside the 0..4095 coordinates rejects the drop.
    let visible = |p: &Homogeneous| p[3] > 0.0 && p[..2].iter().all(|&v| (0.0..=4095.0).contains(&(v / p[3])));
    for i in 0..r.u32(message.wrapping_add(8)).min(DROPS_MAX) {
        let g = drops.wrapping_add(DROP_STEP * i);
        let head: [f32; 4] = std::array::from_fn(|k| r.f32(g + 4 * k as u32));
        let queue: [f32; 4] = std::array::from_fn(|k| head[k] + r.f32(g + 32 + 4 * k as u32));
        let (a, b) = (apply(&m, head), apply(&m, queue));
        if !visible(&a) || !visible(&b) { continue; }
        output.push(line_value(a, b, c));
    }
}

/// One-pixel-wide quad around the segment.
fn line_value(a: Homogeneous, b: Homogeneous, color_value: [u8; 4]) -> Sprite {
    let (dx, dy) = (b[0] / b[3] - a[0] / a[3], b[1] / b[3] - a[1] / a[3]);
    let l = dx.hypot(dy);
    let (nx, ny) = if l > 1e-3 { (-dy / l * 0.5, dx / l * 0.5) } else { (0.5, 0.0) };
    let edge = |p: Homogeneous, s: f32| [p[0] + s * nx * p[3], p[1] + s * ny * p[3], p[2], p[3]];
    let end_value = [color_value[0], color_value[1], color_value[2], 0];
    Sprite { corners: [edge(a, -1.0), edge(a, 1.0), edge(b, -1.0), edge(b, 1.0)], uv: [[0.5; 2]; 4], colors: [color_value, color_value, end_value, end_value],
        repeat: false, tex0: TEX0_POINT, anime: None, blend_value: ALPHA_RAIN, emitter_value: 0, without_z: false, write_z: false, ident: 0, mist: Default::default() }
}

#[cfg(test)]
mod trials {
    use super::*;

    struct Wrong(Vec<u8>);
    impl Wrong {
        fn w(&mut self, a: u32, v: u32) { self.0[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes()); }
        fn h(&mut self, a: u32, v: u16) { self.0[a as usize..a as usize + 2].copy_from_slice(&v.to_le_bytes()); }
        fn f(&mut self, a: u32, v: f32) { self.w(a, v.to_bits()); }
        fn identity(&mut self, a: u32) { for i in 0..4 { self.f(a + 20 * i, 1.0); } }
        fn lw(&self, a: u32) -> u32 { u32::from_le_bytes(self.0[a as usize..a as usize + 4].try_into().unwrap()) }
    }

    fn rain_made() -> Wrong {
        let mut m = Wrong(vec![0; 0x80_0000]);
        let (base, msg, ctx, places, drops, mng) = (0x1000, 0x2000, 0x3000, 0x3100, 0x4000, 0x5000);
        m.w(ctx + 12, places);
        m.w(places, 0x10);
        m.w(places + 4, 0x40);
        m.w(base + 0x40 + 0xa4, drops);
        // Colour 8.7 and scale 4.12: 128 * 4096 * 128 >> 19 = 128.
        for i in 0..4 { m.h(base + 0x10 + 0xa0 + 2 * i, 128 * 128); m.h(mng + 0x70 + 2 * i, 4096); }
        m.w(MANAGER_PARTICLES, mng);
        m.identity(CAMERA_MATRIX);
        m.identity(SCREEN_MATRIX);
        m.w(msg + 8, 2);
        // Drop 0 visible, vertical; drop 1 behind the camera (w < 0).
        for (i, w) in [(0, 1.0f32), (1, -1.0)] {
            let g = drops + 48 * i;
            for (k, v) in [2048.0, 2000.0, 100.0, w].into_iter().enumerate() { m.f(g + 4 * k as u32, v); }
            m.f(g + 36, 20.0);
        }
        m
    }

    #[test]
    fn rain_line_per_visible_drop() {
        let m = rain_made();
        let mut s = Vec::new();
        rain(&m.0, 0x1000, 0x2000, 0x3000, &mut s);
        assert_eq!(s.len(), 1);
        let s = s[0];
        assert_eq!(s.corners[0], [2048.5, 2000.0, 100.0, 1.0]);
        assert_eq!(s.corners[3], [2047.5, 2020.0, 100.0, 1.0]);
        assert_eq!((s.colors[0], s.colors[2]), ([128; 4], [128, 128, 128, 0]));
        assert_eq!((s.blend_value, s.without_z, s.write_z, s.tex0), (0x44, false, false, TEX0_POINT));
    }

    #[test]
    fn rain_without_buffer_not_draw_nothing() {
        let mut m = rain_made();
        m.w(0x1000 + 0x40 + 0xa4, 0);
        let mut s = Vec::new();
        rain(&m.0, 0x1000, 0x2000, 0x3000, &mut s);
        assert!(s.is_empty());
    }

    #[test]
    fn halo_sprite_et_source() {
        let mut m = Wrong(vec![0; 0x80_0000]);
        let (packet, params, matrix) = (0x1000, 0x2000, 0x3000);
        // Game drawing area (g_OpClipBounds.bounds).
        for (i, v) in [2048.0f32, 2048.0, 4_194_304.0, 4_194_304.0, 0.0, 0.0, 0.0, 256.0, 0.0, 0.0, 0.0, 1536.0].into_iter().enumerate() { m.f(0x4f_43d0 + 4 * i as u32, v); }
        // Shape: a sprite (2 corners), attributes at +0x40, TEX0 at +0x10.
        m.h(packet + 2, 1);
        m.w(packet + 4, 0x40);
        m.w(packet + 0x10, 0x1234);
        for (i, v) in [-160i16, -160, 160, 160].into_iter().enumerate() { m.h(packet + 0x20 + 2 * i as u32, v as u16); }
        m.w(packet + 0x40, 0x80808080);
        m.0[0x1044] = 0x48;
        m.w(params + 4, 0x40808080);
        m.w(params + 0x10, matrix);
        m.identity(matrix);
        m.f(matrix + 48, 2048.0);
        m.f(matrix + 52, 2048.0);
        let source = Some(Source { x: 2000.0, y: 2000.0, z: 0.5, l: 16.0, h: 8.0 });
        let mut s = Vec::new();
        halo(&m.0, packet, params, |a| m.lw(a), source, &mut s);
        assert_eq!(s.len(), 1);
        let q = s[0].sprite;
        assert_eq!((q.corners[0][..2].to_vec(), q.corners[3][..2].to_vec()), (vec![2038.0, 2038.0], vec![2058.0, 2058.0]));
        assert_eq!((q.without_z, q.blend_value, q.colors[0], q.tex0, s[0].source), (true, 0x48, [128, 128, 128, 64], 0x1234, source));
        // Null alpha (intensity off): nothing.
        m.w(params + 4, 0x00808080);
        s.clear();
        halo(&m.0, packet, params, |a| m.lw(a), None, &mut s);
        assert!(s.is_empty());
    }

    #[test]
    fn measurement_as_game() {
        let mut m = Wrong(vec![0; 0x40_0000]);
        let w = 0x1000;
        m.h(IMAGE_LIST, 7);
        m.h(w + LENS_IMAGE, 7);
        m.f(w + LENS_INTENSITY, 1.0);
        for (i, v) in [2048.0, 2000.0, 8_388_608.0].into_iter().enumerate() { m.f(w + LENS_PROJECT + 4 * i as u32, v); }
        m.w(w + LENS_SIZE, 8 << 8 | 16);
        let written_value = std::cell::RefCell::new(Vec::new());
        let launch = |m: &Wrong| measurement(w, |a| m.lw(a), |a, v| written_value.borrow_mut().push((a, v)));
        assert_eq!(launch(&m), Some(Source { x: 2048.0, y: 2000.0, z: 0.5, l: 16.0, h: 8.0 }));
        assert!(written_value.borrow().is_empty(), "visible: the game intensity stays");
        // Negative depth: in front of everything.
        m.f(w + LENS_PROJECT + 8, -59982.0);
        assert_eq!(launch(&m).unwrap().z, 2.0);
        // Off the screen (noted in combat_tour): switched off.
        m.f(w + LENS_PROJECT + 4, 3443.7);
        assert_eq!(launch(&m), None);
        assert_eq!(written_value.borrow().last(), Some(&(w + LENS_INTENSITY, 0)));
        // Lens not redrawn this image: switched off.
        m.h(w + LENS_IMAGE, 6);
        written_value.borrow_mut().clear();
        assert_eq!(launch(&m), None);
        assert_eq!(*written_value.borrow(), vec![(w + LENS_INTENSITY, 0)]);
    }

    #[test]
    fn lens_per_caller() {
        let mut m = Wrong(vec![0; 0x1000]);
        m.w(0x100, 0xaaa0);
        for (return_value, expected) in [(0x27fbfc, 0xbbb0), (0x27fee0, 0xaaa0), (0x280128, 0xaaa0), (0x280384, 0xaaa0), (0x123456, 0)] {
            m.w(0x110, return_value);
            assert_eq!(lens(0x100, 0xbbb0, |a| m.lw(a)), expected);
        }
    }

    /// Real rendering (OpenGL ES with tools/gles.sh, otherwise Vulkan): mask set by the effects layer, halos on top.
    fn rendering(m: &Engine, textures: &Textures, mask_value: &[Sprite], halos: &[Halo]) -> (Vec<u8>, usize) {
        let screen = [512.0, 416.0];
        let target_value = crate::post::InternalTarget::new_data(m, 1);
        let mut effects_value = crate::effects::Effects::new_value(m);
        effects_value.prepare(m, textures, mask_value, screen);
        let mut layer_value = HalosLayer::new_data(m);
        let n = layer_value.prepare(m, textures, halos, screen);
        // The view is not read by the effects, but its buffer must be bound.
        m.image_with_depth(&target_value.view_value, &target_value.depth_value, |p| { effects_value.draw_value(m, p); });
        layer_value.draw_value(m, &target_value.view_value, &target_value.depth_value);
        (m.reread(&target_value.texture), n)
    }

    fn rectangle(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, color_value: [u8; 4]) -> Sprite {
        let c = |x: f32, y: f32| [x + 1792.0, y + 1840.0, z * 16_777_216.0, 1.0];
        Sprite { corners: [c(x0, y0), c(x1, y0), c(x0, y1), c(x1, y1)], uv: [[0.5; 2]; 4], colors: [color_value; 4], repeat: false,
            tex0: TEX0_POINT, anime: None, blend_value: 0x44, emitter_value: 0, without_z: false, write_z: true, ident: 0, mist: Default::default() }
    }

    fn textures_de_point(t: &mut Textures) {
        let (tex0, image) = crate::module_particles::image_point();
        t.add_image(tex0, image);
    }

    fn record(name_value: &str, rgba: &[u8]) {
        let Ok(folder_value) = std::env::var("FFX_WEATHER_PPM") else { return };
        let mut o = b"P6\n512 416\n255\n".to_vec();
        o.extend(rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
        std::fs::write(format!("{folder_value}/{name_value}.ppm"), o).unwrap();
    }

    fn engine_value() -> Engine {
        #[cfg(not(target_os = "linux"))]
        return Engine::new_value(false).unwrap();
        #[cfg(target_os = "linux")]
        if std::env::var_os("FFX_GLES").is_none() { return Engine::new_value(false).unwrap(); }
        // As on the console (SDL): OpenGL ES 3 context created separately. `Engine::new_value` takes the desktop OpenGL on PC.
        #[cfg(target_os = "linux")]
        unsafe { context_es() }
    }

    /// EGL context without a screen, OpenGL ES 3.0, current on this thread (kept until the end of the test).
    #[cfg(target_os = "linux")]
    unsafe fn context_es() -> Engine {
        use std::ffi::{c_char, c_void, CStr};
        unsafe extern "C" { fn dlopen(name_value: *const c_char, mode: i32) -> *mut c_void; fn dlsym(h: *mut c_void, name_value: *const c_char) -> *mut c_void; }
        unsafe {
            let lib = dlopen(c"libEGL.so.1".as_ptr(), 2);
            assert!(!lib.is_null(), "libEGL missing");
            macro_rules! egl { ($n:literal, $t:ty) => { std::mem::transmute::<*mut c_void, $t>(dlsym(lib, $n.as_ptr())) } }
            type P = *mut c_void;
            let screen = egl!(c"eglGetPlatformDisplay", unsafe extern "C" fn(u32, P, *const isize) -> P)(0x31dd, std::ptr::null_mut(), std::ptr::null());
            assert!(egl!(c"eglInitialize", unsafe extern "C" fn(P, *mut i32, *mut i32) -> u32)(screen, std::ptr::null_mut(), std::ptr::null_mut()) != 0);
            assert!(egl!(c"eglBindAPI", unsafe extern "C" fn(u32) -> u32)(0x30a0) != 0);
            // Without configuration (EGL_KHR_no_config_context) nor surface.
            let attributes_value = [0x3098i32, 3, 0x30fb, 0, 0x3038];
            let context = egl!(c"eglCreateContext", unsafe extern "C" fn(P, P, P, *const i32) -> P)(screen, std::ptr::null_mut(), std::ptr::null_mut(), attributes_value.as_ptr());
            assert!(!context.is_null(), "ES 3 context refused");
            assert!(egl!(c"eglMakeCurrent", unsafe extern "C" fn(P, P, P, P) -> u32)(screen, std::ptr::null_mut(), std::ptr::null_mut(), context) != 0);
            let address_value = egl!(c"eglGetProcAddress", unsafe extern "C" fn(*const c_char) -> P);
            let glstr = std::mem::transmute::<P, unsafe extern "C" fn(u32) -> *const c_char>(address_value(c"glGetString".as_ptr()));
            eprintln!("WEATHER context {:?} / {:?}", CStr::from_ptr(glstr(0x1f02)), CStr::from_ptr(glstr(0x8b8c)));
            Engine::with_context_gl(|n| std::ffi::CString::new(n).map_or(std::ptr::null(), |n| address_value(n.as_ptr()) as *const _)).unwrap()
        }
    }

    /// All the programs of the layers pass the driver's translator and compiler. Under OpenGL ES
    /// (`tools/gles.sh`), this is the only check before the console. A wgpu error makes the test fail.
    #[test]
    #[ignore = "GPU"]
    fn all_layers_self_create() {
        let m = engine_value();
        eprintln!("WEATHER driver {}", m.name_value);
        let _ = (crate::ambience::SceneryAnime::new_value(&m).unwrap(), crate::effects::Effects::new_value(&m), crate::interface::Interface::new_data(&m),
            crate::ripples::Waves::new_value(&m), crate::post::Post::new_value(&m, crate::FORMAT), crate::characters::CharacterGpu::new_value(&m),
            HalosLayer::new_data(&m), crate::video::VideoLayer::new_data(&m, 640, 448));
        m.device.poll(wgpu::Maintain::Wait);
    }

    /// Three sources: free, half behind the wall, entirely behind; a fourth off the screen by half.
    #[test]
    #[ignore = "GPU"]
    fn occlusion_on_gpu() {
        let m = engine_value();
        eprintln!("WEATHER driver {}", m.name_value);
        let mut t = Textures::default();
        textures_de_point(&mut t);
        // Wall (depth 0.6, nearer than the sources at 0.5): x >= 256.
        let wall = [rectangle(256.0, 0.0, 512.0, 416.0, 0.6, [0, 0, 60, 128])];
        let halo = |x: f32, y: f32, sx: f32| {
            let mut q = rectangle(x - 20.0, y - 20.0, x + 20.0, y + 20.0, 0.0, [128; 4]);
            (q.blend_value, q.without_z, q.write_z) = (0x48, true, false);
            Halo { sprite: q, source: Some(Source { x: sx + 1792.0, y: y + 1840.0, z: 0.5, l: 16.0, h: 8.0 }) }
        };
        let mut halos = vec![halo(100.0, 100.0, 100.0), halo(100.0, 200.0, 256.0), halo(100.0, 300.0, 400.0), halo(100.0, 370.0, 0.0)];
        // Source in front of the wall: visible in spite of it.
        let mut front = halo(400.0, 100.0, 400.0);
        front.source.as_mut().unwrap().z = 0.7;
        halos.push(front);
        let (rgba, n) = rendering(&m, &t, &wall, &halos);
        record("s_weather_occlusion", &rgba);
        assert_eq!(n, 5);
        let red = |x: usize, y: usize| rgba[4 * (512 * y + x)] as i32;
        let read_back = [red(100, 100), red(100, 200), red(100, 300), red(100, 370), red(400, 100)];
        eprintln!("WEATHER red {read_back:?}");
        for (lu, expected) in read_back.into_iter().zip([128, 64, 0, 64, 128]) { assert!((lu - expected).abs() <= 2, "{read_back:?}"); }
    }

}
