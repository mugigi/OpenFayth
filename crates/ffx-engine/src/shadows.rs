//! Realistic shadows (option, off by default): the scene is drawn once more, seen from the game's strongest light,
//! into a depth map; then a full-screen pass darkens the pixels that this light does not see.
//! Nothing is reread by the processor.
use crate::{ambience::{SceneryAnime, SceneryCharge, RenderingState}, clip_matrix, characters::{CharactersState, InstanceState, CharacterGpu}, post::InternalTarget, Ambience, Engine, FORMAT};
use ffx_models::skin::Mat4;

/// What the player wants to see. The scenery always receives the shadows; the characters according to the caller's drawing order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice { pub on_characters: bool, pub of_characters: bool, pub of_scenery: bool, /** 0 light, 1 normal, 2 strong. */ pub force: u8 }
impl Default for Choice { fn default() -> Self { Choice { on_characters: false, of_characters: true, of_scenery: true, force: 1 } } }

type V = [f32; 3];
fn dot(a: V, b: V) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: V) -> V { let l = dot(a, a).sqrt().max(1e-12); a.map(|v| v / l) }

/// Affine application in row-vector form: p' = p x linear + displacement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine { m: [V; 3], t: V }
impl Affine {
    /// (x, y, w) of the clipping space, affine function of the world.
    fn de_clip(c: &Mat4) -> Affine { let l = |i: usize| [c[i][0], c[i][1], c[i][3]]; Affine { m: [l(0), l(1), l(2)], t: l(3) } }
    fn apply(&self, p: V) -> V { std::array::from_fn(|k| p[0] * self.m[0][k] + p[1] * self.m[1][k] + p[2] * self.m[2][k] + self.t[k]) }
    /// `self`, then `b`.
    fn then_value(&self, b: &Affine) -> Affine {
        let l = |v: V| -> V { std::array::from_fn(|k| v[0] * b.m[0][k] + v[1] * b.m[1][k] + v[2] * b.m[2][k]) };
        Affine { m: self.m.map(l), t: b.apply(self.t) }
    }
    fn inverse(&self) -> Option<Affine> {
        let [a, b, c] = self.m;
        let det = dot(a, cross(b, c));
        if !det.is_finite() || det.abs() < 1e-12 { return None; }
        let (x, y, z) = (cross(b, c), cross(c, a), cross(a, b));
        let m: [V; 3] = std::array::from_fn(|i| [x[i] / det, y[i] / det, z[i] / det]);
        let i = Affine { m, t: [0.0; 3] };
        Some(Affine { m, t: i.apply(self.t).map(|v| -v) })
    }
    fn matrix(&self) -> Mat4 { let l = |v: V, w: f32| [v[0], v[1], v[2], w]; [l(self.m[0], 0.0), l(self.m[1], 0.0), l(self.m[2], 0.0), l(self.t, 1.0)] }
}

/// Light carrying the shadows: direction towards it (game y: negative = up) and part of the lighting it brings.
fn light(p: &CharactersState) -> Option<(V, f32)> {
    let mut sums = [([0.0; 3], 0.0f32); 3];
    let mut ambient = 0.0;
    let brightness = |c: &[f32; 4]| (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11).max(0.0);
    for i in &p.instances {
        for (k, s) in sums.iter_mut().enumerate() {
            let c = brightness(&i.light[k]);
            for (a, v) in s.0.iter_mut().enumerate() { *v += c * i.directions[a][k]; }
            s.1 += c;
        }
        ambient += brightness(&i.light[3]);
    }
    let (d, force) = sums.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    if force <= 0.0 || dot(d, d) <= 0.0 { return None; }
    let mut d = unit(d);
    // Grazing light or coming from below: raised to 35 degrees, otherwise the shadows would cross the whole scene.
    const HEIGHT: f32 = 0.574;
    if d[1] > -HEIGHT {
        let plat = (d[0] * d[0] + d[2] * d[2]).sqrt().max(1e-6);
        let k = (1.0 - HEIGHT * HEIGHT).sqrt() / plat;
        d = [d[0] * k, -HEIGHT, d[2] * k];
    }
    Some((unit(d), force / (force + ambient)))
}

/// Axes of a map: x and y across the light. `direction_value`: sign of the camera, kept so that back faces stay the same.
fn axes(to_value: V, direction_value: f32) -> (V, V) {
    let x = unit(cross(if to_value[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] }, to_value));
    let y = cross(to_value, x);
    // Frame (x, y, distance to the light) of the same sense as the camera's (x, y, w).
    if dot(x, cross(y, to_value.map(|v| -v))) * direction_value < 0.0 { (x, y.map(|v| -v)) } else { (x, y) }
}

