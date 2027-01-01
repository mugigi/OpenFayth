//! Native graphics engine: assets from the disc image -> GPU. One source for Vulkan (PC) and OpenGL ES (Linux handhelds).
//! No console graphics packets: the game logic only provides the map, the camera and the mood.
pub mod ambience;
pub mod map;
pub use ffx_packs;
pub mod battle_lines;
pub mod battle_ui;
pub mod effects;
mod gpu_times;
pub mod half_effects;
pub mod enlarge;
pub mod map_effects;
pub mod smooth_motion;
pub mod backdrops;
pub mod widescreen;
pub mod interface;
pub mod help_pages;
pub mod interface_text;
pub mod mdc;
pub mod menus;
pub mod more_menus;
pub mod menu_text;
pub mod menu_textures;
pub mod weather;
pub mod minimap;
pub mod ripples;
pub mod module_drawings;
pub mod module_screens;
pub mod module_surroundings;
pub mod module_blurs;
pub mod module_blades;
pub mod module_meshes;
pub mod module_particles;
pub mod module_extras;
pub mod module_others;
pub mod shadows;
pub mod characters;
pub mod post;
pub mod presenter;
pub mod color_ramps;
pub mod refraction;
pub mod spells;
pub mod sharp_font;
pub mod crisp_words;
pub mod button_style;
pub mod sphere_grid;
pub mod module_flashes;
pub mod compose;
pub mod borders;
pub mod sphere_grid_2d;
pub mod video;
pub mod video_scene;
use map::{MapReady, Blend, VertexValue};

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Parameters of an image, supplied by the game logic.
#[derive(Clone, Copy)]
pub struct Ambience {
    /// Map -> game screen, row-vector convention: x,y in pixels centred on 2048, z 24 bits, w > 0 in front.
    pub matrix: [[f32; 4]; 4],
    /// Logical size of the game screen.
    pub screen: [f32; 2],
    pub mist_color: [f32; 3],
    /// Slope (per unit of w) and floor of the fog factor, 1 = no fog.
    pub mist: [f32; 2],
    /// Tint of the scene: factor then addition (0..1) on the vertex colours of the scenery.
    pub tint: [[f32; 4]; 2],
    /// X and Z axes of the reflection (reflection layers of the scenery), in the map world; zero = none.
    pub reflection: [[f32; 4]; 2],
}

/// Untinted scene.
pub const WITHOUT_TINT: [[f32; 4]; 2] = [[1.0; 4], [0.0; 4]];

/// Middle of the screen in game coordinates (2048), shifted by half a pixel: the console computes a pixel at its corner, the GPU
/// at its centre. Without this shift, one pixel in two overflows at the joints of repeated textures (light lines). A
/// half sixteenth of a pixel (not the game's vertices) is missing so that an edge placed on a whole pixel always covers it.
pub(crate) const CENTER: f32 = 2048.0 - (0.5 - 1.0 / 32.0);

/// PCI number of the maker of the graphics card in use, 0 until it is known.
pub static VENDOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Internal width of a 16:9 image, for 512 in 4:3 (height 416 in both cases).
pub const WIDTH_169: u32 = 684;
/// Share of the width taken by the original screen: 1 in 4:3, 512/684 in 16:9 (bits of an f32).
static TIGHTEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
/// Place of a game address in `Ctx::ram`: the 32 MB, then the 16 KB of fast memory (0x7000_0000),
/// where the effect scripts prepare their drawing requests. A snapshot without this area reads zeros there.
pub fn place(address_value: u32) -> usize {
    if address_value >> 28 == 7 { 0x0200_0000 + (address_value & 0x3fff) as usize } else { (address_value & 0x01ff_ffff) as usize }
}

#[cfg(test)]
mod trial_place {
    #[test]
    fn fast_memory_a_part() {
        assert_eq!(super::place(0x7000_0100), 0x0200_0100);
        assert_eq!(super::place(0x2012_3456), 0x0012_3456);
        assert_eq!(super::place(0x8000_0010), 0x10);
    }
}

/// Format of the following images. In 16:9 the game screen stays in the centre, at its proportions, and the 3D continues on each side.
pub fn rule_wide(wide_value: bool) {
    let part = if wide_value { 512.0 / WIDTH_169 as f32 } else { 1.0f32 };
    TIGHTEN.store(part.to_bits(), std::sync::atomic::Ordering::Relaxed);
}
pub fn tighten() -> f32 { f32::from_bits(TIGHTEN.load(std::sync::atomic::Ordering::Relaxed)) }