/// World -> shadow map (x, y in [-1, 1], z: 1 near the light, 0 far) around `center`, which advances in steps
/// (an integer number of texels, so that the edges do not shiver). z = 1 at `top_value` above the centre, 0 at `bottom` below.
fn frame_value(to_value: V, (x, y): (V, V), center: V, radius_value: f32, top_value: f32, bottom: f32, notch: f32) -> Affine {
    let align = |a: V| (dot(a, center) / notch).round() * notch;
    let m = std::array::from_fn(|i| [x[i] / radius_value, y[i] / radius_value, to_value[i] / (top_value + bottom)]);
    Affine { m, t: [-align(x) / radius_value, -align(y) / radius_value, (bottom - align(to_value)) / (top_value + bottom)] }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Map { sun: Mat4, size: [f32; 4], relief: [f32; 4] }

impl Map {
    /// `relief`: height that casts a full shadow; `strength`: how dark it is.
    fn new(sun: &Affine, side: u32, radius: f32, height: f32, relief: f32, strength: f32) -> Map {
        let half = side as f32 / 2.0;
        let texel = radius / half;
        let in_texels = sun.then_value(&Affine { m: [[half, 0.0, 0.0], [0.0, -half, 0.0], [0.0, 0.0, 1.0]], t: [half, half, 0.0] });
        Map { sun: in_texels.matrix(), size: [height, texel, texel * 1.5 / height, texel * 1.5], relief: [relief, strength, side as f32, 1.0] }
    }
    const UNUSED: Map = Map { sun: [[0.0; 4]; 4], size: [1.0; 4], relief: [1.0, 0.0, 1.0, 0.0] };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Setting { world: Mat4, maps: [Map; 3], to_value: [f32; 4], tint: [f32; 4], zone: [f32; 4], z: [f32; 4] }

/// One number between 0 and 1.
const MASK: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// A shadow map and its summary (`shadows_near.wgsl`).
struct Sheet { side: u32, /** Thrown colour: the tubes of the scene are used as they are. */ color_value: wgpu::TextureView, depth: wgpu::TextureView, squares: wgpu::TextureView, around: wgpu::TextureView, links: [wgpu::BindGroup; 2] }

/// What can change the shape of a piece of scenery: visibility, matrix, key of the moving shapes.
type Pose = (bool, [u32; 16], u32);

/// What the scenery maps show.
struct Drawn {
    frame: Mat4,
    place: usize,
    /// Each piece as it was first seen here, and those that have changed since: only these are drawn again.
    first: std::collections::BTreeMap<u16, Pose>,
    moving: std::collections::BTreeSet<u16>,
    /// Pictures since the moving pieces were drawn.
    age: u32,
}

pub struct Shadows {
    side_value: u32,
    /// Still scenery, characters, moving scenery.
    maps: [Sheet; 3],
    drawn: Option<Drawn>,
    /// Tubes of the summaries: squares, then around.
    summaries: [wgpu::RenderPipeline; 2],
    tube: wgpu::RenderPipeline,
    /// Except on a handheld: how dark each point is, in fewer pixels than the picture. Its tube, how the last pass reads it, and (mask, link, size).
    tube_mask: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    mask: Option<(wgpu::TextureView, wgpu::BindGroup, [u32; 2])>,
    plan: wgpu::BindGroupLayout,
    buffer_value: wgpu::Buffer,
    nearest: wgpu::Sampler,
    direction: Option<V>,
    /// The light is sliding towards a new direction.
    sliding: bool,
    /// Characters: camera -> screen, as their palettes are already in (x, y, w).
    screen_clip: Mat4,
    on_characters: bool,
    /// Pixels of the picture for one of the mask, in each direction.
    step: u32,
    /// Characters alone seen from the camera: thrown colour, depth, size.
    people: Option<(wgpu::TextureView, wgpu::TextureView, [u32; 2])>,
}

impl Shadows {
    pub fn new_item(m: &Engine, side_value: u32) -> Shadows {
        let d = &m.device;
        let image = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } };
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } },
            image(1), image(2), image(3), image(4), image(6), image(7), image(8), image(9),
            wgpu::BindGroupLayoutEntry { binding: 5, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering) }] });
        let code = d.create_shader_module(wgpu::include_wgsl!("shadows.wgsl"));
        let component = |src_factor, dst_factor| wgpu::BlendComponent { src_factor, dst_factor, operation: wgpu::BlendOperation::Add };
        let light_version = side_value <= 1024;
        let mask_plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[image(0)] });
        let build = |name: &str, plans: &[&wgpu::BindGroupLayout], target: wgpu::ColorTargetState| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None,
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: plans, push_constant_ranges: &[] })),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("full"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(name), compilation_options: Default::default(), targets: &[Some(target)] }), multiview: None, cache: None });
        // Multiplies the image; the alpha does not change.
        let multiply = wgpu::ColorTargetState { format: FORMAT, write_mask: wgpu::ColorWrites::COLOR,
            blend: Some(wgpu::BlendState { color: component(wgpu::BlendFactor::Zero, wgpu::BlendFactor::Src), alpha: component(wgpu::BlendFactor::Zero, wgpu::BlendFactor::One) }) };
        let tube = if light_version { build("shadow_light", &[&plan], multiply) } else { build("shadow", &[&plan, &mask_plan], multiply) };
        let tube_mask = (!light_version).then(|| (build("mask", &[&plan], wgpu::ColorTargetState { format: MASK, blend: None, write_mask: wgpu::ColorWrites::ALL }), mask_plan));
        let near_plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[image(0),
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering) }] });
        let near_code = d.create_shader_module(wgpu::include_wgsl!("shadows_near.wgsl"));
        let summaries = ["squares", if side_value <= 1024 { "around_light" } else { "around" }].map(|name| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None,
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&near_plan], push_constant_ranges: &[] })),
            vertex: wgpu::VertexState { module: &near_code, entry_point: Some("full"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(), multisample: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: crate::DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Always, stencil: Default::default(), bias: Default::default() }),
            fragment: Some(wgpu::FragmentState { module: &near_code, entry_point: Some(name), compilation_options: Default::default(), targets: &[] }), multiview: None, cache: None }));
        let nearest = d.create_sampler(&Default::default());
        let sheet = |side: u32| {
            let color_value = d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default());
            let (depth, squares, around) = (m.depth_value(side, side), m.depth_value(side / 8, side / 8), m.depth_value(side / 8, side / 8));
            let links = [&depth, &squares].map(|v| d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &near_plan, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&nearest) }] }));
            Sheet { side, color_value, depth, squares, around, links }
        };
        // The map of the characters is tight around them: half the side is still finer than that of the scenery.
        let maps = [sheet(side_value), sheet(side_value.min(2048)), sheet(side_value.min(1024))];
        let buffer_value = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: std::mem::size_of::<Setting>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Shadows { side_value, maps, drawn: None, summaries, tube, tube_mask, mask: None, step: 1, plan, buffer_value, nearest, direction: None, sliding: false, screen_clip: Default::default(), on_characters: false, people: None }
    }

    /// Draws the shadow map of this image (after `CharacterGpu::prepare`). False: no light or nobody in the scene, nothing to
    /// apply. Leaves the view `view_value` in place.
    pub fn prepare(&mut self, m: &Engine, choice: Choice, rows: u32, view_value: &Ambience, scenery_value: Option<(&SceneryAnime, &SceneryCharge, &RenderingState)>, state_value: &CharactersState, characters_value: &CharacterGpu) -> bool {
        let scenery_value = scenery_value.filter(|_| choice.of_scenery);
        if scenery_value.is_none() { self.drawn = None; if !choice.of_characters { return false; } }
        let Some((wanted_value, part)) = light(state_value) else { self.direction = None; return false };
        // The light slides from one setting to the next; a clean jump (change of plane) is followed at once.
        // Less than two degrees apart: it stays, and the scenery map too.
        let to_value = match self.direction {
            Some(d) if dot(d, wanted_value) > if self.sliding { 0.99999 } else { 0.9994 } => { self.sliding = false; d }
            Some(d) if dot(d, wanted_value) > 0.9 => { self.sliding = true; unit(std::array::from_fn(|k| d[k] * 0.85 + wanted_value[k] * 0.15)) }
            _ => { self.sliding = false; wanted_value }
        };
        self.direction = Some(to_value);
        let clip = clip_matrix(&state_value.camera, state_value.screen);
        let camera = Affine::de_clip(&clip);
        let Some(world) = camera.inverse() else { return false };
        // Covered area: around the visible actors, as wide as what the camera shows at their distance.
        let oeil = world.t;
        let seen_value: Vec<(V, f32, &InstanceState)> = state_value.instances.iter().filter(|i| i.alpha > 0.0).map(|i| { let p = i.os.first().map_or(i.object[3], |o| product_point(o, &i.object)); ([p[0], p[1], p[2]], camera.apply([p[0], p[1], p[2]])[2], i) })
            .filter(|(p, w, _)| p.iter().all(|v| v.is_finite()) && *w > 0.0).collect();
        // Those the image shows, if there are any: a close-up then keeps all the fineness of the map.
        let shown: Vec<_> = seen_value.iter().copied().filter(|(p, w, _)| { let c = camera.apply(*p); c[0].abs() < w * 1.1 && c[1].abs() < w * 1.6 }).collect();
        let mut seen_value = if shown.is_empty() { seen_value } else { shown };
        // A crowd in the distance does not widen the map: it follows those the camera shows close up.
        let pres = seen_value.iter().map(|v| v.1).fold(f32::INFINITY, f32::min);
        seen_value.retain(|v| v.1 <= pres * 4.0 + 20.0);
        if seen_value.is_empty() { return false; }
        let n = seen_value.len() as f32;
        let center: V = std::array::from_fn(|k| seen_value.iter().map(|v| v.0[k]).sum::<f32>() / n);
        let gap = seen_value.iter().map(|v| { let d: V = std::array::from_fn(|k| v.0[k] - center[k]); dot(d, d).sqrt() }).fold(0.0, f32::max);
        let setback: V = std::array::from_fn(|k| center[k] - oeil[k]);
        // Steps: the size of the texels does not change at each camera movement.
        const MIN: f32 = 16.0;
        let zone = (dot(setback, setback).sqrt() * 1.3).max(gap * 1.5).clamp(MIN, 400.0);
        let radius_value = MIN * 1.25f32.powi(((zone * 1.1 / MIN).ln() / 1.25f32.ln()).ceil() as i32);
        // What is very high up (vault, bridge, tower) does not cover the whole scene.
        let top_value = radius_value.min(55.0);
        let direction_value = dot(camera.m[0], cross(camera.m[1], camera.m[2])).signum();
        let (ax, ay) = axes(to_value, direction_value);
        // Scenery: the frame moves by large steps, a map is used again as long as it does not move.
        let texel = 2.0 * radius_value / self.side_value as f32;
        let sun_value = frame_value(to_value, (ax, ay), center, radius_value, top_value, radius_value * 1.5, texel * (self.side_value / 16) as f32);
        // Characters: a frame tight around their bones.
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for (_, _, i) in &seen_value {
            for os in &i.os {
                let p = product_point(os, &i.object);
                for (k, a) in [ax, ay, to_value].into_iter().enumerate() {
                    let v = dot(a, [p[0], p[1], p[2]]);
                    if v.is_finite() { bounds[0][k] = bounds[0][k].min(v); bounds[1][k] = bounds[1][k].max(v); }
                }
            }
        }
        let half: V = std::array::from_fn(|k| (bounds[1][k] - bounds[0][k]) / 2.0);
        let actors = (choice.of_characters && half.iter().all(|h| (0.0..2000.0).contains(h))).then(|| {
            // Hair, clothes and weapons reach beyond the bones.
            const MARGIN: f32 = 4.0;
            let radius = half[0].max(half[1]) * 1.1 + MARGIN;
            let radius = 1.25f32.powi((radius.ln() / 1.25f32.ln()).ceil() as i32);
            let (above, below) = (half[2] * 1.1 + MARGIN, half[2] + (radius * 1.5).max(40.0));
            let mid: V = std::array::from_fn(|k| [ax, ay, to_value].iter().enumerate().map(|(n, a)| a[k] * (bounds[0][n] + bounds[1][n]) / 2.0).sum());
            (frame_value(to_value, (ax, ay), mid, radius, above, below, 2.0 * radius / self.maps[1].side as f32), radius, above + below)
        });
        let pass = |map: &Sheet, drawings: &mut dyn FnMut(&mut wgpu::RenderPass)| {
            let mut e = m.device.create_command_encoder(&Default::default());
            {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &map.color_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &map.depth, stencil_ops: None,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }) }),
                ..Default::default() });
            drawings(&mut p);
            }
            for ((tube, link), target) in self.summaries.iter().zip(&map.links).zip([&map.squares, &map.around]) {
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: target, stencil_ops: None, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }) }),
                    ..Default::default() });
                p.set_pipeline(tube);
                p.set_bind_group(0, link, &[]);
                p.draw(0..3, 0..1);
            }
            m.file.submit([e.finish()]);
        };
        // Scenery: its matrix, then camera -> characters' world -> light.
        if let Some((anime, charge, rendering)) = scenery_value {
            let (frame, place) = (sun_value.matrix(), std::ptr::from_ref(charge) as usize);
            let now: std::collections::BTreeMap<u16, Pose> = charge.casters().into_iter().filter_map(|(i, shapes)| rendering.objects.get(i as usize)
                .map(|o| (i, (rendering.visible(i), o.matrix.map(f32::to_bits), if shapes { o.scrolling[0].to_bits() } else { 0 })))).collect();
            if self.drawn.as_ref().is_none_or(|d| d.place != place) { self.drawn = Some(Drawn { frame: [[f32::NAN; 4]; 4], place, first: now.clone(), moving: Default::default(), age: 0 }); }
            if let Some(d) = &mut self.drawn {
                // A piece that starts to move leaves the still map for good.
                let before = d.moving.len();
                d.moving.extend(now.iter().filter(|(i, pose)| d.first.get(i) != Some(pose)).map(|(i, _)| *i));
                let again = d.frame != frame || d.moving.len() != before;
                // On a handheld, the moving pieces are drawn again now and then.
                d.age += 1;
                let moved = !d.moving.is_empty() && (again || d.age >= if self.side_value <= 1024 { 8 } else { 1 });
                d.frame = frame;
                if again || moved { m.rule_clip(&Affine::de_clip(&clip_matrix(&view_value.matrix, view_value.screen)).then_value(&world).then_value(&sun_value).matrix()); }
                if again { pass(&self.maps[0], &mut |p| { for after in [false, true] { anime.draw_for_shadow(m, p, charge, rendering, after, &|i| !d.moving.contains(&i)); } }); }
                if moved {
                    d.age = 0;
                    pass(&self.maps[2], &mut |p| { for after in [false, true] { anime.draw_for_shadow(m, p, charge, rendering, after, &|i| d.moving.contains(&i)); } });
                }
            }
        }
        // Characters: their palettes end up in the clipping space, the map is deduced from (x, y, w).
        if let Some((sun, ..)) = &actors {
            m.rule_clip(&world.then_value(sun).matrix());
            pass(&self.maps[1], &mut |p| characters_value.draw_for_shadow(m, p, false));
        }
        m.rule_view(view_value);
        // Written depth: z / w = a + b / w.
        let (cw, cz) = ([clip[0][3], clip[1][3], clip[2][3]], [clip[0][2], clip[1][2], clip[2][2]]);
        let a = dot(cz, cw) / dot(cw, cw);
        self.screen_clip = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, a, 1.0], [0.0, 0.0, clip[3][2] - a * clip[3][3], 0.0]];
        self.on_characters = choice.on_characters;
        self.step = if rows >= 1000 { 2 } else { 1 };
        let force = (part * 1.25).clamp(0.45, 0.85) * [0.6, 1.0, 1.3][choice.force.min(2) as usize];
        let force = force.min(1.0);
        // The shadows of the scenery on itself are already partly painted into its textures; a tiny relief of it (lip, fold) casts none.
        let of_scenery = |sheet: &Sheet, used: bool| if used { Map::new(&sun_value, sheet.side, radius_value, top_value + radius_value * 1.5, 1.8, 0.5) } else { Map::UNUSED };
        let scenery = of_scenery(&self.maps[0], scenery_value.is_some());
        let moving = of_scenery(&self.maps[2], scenery_value.is_some() && self.drawn.as_ref().is_some_and(|d| !d.moving.is_empty()));
        // Characters: shadows start right under the feet, unless their own folds would show.
        let actors = actors.map_or(Map::UNUSED, |(sun, radius, height)| Map::new(&sun, self.maps[1].side, radius, height, if choice.on_characters { 1.8 } else { 0.3 }, 1.0));
        let u = Setting { world: world.matrix(), maps: [scenery, actors, moving], to_value: [to_value[0], to_value[1], to_value[2], force], tint: [0.26, 0.28, 0.36, 0.0], zone: [center[0], center[1], center[2], zone],
            z: [a, clip[3][2] - a * clip[3][3], choice.on_characters as u8 as f32, if self.tube_mask.is_some() { self.step as f32 } else { 0.0 }] };
        m.file.write_buffer(&self.buffer_value, 0, crate::bytes_value(std::slice::from_ref(&u)));
        true
    }

    /// Darkens the scene already drawn, whose depth has been kept: the whole scenery, and the characters if `Choice::on_characters`.
    pub fn apply(&mut self, m: &Engine, scene: &InternalTarget, view_value: &Ambience, characters_value: &CharacterGpu) {
        // Unread when the characters receive the shadows: one point is enough.
        let size_value = if self.on_characters { [1, 1] } else { [scene.width_value, scene.height_value] };
        if self.people.as_ref().is_none_or(|s| s.2 != size_value) {
            let color_value = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: size_value[0], height: size_value[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
                dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] }).create_view(&Default::default());
            self.people = Some((color_value, m.depth_value(size_value[0], size_value[1]), size_value));
        }
        let Some((color_value, people, _)) = &self.people else { return };
        if !self.on_characters {
            m.rule_clip(&self.screen_clip);
            let mut e = m.device.create_command_encoder(&Default::default());
            characters_value.draw_for_shadow(m, &mut e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: color_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], // discarding it also loses the depth on some chips
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: people, stencil_ops: None, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }) }),
                ..Default::default() }), true);
            m.file.submit([e.finish()]);
            m.rule_view(view_value);
        }
        let link_value = m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: self.buffer_value.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&scene.depth_value) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.maps[0].depth) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.maps[1].depth) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(people) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&self.maps[0].around) },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&self.maps[1].around) },
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&self.maps[2].depth) },
            wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&self.maps[2].around) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.nearest) }] });
        let mut e = m.device.create_command_encoder(&Default::default());
        if let Some((tube, plan)) = &self.tube_mask {
            let size_value = [scene.width_value.div_ceil(self.step), scene.height_value.div_ceil(self.step)];
            if self.mask.as_ref().is_none_or(|k| k.2 != size_value) {
                let view = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: size_value[0], height: size_value[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
                    dimension: wgpu::TextureDimension::D2, format: MASK, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default());
                let link = m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: plan, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }] });
                self.mask = Some((view, link, size_value));
            }
            if let Some((view, ..)) = &self.mask {
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], ..Default::default() });
                p.set_pipeline(tube);
                p.set_bind_group(0, &link_value, &[]);
                p.draw(0..3, 0..1);
            }
        }
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &scene.view_value, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })], ..Default::default() });
            p.set_pipeline(&self.tube);
            p.set_bind_group(0, &link_value, &[]);
            if let (Some(_), Some((_, link, _))) = (&self.tube_mask, &self.mask) { p.set_bind_group(1, link, &[]); }
            p.draw(0..3, 0..1);
        }
        m.file.submit([e.finish()]);
    }
}