/// Game screen -> clip space. The perspective division stays on the GPU; z increases when approaching.
pub fn clip_matrix(m: &[[f32; 4]; 4], screen: [f32; 2]) -> [[f32; 4]; 4] {
    // Effect floors have their own size: only the screen widens.
    let tighten = if screen == [512.0, 416.0] { tighten() } else { 1.0 };
    let mut r = [[0.0; 4]; 4];
    for i in 0..4 {
        let [x, y, z, w] = m[i];
        r[i] = [(x - CENTER * w) * 2.0 * tighten / screen[0], -(y - CENTER * w) * 2.0 / screen[1], z / 16_777_216.0, w];
    }
    r
}

/// Image wider than the game screen.
pub fn wide_value() -> bool { tighten() < 1.0 }

pub struct MapGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// [image][edges]
    images: Vec<[wgpu::BindGroup; 4]>,
    groups: Vec<map::Group>,
}

pub struct Engine {
    /// Background colour 0x00BBGGRR.
    background: std::sync::atomic::AtomicU32,
    /// Last view set and absence of tint: framing of the scenery groups.
    current_view: std::sync::Mutex<([[f32; 4]; 4], bool)>,
    /// Content of `view_value` (null like the new buffer): nothing is sent back if it does not change.
    sent_view: std::sync::Mutex<[u32; 40]>,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub file: wgpu::Queue,
    /// Opaque scenery from the nearest to the farthest. Useless on a PowerVR, which finds the visible pixels by itself: there the
    /// fewest calls win.
    pub(crate) near_first: bool,
    /// Trials: time spent by the card on each part of a picture.
    times: Option<gpu_times::GpuTimes>,
    pub name_value: String,
    view_value: wgpu::Buffer,
    pub link_view: wgpu::BindGroup,
    /// Planes shared by all the layers: group 0 = view, group 1 = image + filter.
    pub plan_view: wgpu::BindGroupLayout,
    pub plan_image: wgpu::BindGroupLayout,
    /// One filter per edge combination (bit 0: S, bit 1: T).
    filters: [wgpu::Sampler; 4],
    filters_hd: [wgpu::Sampler; 4],
    /// Sea and waves (`send_image_calm`): the smallest levels are left out, they would erase the waves.
    filters_calm: [wgpu::Sampler; 4],
    /// Anisotropic filter chosen by the player: filters and making of the reduced levels; absent = original image.
    ends: std::sync::Mutex<Option<[wgpu::Sampler; 4]>>,
    /// [blend][fog]
    tubes: [[wgpu::RenderPipeline; 2]; 3],
}

pub fn bytes_value<T: Copy>(v: &[T]) -> &[u8] {
    // `repr(C)` types without padding only (Vertex, f32, u32).
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

/// GPU buffer filled once, from any thread that may use the device.
pub(crate) fn upload_buffer<T: Copy>(device: &wgpu::Device, file: &wgpu::Queue, v: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let b = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (std::mem::size_of_val(v) as u64).max(4), usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    file.write_buffer(&b, 0, bytes_value(v));
    b
}

fn levels_count(i: &map::Image, reduced: bool) -> u32 { if reduced { i.width_value.max(i.height_value).max(1).ilog2() + 1 } else { 1 } }

/// RGBA8 texture of an image, with its reduced levels if `reduced` (made here when `done_value` is empty).
pub(crate) fn upload_image(device: &wgpu::Device, file: &wgpu::Queue, i: &map::Image, done_value: &[(Vec<u8>, [u32; 2])], reduced: bool) -> wgpu::Texture {
    // Video screens are also the target of the conversion pass (video_scene).
    let target_value = if i.key_value.est_film() { wgpu::TextureUsages::RENDER_ATTACHMENT } else { wgpu::TextureUsages::empty() };
    let size_value = wgpu::Extent3d { width: i.width_value, height: i.height_value, depth_or_array_layers: 1 };
    let levels_value = levels_count(i, reduced);
    let t = device.create_texture(&wgpu::TextureDescriptor { label: None, size: size_value, mip_level_count: levels_value, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | target_value, view_formats: &[] });
    file.write_texture(t.as_image_copy(), &i.rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * i.width_value), rows_per_image: None }, size_value);
    let computed;
    let done_value = if levels_value > 1 && done_value.is_empty() { computed = reductions(i); &computed[..] } else { done_value };
    for (n, (bytes_value, [l, h])) in (1..levels_value).zip(done_value) {
        let (l, h) = (*l, *h);
        file.write_texture(wgpu::TexelCopyTextureInfo { mip_level: n, ..t.as_image_copy() }, bytes_value,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * l), rows_per_image: None }, wgpu::Extent3d { width: l, height: h, depth_or_array_layers: 1 });
    }
    t
}

/// Waits for a future wgpu (always ready immediately on native).
fn wait<F: std::future::Future>(f: F) -> F::Output {
    struct NothingValue;
    impl std::task::Wake for NothingValue { fn wake(self: std::sync::Arc<Self>) {} }
    let w = std::sync::Arc::new(NothingValue).into();
    let mut c = std::task::Context::from_waker(&w);
    let mut f = std::pin::pin!(f);
    loop { if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut c) { return v; } std::thread::yield_now(); }
}

/// `glGetStringi` of the driver, for the test `FFX_GL_WITHOUT_STORAGE`.
#[cfg(any(target_os = "linux", target_os = "android"))]
static REAL_GET_STRINGI: std::sync::atomic::AtomicPtr<()> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Test (OpenGL ES console only): caches `GL_EXT_buffer_storage`, with which wgpu creates and destroys a GL buffer on each send.
#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe extern "system" fn without_storage(name_value: u32, rank: u32) -> *const u8 {
    const EXTENSIONS: u32 = 0x1f03;
    // SAFETY: address of `glGetStringi`, set before this function is given to wgpu.
    let real: unsafe extern "system" fn(u32, u32) -> *const u8 = unsafe { std::mem::transmute(REAL_GET_STRINGI.load(std::sync::atomic::Ordering::Relaxed)) };
    let p = unsafe { real(name_value, rank) };
    if name_value == EXTENSIONS && !p.is_null() && unsafe { std::ffi::CStr::from_ptr(p.cast()) }.to_bytes() == b"GL_EXT_buffer_storage" { c"GL_FFX_masquee".as_ptr().cast() } else { p }
}

/// The game discards all the scenery's back faces (mask 0xA000 of yirender, constant): a face is seen from the
/// front when its vertices turn clockwise on the screen.
pub(crate) const FACES_MAP: wgpu::PrimitiveState = wgpu::PrimitiveState {
    topology: wgpu::PrimitiveTopology::TriangleList, strip_index_format: None, front_face: wgpu::FrontFace::Cw,
    cull_mode: Some(wgpu::Face::Back), unclipped_depth: false, polygon_mode: wgpu::PolygonMode::Fill, conservative: false,
};

/// Reduced versions of an image, from half down to 1x1.
pub fn reductions(i: &map::Image) -> Vec<(Vec<u8>, [u32; 2])> {
    let mut v: Vec<(Vec<u8>, [u32; 2])> = vec![];
    for _ in 0..i.width_value.max(i.height_value).max(1).ilog2() {
        let next = v.last().map_or_else(|| reduce(&i.rgba, [i.width_value, i.height_value]), |(p, d)| reduce(p, *d));
        v.push(next);
    }
    v
}

/// Next level of an RGBA8 texture: average of 2 x 2 texels, colours weighted by the opacity (no black fringe around the
/// foliage). Done once, at loading: one GPU pass per level and per texture took a second per place on console.
fn reduce(rgba: &[u8], [l, h]: [u32; 2]) -> (Vec<u8>, [u32; 2]) {
    let [rl, rh] = [(l / 2).max(1), (h / 2).max(1)];
    let mut output = Vec::with_capacity((rl * rh * 4) as usize);
    for y in 0..rh {
        let lines_value = [2 * y, (2 * y + 1).min(h - 1)].map(|y| &rgba[(y * l * 4) as usize..][..(l * 4) as usize]);
        for x in 0..rl {
            let columns = [2 * x, (2 * x + 1).min(l - 1)].map(|x| (x * 4) as usize);
            let (mut weighing, mut plain, mut opacity) = ([0u32; 3], [0u32; 3], 0u32);
            for line_value in lines_value {
                for c in columns {
                    let a = line_value[c + 3] as u32;
                    opacity += a;
                    for k in 0..3 { let v = line_value[c + k] as u32; weighing[k] += v * a; plain[k] += v; }
                }
            }
            output.extend((0..3).map(|k| if opacity == 0 { (plain[k] + 2) / 4 } else { (weighing[k] + opacity / 2) / opacity } as u8));
            output.push(((opacity + 2) / 4) as u8);
        }
    }
    (output, [rl, rh])
}

#[cfg(test)]
mod trials_reduce {
    use super::reduce;

    #[test]
    fn average_weighted_per_opacity() {
        let image = [[200, 100, 0, 255], [0, 0, 0, 0], [100, 100, 0, 255], [0, 0, 0, 0]].concat();
        assert_eq!(reduce(&image, [2, 2]), (vec![150, 100, 0, 128], [1, 1]));
        // Transparent everywhere: the colour stays, for the filters.
        let empty_value = [[40, 0, 0, 0], [80, 0, 0, 0]].concat();
        assert_eq!(reduce(&empty_value, [2, 1]), (vec![60, 0, 0, 0], [1, 1]));
        assert_eq!(reduce(&[7; 8 * 4 * 4], [8, 4]), (vec![7; 4 * 2 * 4], [4, 2]));
    }
}