/// Origin of a bone, placed in the world by the object's matrix.
fn product_point(os: &Mat4, object: &Mat4) -> [f32; 4] { std::array::from_fn(|k| (0..4).map(|i| os[3][i] * object[i][k]).sum()) }

#[cfg(test)]
mod tests {
    use super::*;
    const A: Affine = Affine { m: [[2.0, 0.5, 0.0], [0.0, -1.5, 0.3], [0.2, 0.0, 1.1]], t: [10.0, -4.0, 30.0] };

    #[test]
    fn inverse_bring_back_at_depart() {
        let p = A.then_value(&A.inverse().unwrap()).apply([3.0, -7.0, 12.0]);
        for (a, b) in p.iter().zip([3.0, -7.0, 12.0]) { assert!((a - b).abs() < 1e-3, "{p:?}"); }
    }
    #[test]
    fn plus_pres_light_a_plus_large_depth() {
        let to_value = unit([0.3, -0.8, 0.2]);
        let c = frame_value(to_value, axes(to_value, 1.0), [5.0, 0.0, -3.0], 50.0, 50.0, 75.0, 100.0 / 1024.0);
        let (bottom, top_value) = (c.apply([5.0, 0.0, -3.0]), c.apply([5.0 + to_value[0] * 10.0, to_value[1] * 10.0, -3.0 + to_value[2] * 10.0]));
        assert!(top_value[2] > bottom[2] && bottom[0].abs() < 0.01 && bottom[1].abs() < 0.01 && (top_value[0] - bottom[0]).abs() < 1e-3);
        for direction_value in [1.0, -1.0] { let c = frame_value(to_value, axes(to_value, direction_value), [0.0; 3], 50.0, 50.0, 75.0, 100.0 / 1024.0); assert!(-dot(c.m.map(|l| l[0]), cross(c.m.map(|l| l[1]), c.m.map(|l| l[2]))) * direction_value > 0.0); }
    }
}