impl Engine {
    /// `gles`: forces OpenGL ES (Linux handhelds); otherwise Vulkan.
    pub fn new_value(gles: bool) -> Result<Engine, String> {
        Self::with_window(gles, None).map(|(m, _)| m)
    }

    /// Same engine with a display surface. The handles must designate a window that lives longer than the surface.
    /// On a Mac, `ns_view` holds the `CAMetalLayer` of the window.
    pub fn with_window(gles: bool, window: Option<(wgpu::rwh::RawDisplayHandle, wgpu::rwh::RawWindowHandle)>) -> Result<(Engine, Option<wgpu::Surface<'static>>), String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: if cfg!(target_os = "macos") { wgpu::Backends::METAL } else if gles { wgpu::Backends::GL } else { wgpu::Backends::VULKAN }, ..Default::default() });
        let surface = window.map(|(raw_display_handle, raw_window_handle)| unsafe {
            #[cfg(target_os = "macos")]
            if let wgpu::rwh::RawWindowHandle::AppKit(w) = raw_window_handle {
                return instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(w.ns_view.as_ptr()));
            }
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle, raw_window_handle })
        }).transpose().map_err(|e| e.to_string())?;
        let map_value = wait(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: surface.as_ref(), ..Default::default() })).ok_or("no GPU")?;
        Self::on_map(map_value).map(|m| (m, surface))
    }

    /// Engine in an OpenGL ES context already created and current on this thread (consoles: SDL can open their screen, not wgpu).
    /// # Safety
    /// The context stays current on this thread for the whole life of the engine.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub unsafe fn with_context_gl(mut charge: impl FnMut(&str) -> *const std::ffi::c_void) -> Result<Engine, String> {
        let mask_value = std::env::var_os("FFX_GL_WITHOUT_STORAGE").is_some();
        let charge = move |n: &str| {
            let p = charge(n);
            if !mask_value || n != "glGetStringi" || p.is_null() { return p; }
            REAL_GET_STRINGI.store(p as *mut (), std::sync::atomic::Ordering::Relaxed);
            without_storage as *const std::ffi::c_void
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::empty(), ..Default::default() });
        let exposed = unsafe { wgpu::hal::gles::Adapter::new_external(charge) }.ok_or("OpenGL ES 3.0 absent")?;
        Self::on_map(unsafe { instance.create_adapter_from_hal(exposed) })
    }

    /// The screen of the current OpenGL context, as render target (image flipped: `ParametersPost::return_it`).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn screen_gl(&self, size_value: [u32; 2]) -> wgpu::TextureView {
        let desc = wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: size_value[0], height: size_value[1], depth_or_array_layers: 1 }, mip_level_count: 1,
            sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] };
        // SAFETY: default buffer of this device's context, same description.
        let t = unsafe { self.device.create_texture_from_hal::<wgpu::hal::api::Gles>(wgpu::hal::gles::Texture::default_framebuffer(FORMAT), &desc) };
        t.create_view(&Default::default())
    }

    fn on_map(map_value: wgpu::Adapter) -> Result<Engine, String> {
        let name_value = format!("{:?} {}", map_value.get_info().backend, map_value.get_info().name);
        let (i, l) = (map_value.get_info(), map_value.limits());
        VENDOR.store(i.vendor, std::sync::atomic::Ordering::Relaxed);
        // Written before the device is created: only a hint if a console's driver refuses it.
        eprintln!("ENGINE driver {name_value} | {} {} | texture {} uniform {} alignment {} blocks {} targets {} attributes {} buffers {} varyings {}", i.driver, i.driver_info,
            l.max_texture_dimension_2d, l.max_uniform_buffer_binding_size, l.min_uniform_buffer_offset_alignment, l.max_uniform_buffers_per_shader_stage,
            l.max_color_attachments, l.max_vertex_attributes, l.max_vertex_buffers, l.max_inter_stage_shader_components);
        // GLES 3.0 limits: the same code runs on both targets. A single colour target: the WebGL2 profile asks for 8,
        // OpenGL ES 3.0 guarantees only 4, and no pass of the engine uses more than one.
        let limits_value = wgpu::Limits { max_color_attachments: 1, ..wgpu::Limits::downlevel_webgl2_defaults().using_resolution(map_value.limits()) };
        // Compressed images of the texture packs: PC maps only.
        let compressed = map_value.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
        let timed = gpu_times::wanted() && map_value.features().contains(gpu_times::FEATURES);
        let compressed = if timed { compressed | gpu_times::FEATURES } else { compressed };
        let (device, file) = wait(map_value.request_device(&wgpu::DeviceDescriptor { required_limits: limits_value, required_features: compressed, ..Default::default() }, None))
            .map_err(|e| e.to_string())?;
        let plan_view = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, count: None,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } }] });
        let plan_image = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) }] });
        let view_value = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 160, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let link_view = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &plan_view, entries: &[wgpu::BindGroupEntry { binding: 0, resource: view_value.as_entire_binding() }] });
        let edge = |b: usize| if b != 0 { wgpu::AddressMode::ClampToEdge } else { wgpu::AddressMode::Repeat };
        let filters = std::array::from_fn(|b| device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: edge(b & 1), address_mode_v: edge(b & 2),
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }));
        let filters_hd = std::array::from_fn(|b| device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: edge(b & 1), address_mode_v: edge(b & 2),
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::FilterMode::Linear, ..Default::default() }));
        let filters_calm = std::array::from_fn(|b| device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: edge(b & 1), address_mode_v: edge(b & 2), lod_max_clamp: 2.5,
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::FilterMode::Linear, ..Default::default() }));
        let code = device.create_shader_module(wgpu::include_wgsl!("scenery.wgsl"));
        let plan = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan_view, &plan_image], push_constant_ranges: &[] });
        let tube = |m: Blend, mist: bool| {
            use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
            let blend = match m {
                Blend::Opaque => None,
                Blend::Alpha => Some(F::OneMinusSrcAlpha),
                Blend::Additive => Some(F::One),
            }.map(|d| wgpu::BlendState { color: B { src_factor: F::SrcAlpha, dst_factor: d, operation: O::Add }, alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None, layout: Some(&plan),
                vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<VertexValue>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4] }] },
                primitive: FACES_MAP,
                // z increases when approaching; the translucent ones are masked without writing the depth.
                // Two solid faces coinciding: the first drawn stays, as in the game (door of Baaj's room).
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: m == Blend::Opaque,
                    depth_compare: if m == Blend::Opaque { wgpu::CompareFunction::Greater } else { wgpu::CompareFunction::GreaterEqual }, stencil: Default::default(), bias: Default::default() }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(if mist { "fragment_mist" } else { "fragment" }), compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                multiview: None, cache: None,
            })
        };
        let tubes = [Blend::Opaque, Blend::Alpha, Blend::Additive].map(|m| [tube(m, false), tube(m, true)]);
        Ok(Engine { times: timed.then(|| gpu_times::GpuTimes::new(&device)), background: Default::default(), current_view: Default::default(), sent_view: [0; 40].into(), adapter: map_value, device, file, near_first: !name_value.contains("PowerVR"), name_value, view_value, link_view, plan_view, plan_image, filters, filters_hd, filters_calm, ends: Default::default(), tubes })
    }

    /// GPU buffer filled once.
    pub fn buffer_value<T: Copy>(&self, v: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer { upload_buffer(&self.device, &self.file, v, usage) }

    /// Sends an RGBA8 image to the GPU; one link per edge combination (see `Group::edges`), in group 1 of the shaders.
    pub fn send_image(&self, i: &map::Image) -> [wgpu::BindGroup; 4] { self.send_image_kept(i).1 }

    /// Like `send_image`, and returns the texture so it can be rewritten later (video screens).
    pub(crate) fn send_image_kept(&self, i: &map::Image) -> (wgpu::Texture, [wgpu::BindGroup; 4]) { self.send_image_with(i, &[]) }

    /// Like `send_image_kept`, with the reduced versions already made (`reductions`) or none.
    pub(crate) fn send_image_with(&self, i: &map::Image, done_value: &[(Vec<u8>, [u32; 2])]) -> (wgpu::Texture, [wgpu::BindGroup; 4]) {
        let ends = if i.key_value.est_film() { None } else { self.ends.lock().unwrap().clone() };
        self.send_image_filtered(i, done_value, ends)
    }

    /// Image that slides over a surface of the scene (sea, waves). Seen from the side and far away, its details are smaller
    /// than a pixel: the original image alone jumps from one to another at each picture and the sea flickers. The reduced
    /// levels calm it, at no cost for the graphics chip.
    pub(crate) fn send_image_calm(&self, i: &map::Image) -> [wgpu::BindGroup; 4] { self.send_image_filtered(i, &[], Some(self.ends.lock().unwrap().clone().unwrap_or_else(|| self.filters_calm.clone()))).1 }

    fn send_image_filtered(&self, i: &map::Image, done_value: &[(Vec<u8>, [u32; 2])], ends: Option<[wgpu::Sampler; 4]>) -> (wgpu::Texture, [wgpu::BindGroup; 4]) {
        let t = upload_image(&self.device, &self.file, i, done_value, ends.is_some());
        let links = self.links_with(&t.create_view(&Default::default()), ends.as_ref().unwrap_or(&self.filters));
        (t, links)
    }

    /// Links of a texture sent ahead (`upload_image`); `None` if the player's filter now asks for other reduced levels.
    pub(crate) fn links_ahead(&self, i: &map::Image, t: &wgpu::Texture) -> Option<[wgpu::BindGroup; 4]> {
        let ends = self.ends.lock().unwrap().clone();
        (t.mip_level_count() == levels_count(i, ends.is_some())).then(|| self.links_with(&t.create_view(&Default::default()), ends.as_ref().unwrap_or(&self.filters)))
    }

    /// Can this engine show texture packs? Always: chips without BC get a decoded copy.
    pub fn read_packs(&self) -> bool { true }

    /// What pack images may be on this chip. Decoded copies are kept small (handheld memory).
    pub(crate) fn pack_caps(&self) -> ffx_packs::Caps {
        let bc = self.device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let max = self.device.limits().max_texture_dimension_2d;
        ffx_packs::Caps { bc, max_size: if bc { max } else { max.min(1024) } }
    }

    /// Player's pack images for these textures (`None`: keep the one from disc).
    pub(crate) fn images_hd(&self, images: &[map::Image]) -> Vec<Option<[wgpu::BindGroup; 4]>> {
        let Some(pack) = ffx_packs::active_value() else { return images.iter().map(|_| None).collect() };
        let names_value: Vec<_> = images.iter().map(|i| i.name_value).collect();
        pack.read_all(&names_value, self.pack_caps()).into_iter().map(|i| i.map(|i| self.send_hd(&i))).collect()
    }

    fn send_hd(&self, i: &ffx_packs::ImageHd) -> [wgpu::BindGroup; 4] { self.links_hd(&self.texture_hd(i)) }

    pub(crate) fn texture_hd(&self, i: &ffx_packs::ImageHd) -> wgpu::Texture { self.texture_hd_layers(i, 1) }

    /// Pack image as a texture of `layers` identical layers (OpenGL needs two to bind it as an array).
    pub(crate) fn texture_hd_layers(&self, i: &ffx_packs::ImageHd, layers: u32) -> wgpu::Texture {
        use ffx_packs::Format;
        let format = match i.format { Format::Rgba8 => wgpu::TextureFormat::Rgba8Unorm, Format::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            Format::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm, Format::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm, Format::Bc7 => wgpu::TextureFormat::Bc7RgbaUnorm };
        let (side, bytes) = i.format.block();
        let (side, bytes) = (side as u32, bytes as u32);
        let size = |n: usize| [(i.width_value >> n).max(1), (i.height_value >> n).max(1)];
        let extent = |[width, height]: [u32; 2]| wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let t = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { depth_or_array_layers: layers, ..extent(size(0)) },
            mip_level_count: i.levels_value.len() as u32, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        for (n, data) in i.levels_value.iter().enumerate() {
            let blocks = size(n).map(|v| v.div_ceil(side));
            for z in 0..layers {
                self.file.write_texture(wgpu::TexelCopyTextureInfo { mip_level: n as u32, origin: wgpu::Origin3d { x: 0, y: 0, z }, ..t.as_image_copy() }, data,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes * blocks[0]), rows_per_image: None }, extent(blocks.map(|b| side * b)));
            }
        }
        t
    }

    /// Filters of the pack images: the player's, otherwise linear with the reduced levels.
    pub(crate) fn filters_pack(&self) -> [wgpu::Sampler; 4] { self.ends.lock().unwrap().clone().unwrap_or_else(|| self.filters_hd.clone()) }

    pub(crate) fn links_hd(&self, t: &wgpu::Texture) -> [wgpu::BindGroup; 4] { self.links_with(&t.create_view(&Default::default()), &self.filters_pack()) }

    /// One texture with each of the four filters (repeated or clamped in U, in V).
    pub(crate) fn links_image(&self, view_value: &wgpu::TextureView) -> [wgpu::BindGroup; 4] { self.links_with(view_value, &self.filters) }

    /// Anisotropic filter (2 to 16; 1 = none) of the images sent afterwards: the maps already loaded must be sent again.
    /// `n`: 1 = original image, 0 = reduced levels without anisotropy.
    pub fn rule_anisotropy(&self, n: u16) {
        // The driver may not offer it: the reduced levels remain, which already calm the shimmer in the distance.
        let offered = self.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        let edge = |b: usize| if b != 0 { wgpu::AddressMode::ClampToEdge } else { wgpu::AddressMode::Repeat };
        *self.ends.lock().unwrap() = (n != 1).then(|| std::array::from_fn(|b| self.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: edge(b & 1), address_mode_v: edge(b & 2), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear, anisotropy_clamp: if offered { n.max(1) } else { 1 }, ..Default::default() })));
    }

    fn links_with(&self, view_value: &wgpu::TextureView, filters: &[wgpu::Sampler; 4]) -> [wgpu::BindGroup; 4] {
        std::array::from_fn(|b| self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan_image, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view_value) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&filters[b]) }] }))
    }

    /// Sends a map to the GPU (once per map change).
    pub fn charge(&self, p: &MapReady) -> MapGpu {
        let images = p.images.iter().map(|i| self.send_image(i)).collect();
        MapGpu { vertices: self.buffer_value(&p.vertices, wgpu::BufferUsages::VERTEX), indices: self.buffer_value(&p.indices, wgpu::BufferUsages::INDEX), images, groups: p.groups.clone() }
    }

    pub fn depth_value(&self, l: u32, h: u32) -> wgpu::TextureView {
        self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: l, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: DEPTH, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default())
    }

    /// One image = ONE render pass: `drawings` receives the open pass and adds each layer to it, in the order
    /// scenery, characters, effects, interface. No reread nor composition by the processor.
    pub fn image(&self, target_value: &wgpu::TextureView, depth_value: &wgpu::TextureView, drawings: impl FnOnce(&mut wgpu::RenderPass)) {
        let c = self.background.load(std::sync::atomic::Ordering::Relaxed).to_le_bytes().map(|v| v as f64 / 255.0);
        let background = wgpu::Color { r: c[0], g: c[1], b: c[2], a: 1.0 };
        let mut e = self.device.create_command_encoder(&Default::default());
        drawings(&mut e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(background), store: wgpu::StoreOp::Store } })],
            // The depth is never reread: nothing to copy to memory on a tile-based GPU.
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth_value, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
            ..Default::default() }));
        self.file.submit([e.finish()]);
    }

    /// Extra pass on an image already drawn, without clearing it (2D over the screen filters).
    pub fn per_over(&self, target_value: &wgpu::TextureView, depth_value: &wgpu::TextureView, drawings: impl FnOnce(&mut wgpu::RenderPass)) {
        let mut e = self.device.create_command_encoder(&Default::default());
        drawings(&mut e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth_value, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
            ..Default::default() }));
        self.file.submit([e.finish()]);
    }

    /// Continuation of an image started by `image_with_depth`: colour and depth kept.
    pub fn next_here(&self, target_value: &wgpu::TextureView, depth_value: &wgpu::TextureView, guard_depth: bool, drawings: impl FnOnce(&mut wgpu::RenderPass)) {
        let mut e = self.device.create_command_encoder(&Default::default());
        let end_value = if guard_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard };
        drawings(&mut e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth_value, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: end_value }), stencil_ops: None }),
            ..Default::default() }));
        self.file.submit([e.finish()]);
    }

    /// Background colour of the image (see `ambiance::background_from_ram`); black by default.
    pub fn rule_background(&self, [r, v, b]: [u8; 3]) { self.background.store(u32::from_le_bytes([r, v, b, 0]), std::sync::atomic::Ordering::Relaxed); }

    /// Camera and ambience of the image: to call before `image`.
    pub fn rule_view(&self, a: &Ambience) {
        let mut u = [0f32; 40];
        let clip = clip_matrix(&a.matrix, a.screen);
        *self.current_view.lock().unwrap() = (clip, a.tint == WITHOUT_TINT);
        for (i, l) in clip.iter().enumerate() { u[4 * i..4 * i + 4].copy_from_slice(l); }
        u[16..19].copy_from_slice(&a.mist_color);
        u[19] = a.mist[1];
        u[20] = a.mist[0];
        u[24..28].copy_from_slice(&a.tint[0]);
        u[28..32].copy_from_slice(&a.tint[1]);
        u[32..36].copy_from_slice(&a.reflection[0]);
        u[36..40].copy_from_slice(&a.reflection[1]);
        // Comparison with the LAST bytes written, not with the view of the previous image: the effect floors change the view during
        // the image, and each send takes effect at the next `submit`, in order.
        let bits = u.map(f32::to_bits);
        let mut sent = self.sent_view.lock().unwrap();
        if *sent != bits {
            *sent = bits;
            self.file.write_buffer(&self.view_value, 0, bytes_value(&u));
        }
    }

    /// View reduced to a matrix, without fog or tint (shadow map); `rule_view` replaces it.
    pub(crate) fn rule_clip(&self, clip: &[[f32; 4]; 4]) {
        let mut u = [0f32; 40];
        *self.current_view.lock().unwrap() = (*clip, true);
        for (i, l) in clip.iter().enumerate() { u[4 * i..4 * i + 4].copy_from_slice(l); }
        u[24..28].fill(1.0);
        u[19] = 1.0;
        *self.sent_view.lock().unwrap() = u.map(f32::to_bits);
        self.file.write_buffer(&self.view_value, 0, bytes_value(&u));
    }

    /// Adds the scenery to the pass. Returns the number of draw calls.
    pub fn draw_scenery(&self, p: &mut wgpu::RenderPass, map_value: &MapGpu, a: &Ambience) -> usize {
        let clip = clip_matrix(&a.matrix, a.screen);
        p.set_bind_group(0, &self.link_view, &[]);
        p.set_vertex_buffer(0, map_value.vertices.slice(..));
        p.set_index_buffer(map_value.indices.slice(..), wgpu::IndexFormat::Uint32);
        let mut n = 0;
        for g in map_value.groups.iter().filter(|g| !outside_field(&clip, g.min, g.max)) {
            p.set_pipeline(&self.tubes[g.blend_value as usize][g.fog as usize]);
            p.set_bind_group(1, &map_value.images[g.image][g.edges as usize], &[]);
            p.draw_indexed(g.indices.clone(), 0, 0..1);
            n += 1;
        }
        n
    }

    /// Reads back a target (tests only: the game presents directly to the screen).
    pub fn reread(&self, t: &wgpu::Texture) -> Vec<u8> {
        let (l, h) = (t.width(), t.height());
        let step = (4 * l).next_multiple_of(256);
        let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (step * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = self.device.create_command_encoder(&Default::default());
        e.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &b, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(step), rows_per_image: None } }, t.size());
        self.file.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::Maintain::Wait);
        let d = b.slice(..).get_mapped_range();
        (0..h as usize).flat_map(|y| d[y * step as usize..y * step as usize + 4 * l as usize].to_vec()).collect()
    }
}

/// Box entirely inside the game's volume (see `sort_du_volume` in ambience.wgsl): no face to remove.
fn in_volume(m: &[[f32; 4]; 4], min: [f32; 3], max: [f32; 3]) -> bool {
    if m[0][3] == 0.0 && m[1][3] == 0.0 && m[2][3] == 0.0 { return true; }
    // Margin of a thousandth: the GPU does not compute exactly as here.
    (0..8).all(|k| {
        let p = [if k & 1 == 0 { min[0] } else { max[0] }, if k & 2 == 0 { min[1] } else { max[1] }, if k & 4 == 0 { min[2] } else { max[2] }, 1.0];
        let h: [f32; 4] = std::array::from_fn(|c| (0..4).map(|i| m[i][c] * p[i]).sum());
        let w = h[3] * 0.999;
        w > 0.0 && h[0].abs() <= 1983.0 / 256.0 * w && h[1].abs() <= 1983.0 / 208.0 * w && h[2] <= w && h[2] >= 0.001 * w.min(1.0)
    })
}

/// Box entirely on one same side of the visible volume.
fn outside_field(m: &[[f32; 4]; 4], min: [f32; 3], max: [f32; 3]) -> bool {
    let mut outside = 0b11111u8;
    for k in 0..8 {
        let p = [if k & 1 == 0 { min[0] } else { max[0] }, if k & 2 == 0 { min[1] } else { max[1] }, if k & 4 == 0 { min[2] } else { max[2] }, 1.0];
        let h: [f32; 4] = std::array::from_fn(|c| (0..4).map(|i| m[i][c] * p[i]).sum());
        outside &= (h[0] < -h[3]) as u8 | ((h[0] > h[3]) as u8) << 1 | ((h[1] < -h[3]) as u8) << 2 | ((h[1] > h[3]) as u8) << 3 | ((h[3] <= 0.0) as u8) << 4;
    }
    outside != 0
}

#[cfg(test)]
mod tests {
    use wgpu::naga::{front::wgsl, valid::{Capabilities, ValidationFlags, Validator}};

    /// Each complete shader is parsed and validated, without a GPU nor a compilation of the game.
    #[test]
    fn shaders_valid() {
        let mut errors_value = Vec::new();
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path_value = f.unwrap().path();
            if path_value.extension().is_none_or(|e| e != "wgsl") { continue; }
            let source = std::fs::read_to_string(&path_value).unwrap();
            let name_value = path_value.file_name().unwrap().to_string_lossy().into_owned();
            match wgsl::parse_str(&source) {
                Err(e) => errors_value.push(format!("{name_value} : {}", e.emit_to_string(&source))),
                Ok(m) => if let Err(e) = Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&m) { errors_value.push(format!("{name_value} : {e:?}")) },
            }
        }
        assert!(errors_value.is_empty(), "{}", errors_value.join("\n"));
    }
}
