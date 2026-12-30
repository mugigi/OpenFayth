//! Hookup of the native graphics engine: the game logic runs, but no VU1/GS packet
//! is executed or decoded. At each frame, the game thread copies a few values from its memory (`ImageState`);
//! the engine thread loads the map from the ISO when it changes and draws everything on the GPU.
use ffx_engine::{widescreen::Framing, ambience::{self, ChunksMap, SceneryAnime, SceneryCharge, RenderingState}, effects::{self, Effects, Sprite, Textures}, map, backdrops::{self, BackgroundKey}, weather, compose, color_ramps, spells, sphere_grid::{self, SphereGrid}, menus::{self, CallMenu, Textures as TexturesMenu}, interface::{self, ElementInterface, Interface}, minimap, characters::{self, CharactersState, CharacterGpu, TrackingCharacters}, map::MapReady, post::{InternalTarget, ParametersPost, Post}, presenter::{ModePresentation, Presentation}, smooth_motion, video::{VideoLayer, Video, PACE}, ripples::{self, Waves, ParamWaves}, video_scene::{FilmState, ReaderFilm, TrackingFilm}, Ambience, Engine};
use wgpu::rwh::{RawDisplayHandle, RawWindowHandle};
use crate::settings::{self, Choice};
use std::sync::{atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering}, mpsc, Arc, Mutex};

/// Placement matrix of the map and camera (view x projection) of the game.
const SCREEN: [f32; 2] = [512.0, 416.0];

/// What the game logic provides for a frame.
struct ImageState { /** Combat engaged or requested. */ battle: bool, /** Place of the interface in a wide frame. */ framing: Framing, /** Scenery pieces to draw into a texture. */ floors: Vec<spells::FloorEffect>, /** Screenshot requested by an effect; true: the picture shown before this one. */ photo_effects: Option<bool>, /** Freeze this picture for a cross-fade. */ photo: bool, id_map: u32, view_value: Ambience, background: [u8; 3], scenery_value: RenderingState, sprites: Vec<Sprite>, halos: Vec<weather::Halo>, sorts: Vec<Sprite>, /** Textures of the spell module, only when it changes. */ textures_sorts: Option<Textures>, images_sorts: Vec<(u64, map::Image)>, /** Gradient palettes of the spells, applied by the GPU. */ gradients: Vec<color_ramps::Ramp>, /** Textures composed by the effect scripts, layer by layer. */ layers: Vec<compose::Layer>, /** Wakka's reels, just after the 2D drawings of `texts.plateau`. */ rolls: Vec<Sprite>, sphere_grid_value: Option<(sphere_grid::State, Option<Vec<u8>>)>, characters_value: CharactersState, backgrounds: File2d, texts: File2d, video: Option<VideoState>, scene_3d: bool, post: ParametersPost, /** "Hamon" screen ripple. */ waves: Option<ParamWaves>, /** Heat haze. */ mists: Vec<Sprite>, /** Video played in the scene. */ film: Option<FilmState>, /** The picture may be stretched to 16:9: 3D scene, without painted scenery nor full-screen display. */ wide_value: bool, /** On top of everything: FPS display, hint of the logos. */ fps: [Option<ElementInterface>; 3], /** Scene frozen by the game (pause, opening of the menu): opacity and brightness, 128 = full. */ freeze: Option<[u32; 2]> }

struct Image { state_value: ImageState, vbl: u64, ppm: Option<String>, window_size: [u32; 2], choice: Choice, /** Settings menu to overlay on the picture. */ menu: Option<map::Image>, /** In-between picture, not one of the game's. */ between: bool }

enum Request {
    Draw(Image),
    /// Trials: the last drawn picture, into a file.
    Reading(String),
    /// Everything above is finished, graphics card included: gives back the engine thread's time and its pictures since the start.
    WaitValue(mpsc::Sender<(std::time::Duration, u32)>),
}

/// What distinguishes two pictures: picture finished by the game, picture of the video, window size.
type ImageKey = (u64, Option<(u32, u32, u32)>, [u32; 2], Choice);

/// Writes an engine picture in PPM format (trials).
fn write_ppm(engine_value: &Engine, image: &InternalTarget, file_value: String) {
    let px = engine_value.reread(&image.texture);
    let mut s = format!("P6\n{} {}\n255\n", image.width_value, image.height_value).into_bytes();
    s.extend(px.chunks_exact(4).flat_map(|q| [q[0], q[1], q[2]]));
    let _ = std::fs::write(file_value, s);
}

/// System handles of the game window: valid as long as the SDL window exists (the engine thread stops before it).
pub struct Handles(pub RawDisplayHandle, pub RawWindowHandle);
unsafe impl Send for Handles {}

/// Where to display: the system window (Vulkan), or the SDL OpenGL ES context (`FFX_GLES`, the only common path on consoles).
pub enum Display { System(Handles), #[cfg(any(target_os = "linux", target_os = "android"))] Gl(ScreenSdl) }

/// SDL window opened with `SDL_WINDOW_OPENGL`, and the SDL functions that concern it.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub struct ScreenSdl {
    window: *mut std::ffi::c_void,
    create_value: unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void,
    address_value: unsafe extern "C" fn(*const std::ffi::c_char) -> *mut std::ffi::c_void,
    interval: unsafe extern "C" fn(i32) -> i32,
    exchange: unsafe extern "C" fn(*mut std::ffi::c_void),
    bind: unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> i32,
    context: std::cell::Cell<*mut std::ffi::c_void>,
}

/// The window has a new drawing surface: the engine thread must attach its context to it (Android, back from the home screen).
pub static BACK_ON_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// SAFETY: the window lives longer than the engine thread, the only one to use the context.
#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe impl Send for ScreenSdl {}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl ScreenSdl {
    /// Context created on the engine thread, current until the end.
    fn engine_value(&self) -> Result<Engine, String> {
        // SAFETY: SDL2 functions and window valid (see `display_value`).
        unsafe {
            self.context.set((self.create_value)(self.window));
            if self.context.get().is_null() { return Err("SDL_GL_CreateContext: OpenGL ES 3.0 refused".into()); }
            (self.interval)(1);
            Engine::with_context_gl(|name_value| std::ffi::CString::new(name_value).map_or(std::ptr::null(), |n| (self.address_value)(n.as_ptr()) as *const _))
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl ScreenSdl {
    /// Trials only: writes the content of the window (PPM, first line at the top).
    fn reading(&self, [l, h]: [u32; 2], path_value: &str) {
        let mut px = vec![0u8; (4 * l * h) as usize];
        // SAFETY: OpenGL ES signature; 0x1908 = RGBA, 0x1401 = bytes, 0x8ca8 = buffer read (0: the window).
        unsafe {
            let (bind_value, read_data) = ((self.address_value)(c"glBindFramebuffer".as_ptr()), (self.address_value)(c"glReadPixels".as_ptr()));
            if bind_value.is_null() || read_data.is_null() { return; }
            std::mem::transmute::<_, unsafe extern "C" fn(u32, u32)>(bind_value)(0x8ca8, 0);
            std::mem::transmute::<_, unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut u8)>(read_data)(0, 0, l as i32, h as i32, 0x1908, 0x1401, px.as_mut_ptr());
        }
        let mut output = format!("P6\n{l} {h}\n255\n").into_bytes();
        for line_value in px.chunks_exact(4 * l as usize).rev() { output.extend(line_value.chunks_exact(4).flat_map(|q| [q[0], q[1], q[2]])); }
        let _ = std::fs::write(path_value, output);
    }
}

/// `FFX_GLES`: rendering goes through OpenGL ES (Linux handhelds).
pub fn gles() -> bool { cfg!(any(target_os = "linux", target_os = "android")) && std::env::var_os("FFX_GLES").is_some() }

/// To call before `SDL_CreateWindow`: requests an OpenGL ES 3.0 context. Without a colour request, SDL accepts a 16-bit screen
/// (banding in gradients); the window depth is not used, the engine has its own.
pub fn prepare_gles(lib: &libloading::Library) {
    // SAFETY: public SDL2 signature; 21 = profile (4 = ES), 17 and 18 = version, 0 to 2 = colour bits, 6 = depth.
    unsafe { if let Ok(rule) = lib.get::<unsafe extern "C" fn(i32, i32) -> i32>(b"SDL_GL_SetAttribute\0") { for (a, v) in [(21, 4), (17, 3), (18, 0), (0, 8), (1, 8), (2, 8), (6, 0)] { rule(a, v); } } }
}

/// Display in the SDL window; `None`: off-screen rendering.
pub fn display_value(lib: &libloading::Library, window: *mut std::ffi::c_void) -> Option<Display> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if gles() {
        // SAFETY: public SDL2 signatures; the library stays loaded for the whole game.
        return unsafe { Some(Display::Gl(ScreenSdl { window, create_value: *lib.get(b"SDL_GL_CreateContext\0").ok()?, address_value: *lib.get(b"SDL_GL_GetProcAddress\0").ok()?,
            interval: *lib.get(b"SDL_GL_SetSwapInterval\0").ok()?, exchange: *lib.get(b"SDL_GL_SwapWindow\0").ok()?,
            bind: *lib.get(b"SDL_GL_MakeCurrent\0").ok()?, context: std::cell::Cell::new(std::ptr::null_mut()) })) };
    }
    handles_sdl(lib, window).map(Display::System)
}

#[inline(always)]
pub fn active_value() -> bool { ps2_rt::active_engine() }

fn word_value(ram: &[u8], a: u32) -> u32 { u32::from_le_bytes(ram[a as usize..a as usize + 4].try_into().unwrap()) }

/// Game memory: buffer allocated once at startup, never resized (address and size).
static RAM: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
pub fn pose_ram(ram: &[u8]) { let _ = RAM.set((ram.as_ptr() as usize, ram.len())); }

/// Quads of a 2D layer and pictures to send before drawing it (slot, picture).
#[derive(Default)]
struct File2d { quads: Vec<ElementInterface>, images: Vec<(usize, map::Image)>, /** Screen filters cover the quads before them. */ filters: usize, /** The spherier board covers the quads before it. */ plateau: usize }

/// Picture slots of an `Interface`: 0 = white, then in sending order; a freed slot will be reused.
#[derive(Default)]
struct Slots { sent: usize, free_value: Vec<usize>, layers: std::collections::HashMap<BackgroundKey, usize> }

impl Slots {
    fn send_value(&mut self, image: map::Image, file: &mut File2d) -> usize {
        let n = self.reserve();
        file.images.push((n, image));
        n
    }

    fn reserve(&mut self) -> usize { self.free_value.pop().unwrap_or_else(|| { self.sent += 1; self.sent }) }

    /// Painted layers of the map (title screen, 2D scenery), behind or in front of the 3D.
    fn layers(&mut self, ram: &[u8], layers: &[backdrops::Layer], after_3d: bool, file: &mut File2d) {
        let free_value = &mut self.free_value;
        self.layers.retain(|key_value, n| { let guard_value = layers.iter().any(|c| c.key_value == *key_value); if !guard_value { free_value.push(*n); } guard_value });
        for c in layers.iter().filter(|c| c.after_3d == after_3d) {
            let atlas = match self.layers.get(&c.key_value) {
                Some(&n) => n,
                None => {
                    let Some(mut image) = backdrops::decode_layer(ram, c) else { continue };
                    // Logos and title screen: crisp outlines when the picture is larger than the original.
                    if settings::choice().lines_value > 720 && front_screen().is_some() { image = ffx_engine::enlarge::crisp(&image); }
                    let n = self.send_value(image, file);
                    self.layers.insert(c.key_value, n);
                    n
                }
            };
            file.quads.push(ElementInterface { atlas, ..c.element });
        }
    }
}

/// Everything the game displays in 2D: follows the pictures already sent to the engine.
#[derive(Default)]
struct Tracking2 { before_value: Slots, after: Slots, shapes: Option<(u64, Option<usize>)>, menus: TexturesMenu, module_sorts: spells::TrackingTextures, map_copies: u32, plan_sphere_grid: Option<u64>, film: TrackingFilm, /** Map with painted scenery: it only exists in 4:3. */ painted: Option<u32>, /** The last scene fits in a wide picture. */ wide_value: bool, /** Displayed speed and its picture slot. */ speed: (String, Option<usize>), /** Hint of the logos: VBL of the first logo, picture slot, width and kind (keyboard only) of its picture. */ hint: (Option<u32>, Option<usize>, f32, Option<bool>), /** Update: message, picture slot and width. */ update: Option<(String, usize, f32)> }

impl Tracking2 {
    /// Spherier open: its state, and a copy of the memory when its geometry has to be built.
    fn sphere_grid_value(&mut self, ram: &[u8]) -> Option<(sphere_grid::State, Option<Vec<u8>>)> {
        let state_value = if sphere_grid::open_value(ram) { sphere_grid::State::from_ram(ram) } else { None };
        let key_value = state_value.as_ref().map(sphere_grid::fingerprint);
        let new_value = key_value != self.plan_sphere_grid;
        self.plan_sphere_grid = key_value;
        state_value.map(|e| (e, new_value.then(|| ram.to_vec())))
    }

    /// Spell drawings of the picture, and textures of the loaded module if it changed.
    fn sorts(&mut self, ram: &[u8]) -> (Vec<Sprite>, Option<Textures>, Vec<(u64, map::Image)>, Vec<color_ramps::Ramp>) {
        let without_call = ffx_rewritten::engine_hooks::with_spells(|a| a.is_empty());
        let (copies, images) = ffx_rewritten::engine_hooks::copies_image();
        let modules = ffx_rewritten::engine_hooks::modules_image();
        let blurs = ffx_rewritten::engine_hooks::blurs_image();
        if without_call && copies.is_empty() && modules.is_empty() && blurs.is_empty() && ffx_rewritten::engine_hooks::rolls_image().is_empty() { return (Vec::new(), None, images, Vec::new()); }
        let textures = self.module_sorts.refresh(ram);
        // Another fight: the actor at the same address may be another character.
        let map_value = map::file_from_ram(ram).unwrap_or(0);
        if std::mem::replace(&mut self.map_copies, map_value) != map_value || textures.as_ref().is_some_and(|t| !t.same_module) { ffx_rewritten::engine_hooks::forget_textures_copies(); }
        // The modules' own code draws immediately, before the sorted list.
        let mut sprites = modules;
        let mut gradients = Vec::new();
        sprites.extend(ffx_rewritten::engine_hooks::with_spells(|calls| spells::read_sprites_ramps(ram, calls, &mut gradients)));
        // Flat fills (`op_flash_ot`, last slot of the list) always end the list: the game sets them after the blurs.
        let flat_areas = ffx_rewritten::engine_hooks::with_spells(|calls| calls.iter().filter(|a| a.function == spells::OP_FLASH_OT).count());
        let lightning = sprites.split_off(sprites.len() - flat_areas);
        sprites.extend(copies);
        sprites.extend(blurs);
        sprites.extend(lightning);
        (sprites, textures, images, gradients)
    }

    /// (behind the 3D, in front of the 3D)
    fn reading(&mut self, ram: &[u8]) -> (File2d, File2d) { ffx_rewritten::engine_hooks::with_calls(|calls| self.reading_calls(ram, calls)) }

    fn reading_calls(&mut self, ram: &[u8], calls: &[CallMenu]) -> (File2d, File2d) {
        let (mut before_value, mut file) = (File2d::default(), File2d::default());
        // Opaque frozen scene: it hides what the game drew before it.
        let freeze = calls.iter().rposition(|a| a.function == SCENE_FROZEN);
        if let Some(n) = freeze.filter(|&n| calls[n].a[0] >= 128) {
            self.menus.new_image();
            self.menus(ram, &calls[n + 1..], &mut file);
            return (before_value, file);
        }
        // The main menu fills the whole screen: nothing of the map is displayed.
        let menu = word_value(ram, MENU_OPEN) != 0;
        let layers = if menu { Vec::new() } else { backdrops::layers_from_ram(ram).0 };
        self.before_value.layers(ram, &layers, false, &mut before_value);
        self.after.layers(ram, &layers, true, &mut file);
        if layers.iter().any(|c| !c.veil()) { self.painted = map::file_from_ram(ram); }
        // Game order: menus, screen filters (fades), ripple, mini-map, generics, message windows.
        let (under_value, on) = calls.split_at(ffx_rewritten::engine_hooks::filters_image().0.unwrap_or(usize::MAX).min(calls.len()));
        self.menus.new_image();
        let (under, over) = under_value.split_at(ffx_rewritten::engine_hooks::plateau_image().unwrap_or(0).min(under_value.len()));
        self.menus(ram, under, &mut file);
        file.plateau = file.quads.len();
        self.menus(ram, over, &mut file);
        file.filters = file.quads.len();
        if !menu { minimap::mini_map_from_ram(ram, &mut file.quads); }
        if let Some(a) = interface::texture_shapes(ram) {
            // The game reloads other generics at the same address: the key also depends on the content.
            let start_data = a & 0x1ff_ffff;
            let key_value = fingerprint(start_data as u64, ram.get(start_data..start_data + 0x10000).unwrap_or(&[]));
            if self.shapes.map(|f| f.0) != Some(key_value) {
                if let Some((_, Some(n))) = self.shapes { self.after.free_value.push(n); }
                let n = interface::image_tim2(ram, a).map(|i| self.after.send_value(i, &mut file));
                self.shapes = Some((key_value, n));
            }
            if let Some((_, Some(n))) = self.shapes { interface::shapes_from_ram(ram, n, &mut file.quads); }
        }
        // Message windows stay where the game places them, whatever the format.
        let messages = ffx_rewritten::engine_hooks::messages_image();
        let [start_data, end_value] = [messages.start, messages.end].map(|n| n.saturating_sub(under_value.len()).min(on.len()));
        self.menus(ram, &on[..start_data], &mut file);
        let first_value = file.quads.len();
        self.menus(ram, &on[start_data..end_value.max(start_data)], &mut file);
        for q in &mut file.quads[first_value..] { q.fixed = true; }
        self.menus(ram, &on[end_value.max(start_data)..], &mut file);
        if freeze.is_some() { file.filters = file.quads.len(); }
        (before_value, file)
    }

    /// FPS in the chosen corner (1 to 4, see settings); their picture is only redone if the text changes.
    fn fps(&mut self, text_value: &str, corner: u8, file: &mut File2d) -> ElementInterface {
        let atlas = match self.speed.1 { Some(n) => n, None => self.after.reserve() };
        if self.speed.1.is_none() || self.speed.0 != text_value { file.images.push((atlas, settings::image_fps(text_value))); }
        self.speed = (text_value.into(), Some(atlas));
        let [l, h] = settings::FPS_SIZE;
        let g = if corner % 2 == 0 { 8.0 } else { 504.0 - l };
        let y = if corner <= 2 { 8.0 } else { 408.0 - h };
        ElementInterface { atlas, corners: [[g, y], [g + l, y], [g, y + h], [g + l, y + h]], uv: [0.0, 0.0, 1.0, 1.0], colors: [[128, 128, 128, 56]; 4],
            blend_value: interface::BlendInterface::Alpha, slice_value: interface::FULL_SCREEN, sharp_edges: false, depth_value: (0.0, false), fixed: false }
    }

    /// First logo and title screen: a newer version exists, or an update did not work. `logo`: strength of the first logo.
    /// `fps`: the text of a corner, if any.
    fn update(&mut self, logo: Option<f32>, fps: Option<&ElementInterface>, file: &mut File2d) -> Option<ElementInterface> {
        let text = crate::self_update::notice()?;
        let strength = if front_screen() == Some(Front::Title) { 1.0 } else { logo? };
        if self.update.as_ref().is_none_or(|u| u.0 != text) {
            let atlas = match &self.update { Some(u) => u.1, None => self.after.reserve() };
            let image = settings::image_notice(&text);
            let width = image.width_value as f32 * 0.302;
            file.images.push((atlas, image));
            self.update = Some((text, atlas, width));
        }
        let (atlas, width) = self.update.as_ref().map(|u| (u.1, u.2))?;
        // White logo: under the drawing, where the eye is. Title screen: at the top, away from its texts.
        let y = if logo.is_some() { 300.0 } else { 4.0 };
        // On the title screen, away from the text of a corner too: 4:3 has no room for both on the same side.
        let g = match fps.map(|f| f.corners[0][0] < 256.0) { Some(left) if logo.is_none() => if left { 506.0 - width } else { 6.0 }, _ => 256.0 - width / 2.0 };
        let (d, b) = (g + width, y + 19.6);
        Some(ElementInterface { atlas, corners: [[g, y], [d, y], [g, b], [d, b]], uv: [0.0, 0.0, 1.0, 1.0], colors: [[128, 128, 128, (strength * 64.0) as u8]; 4],
            blend_value: interface::BlendInterface::Alpha, slice_value: interface::FULL_SCREEN, sharp_edges: false, depth_value: (0.0, false), fixed: false })
    }

    /// Strength (0 to 1) of the first logo, which fades in and out; `None` away from it. `drawn`: the game draws something.
    fn first_logo(&mut self, ram: &[u8], drawn: bool) -> Option<f32> {
        /// The Square logo appears about a second after the first drawing of the logos, and stays about six seconds.
        const START: f32 = 55.0;
        const DURATION: f32 = 305.0;
        const FADE: f32 = 25.0;
        if word_value(ram, PLACE_WORD) & 0xffff != PLACE_LOGOS { self.hint.0 = None; return None; }
        let now = word_value(ram, 0x0078_b110);
        if self.hint.0.is_none() && drawn { self.hint.0 = Some(now); }
        let t = now.wrapping_sub(self.hint.0?) as f32 - START;
        let strength = (t / FADE).min((DURATION - t) / FADE).min(1.0);
        (strength > 0.0).then_some(strength)
    }

    /// During the first logo: how to open the menu, at the bottom of the screen.
    fn hint(&mut self, strength: f32, file: &mut File2d) -> Option<ElementInterface> {
        let keyboard = KEYBOARD_ONLY.load(Ordering::Relaxed);
        let atlas = match self.hint.1 { Some(n) => n, None => self.after.reserve() };
        self.hint.1 = Some(atlas);
        if self.hint.3 != Some(keyboard) {
            let image = settings::image_hint(keyboard);
            self.hint.2 = image.width_value as f32 * 0.302;
            self.hint.3 = Some(keyboard);
            file.images.push((atlas, image));
        }
        let (g, d, y, b) = (256.0 - self.hint.2 / 2.0, 256.0 + self.hint.2 / 2.0, 373.0, 392.6);
        Some(ElementInterface { atlas, corners: [[g, y], [d, y], [g, b], [d, b]], uv: [0.0, 0.0, 1.0, 1.0], colors: [[128, 128, 128, (strength * 48.0) as u8]; 4],
            blend_value: interface::BlendInterface::Alpha, slice_value: interface::FULL_SCREEN, sharp_edges: false, depth_value: (0.0, false), fixed: false })
    }

    /// Windows, menus, texts and the combat interface: drawings requested by the game.
    fn menus(&mut self, ram: &[u8], calls: &[CallMenu], file: &mut File2d) {
        let start_data = file.quads.len();
        menus::file_from_calls(calls, ram, &mut self.menus, &mut file.quads);
        let (after, File2d { quads, images, .. }) = (&mut self.after, file);
        self.menus.resolve(&mut quads[start_data..], |place, image| {
            let n = place.unwrap_or_else(|| after.reserve());
            images.push((n, image));
            n
        });
    }
}

/// Fast fingerprint of a memory area (re-read at each picture): eight bytes per multiplication.
fn fingerprint(depart: u64, zone: &[u8]) -> u64 {
    zone.chunks_exact(8).fold(depart, |h, m| (h.rotate_left(5) ^ u64::from_le_bytes(m.try_into().unwrap())).wrapping_mul(0x517c_c1b7_2722_0a95))
}

/// Sends the new pictures of a 2D layer, then its quads.
fn prepare_2d(m: &Engine, i: &mut Interface, planned_value: &mut usize, f: &File2d, framing: Framing, fixes: usize) {
    for (n, image) in &f.images {
        if *n > *planned_value { i.add_atlas(m, image); *planned_value = *n; } else { i.replace_atlas(m, *n, image); }
    }
    i.prepare_framed(m, &f.quads, framing, fixes);
}

/// Cutscene in progress: sector of the file on the disk and current picture.
#[derive(Clone, Copy)]
struct VideoState { sector_value: u32, image: u32, /** VBLs elapsed since the game showed this picture (0 or 1). */ half_value: u32 }

impl VideoState {
    /// Seconds elapsed since the start of the film: the game counts 25 pictures, the original film has 30.
    fn time_value(&self) -> f64 { (self.image * 2 + self.half_value) as f64 / (2.0 * PACE) }
}

/// `g_MovieMode` = 1: stream read from the disk. Record pointed to by `g_MovieWork`.
/// Record flags: 0x8000 = finished; 0x100 = ready but held back, the scene stays on screen until its start.
fn reading_video(ram: &[u8]) -> Option<VideoState> {
    let record = word_value(ram, 0x0058_fe54) & 0x1ff_ffff;
    if word_value(ram, 0x0030_d410) != 1 || record == 0 || record as usize + 0x50710 > ram.len() || word_value(ram, record + 0x505c0) & 0x8100 != 0 { return None; }
    let v = VideoState { sector_value: word_value(ram, record + 0x506e4), image: word_value(ram, record + 0x50528), half_value: 0 };
    (v.sector_value != 0 && v.image < 1 << 20).then_some(v)
}

/// Copies the picture state. Called by the game thread at the end of the picture: it is stopped here, its memory does not move.
/// `g_TOMenuOpenFlag`: the main menu fills the whole screen.
const MENU_OPEN: u32 = 0x0032_3950;
/// Combat engaged, combat requested.
const BATTLE_STATE: usize = 0x0031_7300;
const REQUEST_BATTLE: usize = 0x0031_7302;

fn reading(tracking: &mut Tracking2, characters_value: &mut TrackingCharacters, speed: &str, choice: &Choice) -> Option<ImageState> {
    // SAFETY: `pose_ram` receives the memory of the game context, which lives until the end of the process.
    let ram = RAM.get().map(|&(start_data, size_value)| unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) })?;
    let (backgrounds, mut texts) = tracking.reading(ram);
    // `g_SgDispMode` non-zero: the game does not display the scene (cutscene).
    let (filters, photo) = ffx_rewritten::engine_hooks::filters_image();
    let (sorts, textures_sorts, images_sorts, gradients) = tracking.sorts(ram);
    let (video, sphere_grid_value, scene_3d) = (reading_video(ram), tracking.sphere_grid_value(ram), ram[0x0058_0823] == 0 && word_value(ram, MENU_OPEN) == 0);
    let map_view = map::file_from_ram(ram);
    let framing = if word_value(ram, MENU_OPEN) != 0 && sphere_grid_value.is_none() { Framing::Menu } else if sphere_grid_value.is_some() { Framing::SphereGrid } else if scene_3d { Framing::Game } else { Framing::Center };
    // The game changes map behind a menu (end-of-fight rewards): for one picture it has none, the format stays.
    if framing == Framing::Menu || sphere_grid_value.is_some() { tracking.wide_value = true; } else if map_view.is_some() { tracking.wide_value = tracking.painted != map_view; }
    let wide_value = video.is_none() && tracking.wide_value;
    // An announcement (save made) takes the place of the FPS for a moment.
    let announce = crate::save_states::message();
    let corner = if announce.is_some() { choice.fps.max(1) } else { choice.fps };
    let fps = (corner != 0).then(|| tracking.fps(announce.as_deref().unwrap_or(speed), corner, &mut texts));
    let logo = tracking.first_logo(ram, !texts.quads.is_empty() || !backgrounds.quads.is_empty());
    let hint = logo.filter(|_| choice.menu_hint).and_then(|s| tracking.hint(s, &mut texts));
    let update = if choice.updates { tracking.update(logo, fps.as_ref(), &mut texts) } else { None };
    let fps = [fps, hint, update];
    Some(ImageState { battle: ram[BATTLE_STATE] != 0 || ram[REQUEST_BATTLE] != 0, wide_value, framing, fps, freeze: scene_frozen(), floors: ffx_rewritten::engine_hooks::floors_effects(), photo_effects: ffx_rewritten::engine_hooks::photo_effects_image(), photo, backgrounds, texts, video, scene_3d, characters_value: characters::reading(ram, characters_value), id_map: map::file_from_ram(ram).unwrap_or(0), view_value: ambience::from_ram(ram), background: ambience::background_from_ram(ram), scenery_value: ambience::state_from_ram(ram, &ChunksMap::default()), sprites: { let mut s = ffx_rewritten::engine_hooks::with_last(|d| effects::read_sprites_with(ram, d)); s.extend(ffx_rewritten::engine_hooks::weather_image()); s }, halos: ffx_rewritten::engine_hooks::halos_image(), sorts, textures_sorts, gradients, layers: ffx_rewritten::engine_hooks::with_spells(compose::layers), images_sorts, rolls: ffx_rewritten::engine_hooks::rolls_image(), sphere_grid_value, post: if filters.is_some() { ParametersPost::from_ram(ram) } else { ParametersPost::default() }, waves: ParamWaves::from_ram(ram), mists: { let mut b = ripples::read_mist(ram); b.extend(ffx_rewritten::engine_hooks::refractions_map()); b }, film: tracking.film.reading(ram) })
}

/// Why the engine thread stopped.
static FAILURE: Mutex<Option<String>> = Mutex::new(None);

/// Progress of the engine thread, read by the game thread.
struct Progress { /** Pictures sent and not yet finished. */ in_wait: AtomicU32, /** Last map loaded. */ map_value: AtomicU32, stop: AtomicBool, /** Pictures not drawn for lack of time. */ skipped: AtomicU32, /** Drawings done, intermediate ones included. */ shown_item: AtomicU64 }

/// Black picture shown while a cutscene is being skipped, in the language of the game.
fn skip_picture() -> map::Image {
    use ffx_assets::language_pack::Language::*;
    const SIZE: [usize; 2] = [960, 720];
    let text = match crate::live_language::current() {
        French => "Passage de la cinématique…", English => "Skipping cutscene…", German => "Zwischensequenz wird übersprungen…",
        Italian => "Filmato saltato, attendere…", Spanish => "Saltando la escena…" };
    let mut rgba = [0, 0, 0, 255].repeat(SIZE[0] * SIZE[1]);
    let x = (SIZE[0] as f32 - crate::launcher::font::text_width(text, 30.0, false)) / 2.0;
    crate::launcher::font::trace_text(&mut rgba, SIZE[0], SIZE[1], x, 370.0, text, [200, 208, 222, 255], 30.0, false);
    map::Image { width_value: SIZE[0] as u32, height_value: SIZE[1] as u32, rgba, key_value: Default::default(), name_value: None }
}

/// Between two looks at a new place while a cutscene is being skipped.
const PREVIEW: std::time::Duration = std::time::Duration::from_millis(500);

/// A request is finished, whatever the exit of the loop turn.
struct Finished<'a>(&'a Progress);
impl Drop for Finished<'_> { fn drop(&mut self) { self.0.in_wait.fetch_sub(1, Ordering::AcqRel); } }

pub struct Thread { progress: Arc<Progress>, /** Engine late: the game skips pictures instead of slowing down. */ jump_value: bool, /** Map of the last picture sent. */ map_value: std::cell::Cell<u32>, /** Last picture sent. */ preview: std::cell::Cell<Option<std::time::Instant>>, last_value: std::cell::Cell<Option<ImageKey>>, /** Film in progress, and VBL or its picture has changed. */ film: std::cell::Cell<Option<(VideoState, u64)>>, tracking: std::cell::RefCell<(Tracking2, TrackingCharacters)>, sending: Option<mpsc::SyncSender<Request>>, thread_value: Option<std::thread::JoinHandle<()>> }

impl Thread {
    /// `window`: None = off-screen rendering (tests).
    pub fn start_value(window: Option<Display>) -> Thread {
        let _ = ffx_rewritten::main_loop::SCENE_GOES_ON.set(|| scene_in_course() != settings::Scene::Player);
        // One picture ahead: beyond that, the game waits for the GPU instead of accumulating lag.
        let (sending, received) = mpsc::sync_channel(1);
        // Off-screen (trials, measurements) all the pictures are drawn.
        ffx_engine::characters::NORMALS_IN_RAM.store(std::env::var_os("FFX_ENGINE_NORMALS_RAM").is_some(), std::sync::atomic::Ordering::Relaxed);
        let jump_value = window.is_some() && std::env::var("FFX_ENGINE_SKIP").map_or(true, |v| v != "0");
        let progress = Arc::new(Progress { in_wait: AtomicU32::new(0), map_value: AtomicU32::new(u32::MAX), stop: AtomicBool::new(false), skipped: AtomicU32::new(0), shown_item: AtomicU64::new(0) });
        let share_value = progress.clone();
        let thread_value = std::thread::Builder::new().name("engine".into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop_value(received, window, &share_value)));
            let error_value = match result {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e,
                Err(p) => p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "unexpected stop".into()),
            };
            eprintln!("ENGINE FAILED: {error_value}");
            if let Ok(mut e) = FAILURE.lock() { *e = Some(error_value); }
            share_value.stop.store(true, Ordering::Release);
        }).unwrap();
        Thread { progress, jump_value, map_value: std::cell::Cell::new(u32::MAX), preview: Default::default(), last_value: Default::default(), film: Default::default(), tracking: Default::default(), sending: Some(sending), thread_value: Some(thread_value) }
    }

    /// Reason for the engine thread stopping.
    fn failure(&self) -> String {
        // The queue closes for a moment before the reason is recorded.
        for _ in 0..200 { if self.progress.stop.load(Ordering::Acquire) { break; } std::thread::sleep(std::time::Duration::from_millis(5)); }
        FAILURE.lock().ok().and_then(|e| e.clone()).unwrap_or_else(|| "the engine thread stopped".into())
    }

    /// Hands a request to the engine. While waiting, `pump` processes the window messages: under Windows, creating or
    /// resizing the surface from the engine thread may wait for an answer from the thread that owns the window.
    fn send_value(&self, mut request_value: Request, pump: &dyn Fn()) -> Result<(), String> {
        let Some(sending) = &self.sending else { return Ok(()) };
        self.progress.in_wait.fetch_add(1, Ordering::AcqRel);
        loop {
            match sending.try_send(request_value) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Disconnected(_)) => return Err(self.failure()),
                Err(mpsc::TrySendError::Full(d)) => request_value = d,
            }
            pump();
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
    }

    /// End of the game's picture: takes its state and hands it to the engine. Error: the engine stopped, nothing more will be displayed.
    pub fn image(&self, vbl: u64, ppm: Option<String>, window_size: [u32; 2], speed: &str, pump: &dyn Fn()) -> Result<(), String> {
        if self.progress.stop.load(Ordering::Acquire) { return Err(self.failure()); }
        // The game often keeps the same picture for two VBLs: it is only drawn once. During a load it finishes
        // none: the last one stays on screen, its memory then describes a half-built scene.
        // SAFETY: see `reading`.
        let video = RAM.get().and_then(|&(start_data, size_value)| reading_video(unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) }));
        self.film.set(video.map(|v| match self.film.get() {
            Some((f, depart)) if (f.sector_value, f.image) == (v.sector_value, v.image) => (VideoState { half_value: vbl.saturating_sub(depart).min(1) as u32, ..v }, depart),
            _ => (v, vbl),
        }));
        let video = self.film.get().map(|f| f.0);
        // The original film changes picture between two pictures of the disk: the half step counts too.
        let key_value = (ffx_rewritten::engine_hooks::images_count(), video.map(|v| (v.sector_value, v.image, v.half_value)), window_size, settings::choice());
        if self.last_value.get() == Some(key_value) {
            return ppm.map_or(Ok(()), |p| self.send_value(Request::Reading(p), pump));
        }
        // Scene being skipped: one black picture, then nothing for the graphics card but the places the game goes through, which
        // the engine must see being loaded.
        let skipping = ps2_rt::frame_pacing::PASS.load(Ordering::Relaxed);
        if skipping {
            // Black picture: the game never waits for the engine, it looks again at the next turn.
            if ppm.is_none() && self.progress.in_wait.load(Ordering::Acquire) > 0 { return Ok(()); }
            if let Some(shown) = self.preview.get().filter(|_| ppm.is_none()) {
                // SAFETY: see `reading`.
                let place = RAM.get().and_then(|&(start_data, size_value)| map::file_from_ram(unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) }));
                let new = place.is_some_and(|p| p != self.map_value.get()) || self.progress.map_value.load(Ordering::Acquire) != self.map_value.get();
                if !new || video.is_some() || shown.elapsed() < PREVIEW { return Ok(()); }
            }
            self.preview.set(Some(std::time::Instant::now()));
            self.last_value.set(Some(key_value));
            return self.redraw(vbl, ppm, window_size, speed, Some(skip_picture()), pump);
        }
        self.preview.set(None);
        self.last_value.set(Some(key_value));
        // Menu or pause being opened: the game has not drawn anything yet, the previous picture stays.
        // SAFETY: see `reading`.
        let menu = RAM.get().is_some_and(|&(start_data, size_value)| word_value(unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) }, MENU_OPEN) != 0);
        if menu && video.is_none() && ffx_rewritten::engine_hooks::with_calls(|a| a.is_empty()) {
            return ppm.map_or(Ok(()), |p| self.send_value(Request::Reading(p), pump));
        }
        // Engine late: the picture is skipped so that the game and the sound keep their speed. Never during the loading
        // of a map (its start would be lost), nor when the game freezes the picture for a cross-fade.
        let a = &self.progress;
        // Smooth pictures: one picture is kept ahead to compute the in-betweens, this is not lag.
        let allowed = if settings::choice().pace_smooth() > 0 { 3 } else { 2 };
        if self.jump_value && ppm.is_none() && a.in_wait.load(Ordering::Acquire) >= allowed && a.map_value.load(Ordering::Acquire) == self.map_value.get() && !ffx_rewritten::engine_hooks::filters_image().1 {
            a.skipped.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        if let (Some(p), Some(&(start_data, size_value))) = (ppm.as_ref().filter(|_| std::env::var_os("FFX_ENGINE_LOG").is_some()), RAM.get()) {
            // SAFETY: see `reading`. Trials: 2D drawings and game memory next to the picture.
            let ram = unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) };
            let lines_value: String = ffx_rewritten::engine_hooks::calls_image().iter().map(|a| {
                let d: String = a.data_value.iter().map(|o| format!("{o:02x}")).collect();
                format!("{:x} {} {:x} {}\n", a.function, a.a.map(|v| format!("{v:x}")).join(","), a.stack, if d.is_empty() { "-" } else { &d })
            }).collect();
            let _ = std::fs::write(p.replace(".ppm", ".calls"), lines_value);
            let _ = std::fs::write(p.replace(".ppm", ".ram"), ram);
            let sorts: String = ffx_rewritten::engine_hooks::sorts_image().iter().map(|a| {
                let d: String = a.data_value.iter().map(|o| format!("{o:02x}")).collect();
                format!("{:x} {:x} {d}\n", a.function, a.object)
            }).collect();
            let _ = std::fs::write(p.replace(".ppm", ".sorts"), sorts);
        }
        self.redraw(vbl, ppm, window_size, speed, None, pump)
    }

    /// Pictures sent to the screen since the start; smooth pictures, the in-betweens count.
    /// Drawings shown since the start.
    pub fn drawn(&self) -> u64 { self.progress.shown_item.load(Ordering::Relaxed) }

    pub fn images(&self) -> u64 {
        if settings::choice().pace_smooth() != 0 || trial_smooth().is_some() { return self.progress.shown_item.load(Ordering::Relaxed); }
        ffx_rewritten::engine_hooks::images_count().saturating_sub(self.progress.skipped.load(Ordering::Relaxed) as u64)
    }

    /// The game has just finished a picture, not yet drawn: its memory describes a complete scene.
    pub fn image_finished(&self) -> bool { self.last_value.get().is_none_or(|d| d.0 != ffx_rewritten::engine_hooks::images_count()) }

    /// Sends the current state of the game with the current settings. Menu open: the game is stopped on a finished picture.
    pub fn redraw(&self, vbl: u64, ppm: Option<String>, window_size: [u32; 2], speed: &str, menu: Option<map::Image>, pump: &dyn Fn()) -> Result<(), String> {
        let mut choice = settings::choice();
        // The skip picture is 4:3: black sides.
        if ps2_rt::frame_pacing::PASS.load(Ordering::Relaxed) && menu.is_some() { choice.wide_value = false; }
        let state_value = { let s = &mut *self.tracking.borrow_mut(); reading(&mut s.0, &mut s.1, speed, &choice) };
        let Some(mut state_value) = state_value else { return Ok(()) };
        if let (Some(v), Some((f, _))) = (&mut state_value.video, self.film.get()) { if (v.sector_value, v.image) == (f.sector_value, f.image) { *v = f; } }
        self.map_value.set(state_value.id_map);
        self.send_value(Request::Draw(Image { state_value, vbl, ppm, window_size, choice, menu, between: false }), pump)
    }
}

/// Layers removed during `Thread::measurement`: same letters as `FFX_ENGINE_WITHOUT`.
static REMOVED: AtomicU32 = AtomicU32::new(0);
fn bit(layer_value: char) -> u32 { 1 << (layer_value as u32 - 'a' as u32) }

impl Thread {
    /// Drawing time of the displayed scene, with different settings then without certain layers: written to the log.
    /// Off the window, so as not to wait for the screen. Gives the summary to show the player.
    pub fn measurement(&self, vbl: u64, pump: &dyn Fn()) -> Result<String, String> {
        const IMAGES: u32 = 12;
        let depart = settings::choice();
        let base = Choice { aniso: 1, hd: false, smooth: false, shadows_value: false, fsr: false, wide_value: false, smooth_value: 0, ..depart };
        let trials: [(&str, Choice, &str); 17] = [
            ("player settings", Choice { smooth_value: 0, ..depart }, ""),
            ("416, original", Choice { lines_value: 416, ..base }, ""), ("480, original", Choice { lines_value: 480, ..base }, ""), ("720, original", Choice { lines_value: 720, ..base }, ""),
            ("720, 16/9", Choice { lines_value: 720, wide_value: true, ..base }, ""), ("720, smaller textures only", Choice { lines_value: 720, aniso: 0, ..base }, ""), ("720, anisotropic x2", Choice { lines_value: 720, aniso: 2, ..base }, ""), ("720, anisotropic x8", Choice { lines_value: 720, aniso: 8, ..base }, ""),
            ("720, no characters", Choice { lines_value: 720, ..base }, "p"), ("720, no opaque scenery", Choice { lines_value: 720, ..base }, "d"), ("720, no transparent scenery", Choice { lines_value: 720, ..base }, "t"),
            ("720, no effects", Choice { lines_value: 720, ..base }, "es"), ("720, no interface", Choice { lines_value: 720, ..base }, "i"), ("720, empty scene", Choice { lines_value: 720, ..base }, "fdptesi"),
            ("720, FSR from 480", Choice { lines_value: 720, fsr: true, ..base }, ""), ("720, realistic shadows", Choice { lines_value: 720, shadows_value: true, ..base }, ""),
            ("720, original (again)", Choice { lines_value: 720, ..base }, ""),
        ];
        let wait = || -> Result<(std::time::Duration, u32), String> {
            let (e, r) = mpsc::channel();
            self.send_value(Request::WaitValue(e), pump)?;
            r.recv().map_err(|_| self.failure())
        };
        let mut resume = String::new();
        let result = (|| -> Result<(), String> {
            for (rank, (name_value, choice, without)) in trials.into_iter().enumerate() {
                settings::rule_time(choice);
                REMOVED.store(without.chars().map(bit).sum(), Ordering::Relaxed);
                // Setting change (targets, textures) outside the measurement.
                for _ in 0..3 { self.redraw(vbl, None, [0, 0], "", None, pump)?; }
                let (cpu, images) = wait()?;
                let start_data = std::time::Instant::now();
                for _ in 0..IMAGES { self.redraw(vbl, None, [0, 0], "", None, pump)?; }
                let (cpu2, images2) = wait()?;
                let done_value = (images2 - images).max(1) as f64;
                let ms = start_data.elapsed().as_secs_f64() * 1e3 / done_value;
                eprintln!("BENCH {name_value}: {ms:.2} ms per frame, including {:.2} ms CPU preparation ({done_value} frames)", (cpu2 - cpu).as_secs_f64() * 1e3 / done_value);
                if rank == 0 { resume = format!("{ms:.0} {}", crate::ui_text::pick(["ms per frame", "ms per frame", "ms pro Bild", "ms per immagine", "ms por imagen"])); }
            }
            Ok(())
        })();
        REMOVED.store(0, Ordering::Relaxed);
        settings::rule_time(depart);
        result.map(|_| resume)
    }
}

impl Drop for Thread {
    fn drop(&mut self) { self.sending = None; if let Some(f) = self.thread_value.take() { let _ = f.join(); } }
}

/// Map on the GPU: animated scenery and textures of its effects.
struct Scene { scenery_value: SceneryCharge, textures: Option<Textures> }

/// Map read and decoded: only the upload to the GPU remains.
struct ReadBack { id: u32, geometry: Vec<u8>, images: Vec<u8>, p: MapReady, textures: Option<Textures> }

/// Reduced versions are requested (anisotropic filter).
static REDUCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn read_map(iso: &mut ffx_assets::iso::Iso, common_value: &[u8], id: u32) -> Result<ReadBack, String> {
    if id as usize >= iso.inputs.len() || id == 0 { return Err(format!("map id {id} out of table")); }
    let mut read_data = |i| iso.read_data(i).map_err(|e| e.to_string());
    let (geometry, images) = (read_data(id)?, read_data(id - 1)?);
    let mut p: MapReady = map::prepare(&geometry, &images)?;
    if REDUCED.load(Ordering::Relaxed) { p.reduced = p.images.iter().map(ffx_engine::reductions).collect(); }
    let textures = Textures::read_data(common_value, &images).map(|mut t| {
        t.add_animations(&geometry);
        // Solid-colour faces of the map's effects.
        let (tex0, image) = ffx_engine::module_particles::image_point();
        t.add_image(tex0, image);
        t
    }).map_err(|e| eprintln!("ENGINE effect textures: {e}")).ok();
    Ok(ReadBack { id, geometry, images, p, textures })
}

/// Maps prepared on another thread as soon as the game reads their file.
struct Advance { ready_value: mpsc::Receiver<ReadBack>, in_course: std::sync::Arc<std::sync::atomic::AtomicU32>, kept: Option<ReadBack> }

impl Advance {
    fn launch(path_value: &str, inputs: &[ffx_assets::iso::Input], common_value: Vec<u8>) -> Option<Advance> {
        const LAST: u32 = map::BASE_MAPS + 760;
        if std::env::var("FFX_WITHOUT_ADVANCE").is_ok() { return None; }
        let received = ffx_assets::announcement::listen(inputs.iter().filter(|e| (map::BASE_MAPS_BATTLE..LAST).contains(&e.index)).map(|e| (e.sector_value, e.index)));
        let (sending, ready_value) = mpsc::channel();
        let in_course = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let (current_data, path_value) = (in_course.clone(), path_value.to_string());
        std::thread::Builder::new().name("maps".into()).spawn(move || {
            let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&path_value)) else { return };
            let mut last_value = 0;
            while let Ok(mut f) = received.recv() {
                while let Ok(g) = received.try_recv() { f = g; }
                // Two files per map: textures, then geometry.
                let base = if f >= map::BASE_MAPS { map::BASE_MAPS } else { map::BASE_MAPS_BATTLE };
                let id = base + ((f - base) | 1);
                if id == last_value { continue; }
                current_data.store(id, Ordering::Release);
                let t = std::time::Instant::now();
                let read_back = read_map(&mut iso, &common_value, id);
                if let Ok(l) = read_back { last_value = id; eprintln!("ENGINE map {id} prepared ahead in {} ms", t.elapsed().as_millis()); if sending.send(l).is_err() { return; } }
                current_data.store(0, Ordering::Release);
            }
        }).ok()?;
        Some(Advance { ready_value, in_course, kept: None })
    }

    /// Map already ready, or whose preparation is finishing.
    fn take_value(&mut self, id: u32) -> Option<ReadBack> {
        // No map at the start of the game: 0 also means "nothing in preparation".
        if id == 0 { return None; }
        loop {
            let finish_value = self.in_course.load(Ordering::Acquire) == id;
            while let Ok(l) = self.ready_value.try_recv() { self.kept = Some(l); }
            if self.kept.as_ref().is_some_and(|l| l.id == id) { return self.kept.take(); }
            if !finish_value { return None; }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn charge(iso: &mut ffx_assets::iso::Iso, advance_value: &mut Option<Advance>, engine_value: &Engine, anime: &SceneryAnime, common_value: &[u8], state_value: &ImageState) -> Result<Scene, String> {
    let ReadBack { geometry, images, mut p, textures, .. } = match advance_value.as_mut().and_then(|a| a.take_value(state_value.id_map)) { Some(l) => l, None => read_map(iso, common_value, state_value.id_map)? };
    let exchanges = ambience::analyse_chunks(&geometry);
    ambience::apply_exchanges(&mut p, &geometry, &images, &exchanges, &state_value.scenery_value.frames);
    let mut scenery_value = anime.charge(engine_value, &p, &state_value.scenery_value);
    // Animated textures: all their pictures are sent here, `draw_value` picks the one of the moment.
    let animated = anime.charge_exchanges(engine_value, &mut scenery_value, &p, &geometry, &images, &exchanges);
    if animated > 0 { eprintln!("ENGINE map {}: {animated} animated textures", state_value.id_map); }
    Ok(Scene { scenery_value, textures })
}

fn open_video(iso: &str, sector_value: u32, m: &Engine) -> Option<(Video, VideoLayer, i64)> {
    let path_value = std::path::Path::new(iso);
    let read_back = ffx_fmv::IsoFmv::open_data(path_value).map_err(|e| e.to_string())
        .and_then(|d| d.inputs.iter().position(|e| e.sector_value == sector_value).ok_or(format!("sector {sector_value} not in the table")))
        .and_then(|n| { eprintln!("ENGINE video {n}"); Video::open_data(path_value, n as u32) });
    match read_back {
        Ok(v) => { let c = VideoLayer::new_data(m, v.width_value, v.height_value); Some((v, c, -1)) }
        Err(e) => { eprintln!("ENGINE video: {e}"); None }
    }
}

/// Trial picture: the screen one, borders included when a 4:3 picture is stretched.
fn write_screen(m: &Engine, filters: &mut Post, image: &InternalTarget, widen: bool, file_value: String) {
    if !widen { return write_ppm(m, image, file_value); }
    let c = InternalTarget::aux_dimensions(m, image.height_value * 16 / 9, image.height_value);
    filters.widen = true;
    filters.apply(m, image, &ParametersPost { aspect: 4.0 / 3.0, ..Default::default() }, &c.view_value, [c.width_value, c.height_value]);
    filters.widen = false;
    write_ppm(m, &c, file_value);
}

/// Aspect to request so that `scene` covers the whole target: the original picture does not have square pixels, the others do.
fn fill_value(scene: &InternalTarget, target_value: &InternalTarget) -> f32 {
    if [scene.width_value, scene.height_value] == [target_value.width_value, target_value.height_value] { 0.0 } else { target_value.width_value as f32 / target_value.height_value as f32 }
}

/// Internal picture: game screen, stretched to 16:9, at the chosen resolution.
fn target_value(m: &Engine, wide_value: bool, lines_value: u16) -> InternalTarget {
    let [l, h] = settings::size_value(wide_value, lines_value);
    InternalTarget::aux_dimensions(m, l, h)
}

/// `TkMn2DrawScreenStrips(opacity, brightness)`: the picture of the scene kept by the game before the pause or the main menu.
const SCENE_FROZEN: u32 = 0x0024_4780;
fn scene_frozen() -> Option<[u32; 2]> { ffx_rewritten::engine_hooks::with_calls(|a| a.iter().rfind(|a| a.function == SCENE_FROZEN).map(|a| [a.a[0].min(128), a.a[1].min(128)])) }

/// Number of the current place (low half) and of the one before.
const PLACE_WORD: u32 = 0x0031_94d0;
const PLACE_LOGOS: u32 = 348;
/// Computer without a controller: the hint of the logos names the keyboard's key.
pub static KEYBOARD_ONLY: AtomicBool = AtomicBool::new(false);

/// Screens before a game starts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Front { /** Logos and opening credits. */ Logos, /** "New game", "Load game". */ Title }

/// The screen shown before a game starts, from the number of the current place.
pub fn front_screen() -> Option<Front> {
    if !active_value() { return None; }
    // SAFETY: see `reading`.
    let ram = RAM.get().map(|&(start_data, size_value)| unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) })?;
    // Low half: current place, high half: the one before. The opening credits are place 349, straight after the logos.
    match word_value(ram, PLACE_WORD) { v if v & 0xffff == PLACE_LOGOS || v == PLACE_LOGOS << 16 | 349 => Some(Front::Logos), v if v & 0xffff == 23 => Some(Front::Title), _ => None }
}

/// Does the player have control? (`Passage`: cutscenes to skip.)
pub fn scene_in_course() -> settings::Scene {
    // SAFETY: see `reading`.
    RAM.get().map_or(settings::Scene::Player, |&(start_data, size_value)| scene_de(unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) }))
}

fn scene_de(ram: &[u8]) -> settings::Scene {
    use settings::Scene;
    const CONTROL: u32 = 0x0058_d450; // g_AtelCtrlWorks[0]: flags, then the player's actor at +0xA
    const WINDOWS: u32 = 0x0066_8740; // g_TOMsgWindows: eight pointers
    const PLACE: usize = 0x0031_94d0;
    /// Blitzball match and menus: the game reads the pad itself there.
    const BLITZBALL: [u16; 2] = [62, 212];
    let short = |a: usize| ram.get(a..a + 2).map_or(0, |o| u16::from_le_bytes([o[0], o[1]]));
    // Same condition as the game for counting steps (`AtelExec`, atel_141FF0.c).
    // A film is never playable. A dream told without anyone on screen (place 385) has the same flags as a playable one:
    // only the character tells them apart.
    let main = short(CONTROL as usize + 10) != 0xffff && word_value(ram, CONTROL) & 0x8400_051a == 0xa && reading_video(ram).is_none();
    let doubt = main && !player_there(ram);
    let main = main && !doubt;
    if main || ram[BATTLE_STATE] != 0 || ram[REQUEST_BATTLE] != 0 || word_value(ram, MENU_OPEN) != 0 || BLITZBALL.contains(&short(PLACE)) || sphere_grid::open_value(ram) { return Scene::Player; }
    let mut page = false;
    for i in 0..8 {
        let f = word_value(ram, WINDOWS + 4 * i) as usize & 0x1ff_ffff;
        if f == 0 || short(f) == 0 { continue; }
        // A choice or a number to enter: it is up to the player to answer.
        if short(f + 0x1e) == 1 { return Scene::Player; }
        page |= short(f + 0x2c) == 2;
    }
    if page { Scene::Page } else if doubt { Scene::Doubt } else { Scene::Play }
}

/// The player's character has been set up for this place: the mode of its sixth tween is 3 in the 44 playable saved states
/// looked at, and 0 in the dream of place 385.
fn player_there(ram: &[u8]) -> bool {
    const POOL: u32 = 0x0030_0664; // g_ChrPool
    let a = (word_value(ram, POOL) & 0x1ff_ffff) as usize;
    a != 0 && a + 0x840 <= ram.len() && ram[a + 2] != 0 && word_value(ram, a as u32 + 0x36c) == 3
}

/// For the log: what hands control back to the player.
pub fn reason_stop() -> String {
    // SAFETY: see `reading`.
    let Some(ram) = RAM.get().map(|&(start_data, size_value)| unsafe { std::slice::from_raw_parts(start_data as *const u8, size_value) }) else { return "no memory".into() };
    format!("control {:08x} actor {:04x}, battle {} {}, menu {}, sphere grid {}, paused {}", word_value(ram, 0x0058_d450), word_value(ram, 0x0058_d458) >> 16, ram[BATTLE_STATE], ram[REQUEST_BATTLE],
        word_value(ram, MENU_OPEN), sphere_grid::open_value(ram), game_in_pause())
}

/// Game pause screen (`TkMenuPause`): the frozen scene is darkened there.
pub fn game_in_pause() -> bool { scene_frozen().is_some_and(|f| f[1] < 128) }

/// `--display-test`: draws a few plain pictures in the window, without a disc. Says which driver did it.
pub fn display_test(display: Option<Display>, size: [u32; 2]) -> Result<String, String> {
    let Some(Display::System(p)) = display else { return Err("no display handles".into()) };
    let (engine, screen) = open_data(false, Some((p.0, p.1)))?;
    let mut screen = screen.ok_or("no display surface")?;
    screen.resize(&engine.device, size);
    for n in 0..120 {
        let image = screen.image_next(&engine.device).map_err(|e| format!("picture {n}: {e}"))?;
        let view = Presentation::view_value(&image);
        let mut orders = engine.device.create_command_encoder(&Default::default());
        let color = wgpu::Color { r: 0.1, g: n as f64 / 120.0, b: 0.6, a: 1.0 };
        orders.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(color), store: wgpu::StoreOp::Store } })], ..Default::default() });
        engine.file.submit([orders.finish()]);
        image.present();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(format!("{}, {}x{}, {:?}", engine.name_value, size[0], size[1], screen.format()))
}

/// Engine and display surface in the system window (or off-screen without handles).
fn open_data(gl: bool, handles: Option<(RawDisplayHandle, RawWindowHandle)>) -> Result<(Engine, Option<Presentation<'static>>), String> {
    let (engine_value, surface) = Engine::with_window(gl, handles)?;
    // The pace comes from the game (50 pictures per second): presentation must not block it.
    let screen = surface.map(|s| Presentation::from_surface(&engine_value, s, [SCREEN[0] as u32, SCREEN[1] as u32], ModePresentation::Mailbox)).transpose()?;
    Ok((engine_value, screen))
}

fn loop_value(received: mpsc::Receiver<Request>, window: Option<Display>, progress: &Progress) -> Result<(), String> {
    let path_value = std::env::var("FFX_ISO").map_err(|_| "FFX_ISO absent")?;
    let mut iso = ffx_assets::iso::Iso::open_data(std::path::Path::new(&path_value)).map_err(|e| e.to_string())?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let (window, screen_sdl) = match window { Some(Display::Gl(e)) => (None, Some(e)), f => (f, None) };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let sdl = screen_sdl.as_ref().map(|e| e.engine_value()).transpose()?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let sdl = None;
    let with_sdl = sdl.is_some();
    let handles = match window { Some(Display::System(p)) => Some((p.0, p.1)), _ => None };
    let (engine_value, mut screen) = match sdl {
        Some(m) => (m, None),
        // `FFX_GLES`: OpenGL by default, also under Windows. Otherwise Vulkan, then OpenGL if the Vulkan driver is missing.
        None if std::env::var_os("FFX_GLES").is_some() => open_data(true, handles)?,
        None => open_data(false, handles).or_else(|vulkan| {
            eprintln!("ENGINE Vulkan unavailable ({vulkan}): trying OpenGL");
            open_data(true, handles).map_err(|gl| format!("neither Vulkan ({vulkan}) nor OpenGL ({gl}) works"))
        })?,
    };
    // An isolated driver error must not stop the game; a driver that refuses everything must say so instead of a black screen.
    let errors_value = AtomicU32::new(0);
    engine_value.device.on_uncaptured_error(Box::new(move |e: wgpu::Error| {
        let n = errors_value.fetch_add(1, Ordering::Relaxed);
        if n < 10 { eprintln!("ENGINE GPU ERROR: {e}"); }
        if n >= 300 || matches!(e, wgpu::Error::OutOfMemory { .. }) { panic!("graphics card: {e}"); }
    }));
    let mut choice = Choice { aniso: 1, hd: false, wide_value: false, ..settings::choice() };
    let mut scene = target_value(&engine_value, false, choice.lines_value);
    // Game filters: applied to the internal picture, before the generics and the messages.
    let (mut filters, mut filtered) = (Post::new_value(&engine_value, ffx_engine::FORMAT), target_value(&engine_value, false, choice.lines_value));
    // Settings menu: its layer and the composed picture, created at the first opening.
    let mut menu_layer: Option<(Interface, InternalTarget)> = None;
    // 16:9 screen made around a 4:3 picture.
    let mut whole: Option<InternalTarget> = None;
    let mut shadows_value: Option<ffx_engine::shadows::Shadows> = None;
    let mut waves = Waves::new_value(&engine_value);
    let mut film = ReaderFilm::default();
    let mut post = Post::new_value(&engine_value, screen.as_ref().map_or(ffx_engine::FORMAT, |e| e.format()));
    eprintln!("ENGINE native: {}; scene {}x{}; {}", engine_value.name_value, scene.width_value, scene.height_value, if screen.is_some() || with_sdl { "window" } else { "offscreen" });
    let anime = SceneryAnime::new_value(&engine_value)?;
    let mut effects_layer = Effects::new_value(&engine_value);
    // Guards even when the displayed picture is a frozen scene over the spherier: the game does not return them.
    let (mut plan_sphere_grid, mut memory_sphere_grid) = (None::<SphereGrid>, None::<Vec<u8>>);
    let (mut spells_layer, mut textures_sorts) = (Effects::new_value(&engine_value), None::<Textures>);
    // Everything is created in advance: a shader prepared in the middle of a fight makes pictures jump on small machines.
    let depart_shaders = std::time::Instant::now();
    let mut gradients = Some(color_ramps::Ramps::new_item(&engine_value));
    let mut compositions = Some(compose::Compositions::new_item(&engine_value));
    let mut rolls_layer = Some(Effects::new_value(&engine_value));
    let mut halos_layer = Some(weather::HalosLayer::new_data(&engine_value));
    post.prepare_sides(&engine_value);
    engine_value.image_with_depth(&scene.view_value, &scene.depth_value, |p| spells_layer.prime(&engine_value, p));
    if let Some(h) = &mut halos_layer { h.prime(&engine_value, &scene.view_value, &scene.depth_value); }
    eprintln!("ENGINE shaders ready in {} ms", depart_shaders.elapsed().as_millis());
    let mut mist_layer = Effects::new_value(&engine_value);
    let mut characters_value = CharacterGpu::new_value(&engine_value);
    let mut backgrounds = (Interface::with_depth(&engine_value), 0);
    let mut texts = (Interface::new_data(&engine_value), 0);
    let mut video: Option<(u32, Option<(Video, VideoLayer, i64)>)> = None;
    let common_value = iso.read_data(effects::COMMON_EFFECTS_FILE).map_err(|e| e.to_string())?;
    let mut current_value: Option<(u32, Option<Scene>)> = None;
    let mut advance_value = Advance::launch(&path_value, &iso.inputs, common_value.to_vec());
    let (mut images, mut cpu, start_data) = (0u32, std::time::Duration::ZERO, std::time::Instant::now());
    let mut last_filtered = false;
    let (mut floors, mut last_floor): (std::collections::HashMap<u32, InternalTarget>, u32) = Default::default();
    let mut displays_rates = 0u32;
    // Last complete scene: redrawn when the game freezes it. True: it is the previous picture.
    let (mut kept, mut scene_before) = (None::<ImageState>, false);
    // Tests: `FFX_ENGINE_WITHOUT` removes layers (f 2D backgrounds, d scenery, p characters, t translucent scenery, e effects, s spells, i interface).
    let without = std::env::var("FFX_ENGINE_WITHOUT").unwrap_or_default();
    let show_value = |layer_value: char| !without.contains(layer_value) && REMOVED.load(Ordering::Relaxed) & bit(layer_value) == 0;
    let mut next_here = NextValue::new_data(progress, if with_sdl { 60 } else { smooth_motion::UNLIMITED });
    let mut presentation = ModePresentation::Mailbox;
    while let Some(Work { request_value, finished_value }) = next_here.next_value(&received) {
        let _finished: Vec<Finished> = (0..finished_value).map(|_| Finished(progress)).collect();
        let mut d = match request_value {
            Request::Draw(d) => d,
            Request::WaitValue(r) => { engine_value.device.poll(wgpu::Maintain::Wait); let _ = r.send((cpu, images)); continue; }
            Request::Reading(f) => { write_screen(&engine_value, &mut filters, if let Some(screen) = &whole { screen } else if last_filtered { &filtered } else { &scene }, post.widen, f); continue; }
        };
        if let Some(m) = d.state_value.sphere_grid_value.as_mut().and_then(|s| s.1.take()) { memory_sphere_grid = Some(m); }
        // Scene frozen by the game. It kept a photo of it in GS memory; here it is taken on the GPU (fade to the menu) or
        // redrawn (pause), which also shows the effect of the settings.
        let freeze = d.state_value.freeze;
        if freeze.is_some() && scene_before { filters.capture(&engine_value, if last_filtered { &filtered } else { &scene }); }
        let sharp = freeze.is_none() && d.state_value.scene_3d;
        // The word PAUSE keeps its place in the middle, whatever it touches in the interface of the scene.
        let mut of_pause = 0;
        let (mut put_back, mut fps) = (None, std::mem::take(&mut d.state_value.fps));
        match (freeze, kept.take()) {
            (Some([opacity, light]), Some(g)) if opacity >= 128 => {
                let mut new_here = std::mem::replace(&mut d.state_value, g);
                send_again(&mut d.state_value.characters_value, &mut new_here.characters_value);
                put_back = Some((d.state_value.texts.quads.len(), d.state_value.texts.filters, d.state_value.post.clone()));
                d.state_value.texts.filters = d.state_value.texts.quads.len();
                of_pause = new_here.texts.quads.len();
                d.state_value.texts.quads.extend(new_here.texts.quads);
                d.state_value.texts.images = new_here.texts.images;
                if light < 128 { d.state_value.post.fades.push(ffx_engine::post::FadePost::from_black(light as f32)); }
            }
            (f, g) => {
                kept = g;
                if let Some([opacity, _]) = f { d.state_value.post.chain_on = Some(opacity as f32 / 128.0); }
            }
        }
        scene_before = sharp;
        let post_guard = sharp.then(|| d.state_value.post.clone());
        // Settings changed, or a screen that only exists in 4:3. During the fade to the menu, the scene's format stays.
        let wanted = Choice { wide_value: d.choice.wide_value && (d.state_value.wide_value || freeze.is_some() && choice.wide_value), ..d.choice };
        if [scene.width_value, scene.height_value] != settings::size_value(wanted.wide_value, wanted.lines_scene()) {
            scene = target_value(&engine_value, wanted.wide_value, wanted.lines_scene());
            eprintln!("ENGINE scene {}x{} (vbl {})", scene.width_value, scene.height_value, d.vbl);
        }
        // Sharp font: the text is placed on a picture of at least 720 lines.
        let fine = if wanted.font_value > 0 { wanted.lines_value.max(720) } else { wanted.lines_value };
        if [filtered.width_value, filtered.height_value] != settings::size_value(wanted.wide_value, fine) {
            filtered = target_value(&engine_value, wanted.wide_value, fine);
            last_filtered = false;
        }
        ffx_engine::rule_wide(wanted.wide_value);
        if wanted.aniso != choice.aniso {
            engine_value.rule_anisotropy(wanted.aniso);
            REDUCED.store(wanted.aniso != 1, Ordering::Relaxed);
            // Textures are to be sent back with (or without) their reduced levels.
            current_value = None;
        }
        if wanted.hd != choice.hd {
            let folder_value = settings::textures_folder();
            let n = ffx_engine::ffx_packs::rule((wanted.hd && engine_value.read_packs()).then_some(folder_value.as_path()));
            eprintln!("ENGINE texture pack: {n} images (supported: {})", engine_value.read_packs());
            current_value = None;
        }
        choice = wanted;
        // FPS: at the edge of the displayed picture, which overflows the interface in 16:9. Removed before keeping the scene: a pause
        // redraws others.
        if let (Some(q), true) = (&mut fps[0], d.choice.wide_value) {
            let edge = (ffx_engine::WIDTH_169 as f32 - 512.0) / 2.0 * if q.corners[0][0] < 256.0 { -1.0 } else { 1.0 };
            for c in &mut q.corners { c[0] += edge; }
        }
        // 4:3 picture on a 16:9 screen: these wait for the whole screen (`whole`), below.
        let widened = d.choice.wide_value && !choice.wide_value;
        let corners: Vec<ElementInterface> = fps.into_iter().flatten().collect();
        let on_top = if widened { 0 } else { corners.len() };
        if !widened { d.state_value.texts.quads.extend(&corners); }
        post.smooth = choice.smooth;
        (post.fsr, filters.fsr) = (choice.fsr, choice.fsr);
        // Painted scenery, film or title screen: 4:3 picture, whose sides are filled to keep a 16:9 screen.
        post.widen = widened;
        post.title = match front_screen() { Some(Front::Title) => 1, Some(Front::Logos) => 2, None => 0 };
        filters.title = post.title;
        let mut aspect = if choice.wide_value { 16.0 / 9.0 } else { 4.0 / 3.0 };
        if current_value.as_ref().map(|c| c.0) != Some(d.state_value.id_map) {
            let t = std::time::Instant::now();
            let c = match charge(&mut iso, &mut advance_value, &engine_value, &anime, &common_value, &d.state_value) { Ok(c) => Some(c), Err(e) => { eprintln!("ENGINE map {} vbl {}: {e}", d.state_value.id_map, d.vbl); None } };
            if c.is_some() { eprintln!("ENGINE map {} loaded in {} ms (vbl {})", d.state_value.id_map, t.elapsed().as_millis(), d.vbl); }
            effects_layer.forget_textures();
            if let Some(h) = &mut halos_layer { h.forget_textures(); }
            mist_layer.forget_textures();
            film.forget();
            current_value = Some((d.state_value.id_map, c));
            progress.map_value.store(d.state_value.id_map, Ordering::Release);
        }
        let t = std::time::Instant::now();
        if let Some(c) = current_value.as_ref().and_then(|c| c.1.as_ref()) {
            anime.refresh(&engine_value, &c.scenery_value, &d.state_value.scenery_value);
            for s in &d.state_value.floors {
                // The target is kept as long as its size does not change: no texture created per picture, and the bindings
                // set on it (`pose_image`) remain valid.
                let (target_value, new_now) = match floors.remove(&s.tbp) {
                    Some(c) if [c.width_value, c.height_value] == s.size_value => (c, false),
                    _ => (InternalTarget::aux_dimensions(&engine_value, s.size_value[0], s.size_value[1]), true),
                };
                engine_value.rule_view(&ffx_engine::Ambience { matrix: s.matrix, screen: s.size_value.map(|t| t as f32), mist_color: [0.0; 3], mist: [0.0, 1.0], tint: ffx_engine::WITHOUT_TINT, reflection: [[0.0; 4]; 2] });
                engine_value.rule_background([0; 3]);
                let mut n = 0;
                engine_value.image(&target_value.view_value, &target_value.depth_value, |p| n = anime.draw_value(&engine_value, p, &c.scenery_value, &d.state_value.scenery_value));
                if new_now { eprintln!("ENGINE effect ground vbl {} tbp={:x} {}x{} calls={n}", d.vbl, s.tbp, s.size_value[0], s.size_value[1]); }
                if std::env::var_os("FFX_MISSING_ENGINE").is_some() { write_ppm(&engine_value, &target_value, format!("{}/sol_{}_{:x}.ppm", std::env::var("FFX_PLAY_PPM_DIR").unwrap_or(".".into()), d.vbl, s.tbp)); }
                floors.insert(s.tbp, target_value);
                last_floor = s.tbp;
            }
        }
        engine_value.rule_view(&d.state_value.view_value);
        engine_value.rule_background(d.state_value.background);
        characters_value.prepare(&engine_value, &d.state_value.characters_value);
        prepare_2d(&engine_value, &mut backgrounds.0, &mut backgrounds.1, &d.state_value.backgrounds, Framing::Center, 0);
        prepare_2d(&engine_value, &mut texts.0, &mut texts.1, &d.state_value.texts, d.state_value.framing, on_top + of_pause);
        if video.as_ref().map(|v| v.0) != d.state_value.video.map(|v| v.sector_value) {
            video = d.state_value.video.map(|v| (v.sector_value, open_video(&path_value, v.sector_value, &engine_value)));
        }
        let mut with_video = false;
        if let (Some((_, Some((v, layer_value, shown_value)))), Some(e)) = (&mut video, d.state_value.video) {
            if let Some(i) = v.mounting_a(e.time_value()) {
                if i.key_value != *shown_value { *shown_value = i.key_value; layer_value.mount(&engine_value, &i); }
                with_video = true;
            }
        }
        let c = current_value.as_ref().and_then(|c| c.1.as_ref());
        if let (Some(screen), Some(f)) = (c.and_then(|c| c.scenery_value.film.as_ref()), &d.state_value.film) { film.show_value(&engine_value, screen, f); }
        let with_effects = c.and_then(|c| c.textures.as_ref()).map(|t| effects_layer.prepare(&engine_value, t, &d.state_value.sprites, SCREEN)).is_some();
        let with_halos = d.state_value.scene_3d && !d.state_value.halos.is_empty() && c.and_then(|c| c.textures.as_ref())
            .is_some_and(|t| halos_layer.get_or_insert_with(|| weather::HalosLayer::new_data(&engine_value)).prepare(&engine_value, t, &d.state_value.halos, SCREEN) > 0);
        let module = d.state_value.textures_sorts.is_some().then(std::time::Instant::now);
        if let Some(mut t) = d.state_value.textures_sorts.take() {
            if let Some((file_value, markers)) = t.a_restore.take() {
                let resumed = iso.read_data(file_value).is_ok_and(|m| t.restore(&m, &markers));
                if !t.same_module { eprintln!("ENGINE module {file_value} vbl {}: textures {}", d.vbl, if resumed { "reloaded from disc" } else { "taken from memory" }); }
            }
            spells_layer.forget_textures();
            if let Some(d) = &mut gradients { d.forget(); }
            if let Some(c) = &mut compositions { c.forget(); }
            // Emptied and not recreated: a new layer would recompile its shaders in the middle of a fight.
            if let Some(r) = &mut rolls_layer { r.forget_textures(); }
            let before_value = textures_sorts.take();
            textures_sorts = spells::textures_from(&common_value, &t).map_err(|e| eprintln!("ENGINE spell textures: {e}")).ok();
            if let (Some(t), Some(a)) = (&mut textures_sorts, before_value) { t.resume_images(a); }
            if let Some(t) = &mut textures_sorts { let (tex0, image) = ffx_engine::module_particles::image_point(); t.add_image(tex0, image); }
        }
        if let Some(t) = &mut textures_sorts {
            for (tex0, image) in d.state_value.images_sorts.drain(..) {
                t.add_image(tex0, image);
                spells_layer.forget_image(tex0);
                if let Some(r) = &mut rolls_layer { r.forget_image(tex0); }
            }
        }
        if let (Some(m), true) = (module, std::env::var_os("FFX_ENGINE_LOG").is_some()) { eprintln!("ENGINE effect module vbl {} ready in {:.1} ms", d.vbl, m.elapsed().as_secs_f64() * 1e3); }
        // Blur of the combat effects: they redraw the picture displayed on the previous turn.
        let blur_spells = d.state_value.sorts.iter().any(|s| s.tex0 == effects::TEX0_PREVIOUS);
        if let Some(shown_data) = d.state_value.photo_effects { eprintln!("ENGINE effect snapshot vbl {} shown={shown_data}", d.vbl); }
        if d.state_value.photo_effects == Some(true) { filters.photograph(&engine_value, if last_filtered { &filtered.texture } else { &scene.texture }); }
        if d.state_value.sorts.iter().any(|s| s.tex0 == effects::TEX0_PHOTO) { spells_layer.pose_photo(&engine_value, filters.photo_effects()); }
        if let (Some(t), Some(last_data)) = (&textures_sorts, floors.get(&last_floor)) {
            for s in d.state_value.sorts.iter().filter(|s| s.tex0 >> 20 & 0x3f == 0) {
                // Some effects store the texture in memory then send it back to another address, with the same dimensions.
                let same_size = [s.tex0 >> 26 & 15, s.tex0 >> 30 & 15].map(|p| 1u32 << p) == [last_data.width_value, last_data.height_value];
                if let Some(target_value) = floors.get(&(s.tex0 as u32 & 0x3fff)).or(same_size.then_some(last_data)) { spells_layer.pose_image(&engine_value, t, s.tex0, &target_value.view_value, [target_value.width_value as f32, target_value.height_value as f32]); }
            }
        }
        if let (Some(t), false) = (&textures_sorts, d.state_value.gradients.is_empty()) {
            gradients.get_or_insert_with(|| color_ramps::Ramps::new_item(&engine_value)).pose(&engine_value, t, &d.state_value.gradients, &mut spells_layer);
        }
        if let (Some(t), true) = (&textures_sorts, compositions.is_some() || !d.state_value.layers.is_empty()) {
            compositions.get_or_insert_with(|| compose::Compositions::new_item(&engine_value)).pose(&engine_value, t, &d.state_value.layers, &d.state_value.sorts, &mut spells_layer);
        }
        if blur_spells { spells_layer.pose_previous(&engine_value, filters.previous()); }
        let with_spells = !d.state_value.sorts.is_empty() && textures_sorts.as_ref().map(|t| spells_layer.prepare(&engine_value, t, &d.state_value.sorts, SCREEN)).is_some();
        let with_rolls = !d.state_value.rolls.is_empty() && textures_sorts.as_ref()
            .map(|t| rolls_layer.get_or_insert_with(|| Effects::new_value(&engine_value)).prepare(&engine_value, t, &d.state_value.rolls, SCREEN)).is_some();
        match &d.state_value.sphere_grid_value {
            None => {}
            Some((state_value, _)) => {
                if let Some(ram) = &memory_sphere_grid.take() {
                    plan_sphere_grid = iso.read_data(sphere_grid::IMAGES_FILE).map_err(|e| e.to_string()).and_then(|o| sphere_grid::Images::read_data(&o, ram))
                        .map(|i| SphereGrid::new_value(&engine_value, ram, &i, state_value)).map_err(|e| eprintln!("ENGINE sphere grid: {e}")).ok();
                    eprintln!("ENGINE sphere grid opened (vbl {})", d.vbl);
                }
                if let Some(s) = &mut plan_sphere_grid { s.rule(&engine_value, state_value); }
            }
        }
        let plan_sphere_grid = plan_sphere_grid.as_ref().filter(|_| d.state_value.sphere_grid_value.is_some());
        // Heat haze: refraction sprites, in their layer (the map's textures are not used).
        let with_mist = d.state_value.scene_3d && !d.state_value.mists.is_empty();
        let previous_mist = with_mist && d.state_value.mists.iter().any(|s| s.tex0 == effects::TEX0_PREVIOUS);
        let with_mist = with_mist && c.and_then(|c| c.textures.as_ref()).map(|t| {
            if previous_mist { mist_layer.pose_previous(&engine_value, filters.previous()); }
            mist_layer.prepare(&engine_value, t, &d.state_value.mists, SCREEN)
        }).is_some() && !mist_layer.empty_value();
        // The pass is only cut if the haze reads the current picture again; otherwise it is drawn in the common pass.
        let mist_cut = with_mist && mist_layer.refract();
        let under_filters = d.state_value.texts.filters as u32;
        let plateau = d.state_value.texts.plateau as u32;
        let filter_value = d.state_value.photo || d.state_value.post.chain_on.is_some() || !d.state_value.post.fades.is_empty() || d.state_value.post.blur.is_some() || (d.state_value.scene_3d && d.state_value.waves.is_some())
            // The focus acts on the scene: the filtered target is only used if something remains to be placed after it.
            || (d.state_value.post.setting_at_point != [0, 0] && (!texts.0.empty_between(under_filters..u32::MAX) || d.state_value.post.strips != [0.0; 2] || !d.state_value.post.distort.is_empty()));
        // Sharp text without the game's filter: the filter pass enlarges the scene, then carries the interface (after the board).
        let depart = if plan_sphere_grid.is_some() || (with_rolls && rolls_layer.is_some()) { plateau } else { 0 };
        let enlarge = !filter_value && filtered.width_value != scene.width_value && (choice.fsr || show_value('i') && !texts.0.empty_between(depart..u32::MAX));
        let (filter_value, under_filters) = if enlarge { (true, depart) } else { (filter_value, under_filters) };
        let plans = d.state_value.post.setting_at_point;
        let blur = d.state_value.post.blur.is_some();
        // Realistic shadows: map seen from the light, then full-screen pass after the opaques. A painted scenery has no floor
        // in 3D: it keeps the game's shadows.
        let with_shadows = choice.shadows_value && d.state_value.scene_3d && !d.state_value.scenery_value.scenery_off && backgrounds.0.empty_between(0..u32::MAX) && d.state_value.post.fixed_color().is_none() && {
            let o = shadows_value.get_or_insert_with(|| ffx_engine::shadows::Shadows::new_item(&engine_value, if gles() { 1024 } else { 4096 }));
            o.prepare(&engine_value, choice.shadow, &d.state_value.view_value, c.map(|c| (&anime, &c.scenery_value, &d.state_value.scenery_value)), &d.state_value.characters_value, &characters_value)
        };
        characters_value.without_game_shadows = with_shadows && choice.shadow.of_characters;
        // `opaque`: scenery and characters; `rest`: what is drawn over the shadows.
        let part_3d = |p: &mut wgpu::RenderPass, opaque: bool, rest: bool| {
            if d.state_value.scene_3d {
            let translucent = |p: &mut wgpu::RenderPass| if let Some(c) = c.filter(|_| show_value('t') && !d.state_value.scenery_value.scenery_off) { anime.draw_part(&engine_value, p, &c.scenery_value, &d.state_value.scenery_value, true); };
            if opaque {
            // Foliage, water, windows: after the characters, except in the places that finish the scenery first.
            if let Some(c) = c.filter(|_| show_value('d') && !d.state_value.scenery_value.scenery_off) { anime.draw_part(&engine_value, p, &c.scenery_value, &d.state_value.scenery_value, false); }
            if d.state_value.scenery_value.alpha_before { translucent(p); }
            if show_value('p') { characters_value.draw_value(&engine_value, p); }
            if !d.state_value.scenery_value.alpha_before { translucent(p); }
            }
            if !rest { return; }
            // Painted scenery: after the characters, like `Yn_DrawScene`. A halo is added on them without hiding them.
            if show_value('f') { backgrounds.0.draw_value(p); }
            if show_value('p') { characters_value.draw_after_scenery(&engine_value, p); }
            if with_effects && show_value('e') && !d.state_value.scenery_value.scenery_off { effects_layer.draw_value(&engine_value, p); }
            }
        };
        let background_3d = |p: &mut wgpu::RenderPass| part_3d(p, !with_shadows, true);
        // First pass of the picture; with the shadows, the opaques are already there.
        let mut commence = |guard_value: bool, drawings: &dyn Fn(&mut wgpu::RenderPass)| {
            if let (true, Some(o)) = (with_shadows, &mut shadows_value) {
                engine_value.image_with_depth(&scene.view_value, &scene.depth_value, |p| part_3d(p, true, false));
                o.apply(&engine_value, &scene, c.map(|c| (&anime, &c.scenery_value, &d.state_value.scenery_value)));
                engine_value.next_here(&scene.view_value, &scene.depth_value, guard_value, drawings);
            } else if guard_value { engine_value.image_with_depth(&scene.view_value, &scene.depth_value, drawings); } else { engine_value.image(&scene.view_value, &scene.depth_value, drawings); }
        };
        let spells_effects = |p: &mut wgpu::RenderPass, sorts: &Effects| {
            if d.state_value.scene_3d && with_spells && show_value('s') { sorts.draw_value(&engine_value, p); }
        };
        // Video, board and texts: after the halos.
        let over = |p: &mut wgpu::RenderPass| {
            if !show_value('i') { return; }
            if let (true, Some((_, Some((_, layer_value, _))))) = (with_video, &video) {
                layer_value.draw_value(&engine_value, p, [0.0, 0.0, scene.width_value as f32, scene.height_value as f32], [scene.width_value, scene.height_value]);
            }
            let mut start_data = 0;
            if let Some(s) = plan_sphere_grid {
                start_data = plateau;
                texts.0.draw_between(p, 0..plateau);
                s.draw_value(p);
            } else if let (true, Some(r)) = (with_rolls, &rolls_layer) {
                start_data = plateau;
                texts.0.draw_between(p, 0..plateau);
                r.draw_value(&engine_value, p);
            }
            texts.0.draw_between(p, start_data..if filter_value { under_filters } else { u32::MAX });
        };
        let mist_in_pass = |p: &mut wgpu::RenderPass, mist: &Effects| {
            if with_mist && !mist_cut { mist.draw_value(&engine_value, p); }
        };
        // `over` with nothing to draw: no pass for it.
        let nothing_over = !with_video && plan_sphere_grid.is_none() && !(with_rolls && rolls_layer.is_some())
            && texts.0.empty_between(0..if filter_value { under_filters } else { u32::MAX });
        // A single pass if possible: each cut costs on console GPUs. It is cut to copy the picture
        // (haze, crystals) and to read the depth (halos). The depth is only kept if the rest uses it.
        // Black or white held by a fade: the scene is invisible, it is not drawn. Unless a photo needs it, or
        // the ripple (drawn after the filters, with trail) has to continue.
        let plain = if d.state_value.photo || d.state_value.photo_effects == Some(false) || (d.state_value.scene_3d && d.state_value.waves.is_some()) { None } else { d.state_value.post.fixed_color() };
        let crystals = d.state_value.scene_3d && with_spells && spells_layer.refract();
        let halos = halos_layer.as_ref().filter(|_| with_halos);
        let guard_value = plans != [0, 0];
        if plain.is_some() {
        } else if !mist_cut && !crystals && halos.is_none() {
            let all_value = |p: &mut wgpu::RenderPass| { background_3d(p); mist_in_pass(p, &mist_layer); spells_effects(p, &spells_layer); over(p); };
            commence(guard_value, &all_value);
        } else {
            commence(true, &|p| { background_3d(p); mist_in_pass(p, &mist_layer); if !mist_cut && !crystals { spells_effects(p, &spells_layer); } });
            if mist_cut {
                // The haze shows the scenery and the field effects already drawn.
                mist_layer.copy_screen(&engine_value, &scene.texture);
                let last_value = !crystals && halos.is_none();
                engine_value.next_here(&scene.view_value, &scene.depth_value, guard_value || !last_value, |p| {
                    mist_layer.draw_value(&engine_value, p);
                    if !crystals { spells_effects(p, &spells_layer); }
                    if last_value { over(p); }
                });
            }
            if crystals {
                // The crystals show the picture already drawn, distorted.
                // The haze of a module also shows the effects that precede it: one copy per piece.
                let pieces = spells_layer.pieces();
                for n in 0..pieces {
                    let last_data = n + 1 == pieces;
                    if spells_layer.piece_refract(n) { spells_layer.copy_screen(&engine_value, &scene.texture); }
                    engine_value.next_here(&scene.view_value, &scene.depth_value, guard_value || halos.is_some() || !last_data, |p| {
                        if show_value('s') { spells_layer.draw_piece(&engine_value, p, n); }
                        if last_data && halos.is_none() { over(p); }
                    });
                }
            }
            if let Some(h) = halos {
                h.draw_value(&engine_value, &scene.view_value, &scene.depth_value);
                // Only the rollers test the depth: without them (nor focus afterwards), no need to read it again.
                if nothing_over {} else if !guard_value && !with_rolls { engine_value.per_over(&scene.view_value, &scene.depth_value, over); }
                else { engine_value.next_here(&scene.view_value, &scene.depth_value, guard_value, over); }
            }
        }
        if guard_value && plain.is_none() { filters.setting_at_point(&engine_value, &scene, plans); }
        last_filtered = filter_value;
        if d.state_value.photo_effects == Some(false) { filters.photograph(&engine_value, &scene.texture); }
        let final_value = if filter_value { &filtered } else { &scene };
        if filter_value {
            let parameters = ParametersPost { aspect: fill_value(&scene, &filtered), chain_on: if d.state_value.photo { None } else { d.state_value.post.chain_on }, ..std::mem::take(&mut d.state_value.post) };
            let texts_over = |p: &mut wgpu::RenderPass| { texts.0.draw_between(p, under_filters..u32::MAX); };
            // Game order: screen filters, (photo), ripple, then message windows.
            let ripple = d.state_value.waves.as_ref().filter(|_| d.state_value.scene_3d);
            if let Some(color_value) = plain {
                engine_value.rule_background(color_value);
                engine_value.image(&filtered.view_value, &filtered.depth_value, texts_over);
            } else if d.state_value.photo || ripple.is_some() {
                // The photo is taken and the ripple is drawn between the filters and the texts: separate passes.
                filters.apply(&engine_value, &scene, &parameters, &filtered.view_value, [filtered.width_value, filtered.height_value]);
                if d.state_value.photo { filters.capture(&engine_value, &filtered); }
                if let Some(p) = ripple { waves.apply(&engine_value, &filtered, p); }
                if !texts.0.empty_between(under_filters..u32::MAX) { engine_value.per_over(&filtered.view_value, &filtered.depth_value, texts_over); }
            } else {
                filters.apply_then(&engine_value, &scene, &parameters, &filtered, texts_over);
            }
        }
        if !d.state_value.scene_3d || d.state_value.waves.is_none() { waves.forget(); }
        if !d.between && (blur_spells || previous_mist) && filters.previous().is_none() { eprintln!("ENGINE effect using the previous picture (vbl {})", d.vbl); }
        // The blurs mix the previous picture: only kept while one of them is active.
        // Only the game's own pictures are kept: an in-between one mixes with the game picture before it.
        if d.between {} else if blur || blur_spells || previous_mist { filters.remember(&engine_value, final_value); } else { filters.previous_forget(); }
        // 4:3 picture on a 16:9 screen, with something over it: the whole screen is made first, then the settings menu and
        // the texts of the corners take their places on it like anywhere else in the game.
        let final_value = if post.widen && (d.menu.is_some() || !corners.is_empty()) {
            let k = choice.lines_value.max(720);
            if whole.as_ref().is_none_or(|c| [c.width_value, c.height_value] != settings::size_value(true, k)) { whole = Some(target_value(&engine_value, true, k)); }
            let screen = whole.as_ref().unwrap();
            (filters.widen, filters.smooth) = (true, choice.smooth);
            filters.apply(&engine_value, final_value, &ParametersPost { aspect: 4.0 / 3.0, ..Default::default() }, &screen.view_value, [screen.width_value, screen.height_value]);
            (filters.widen, filters.smooth, post.widen, post.smooth) = (false, false, false, false);
            aspect = 16.0 / 9.0;
            ffx_engine::rule_wide(true);
            if !corners.is_empty() {
                texts.0.prepare(&engine_value, &corners);
                engine_value.per_over(&screen.view_value, &screen.depth_value, |p| { texts.0.draw_value(p); });
            }
            screen
        } else { whole = None; final_value };
        let wide_screen = choice.wide_value || whole.is_some();
        let final_value = if let Some(image) = &d.menu {
            let k = choice.lines_value.max(720);
            if menu_layer.as_ref().is_some_and(|c| [c.1.width_value, c.1.height_value] != settings::size_value(wide_screen, k)) { menu_layer = None; }
            let (layer_value, composed) = menu_layer.get_or_insert_with(|| {
                let mut i = Interface::new_data(&engine_value);
                i.add_atlas(&engine_value, image);
                (i, target_value(&engine_value, wide_screen, k))
            });
            layer_value.replace_atlas(&engine_value, 1, image);
            layer_value.prepare(&engine_value, &[ElementInterface { atlas: 1, corners: [[0.0, 0.0], [512.0, 0.0], [0.0, 416.0], [512.0, 416.0]], uv: [0.0, 0.0, 1.0, 1.0], colors: [[128, 128, 128, if image.rgba[3] == 255 { 128 } else { 64 }]; 4],
                blend_value: interface::BlendInterface::Alpha, slice_value: interface::FULL_SCREEN, sharp_edges: false, depth_value: (0.0, false), fixed: false }]);
            // Outlines smoothed here, and not at presentation: the menu text stays sharp.
            (filters.smooth, post.smooth) = (choice.smooth && whole.is_none(), false);
            filters.apply(&engine_value, final_value, &ParametersPost { aspect: fill_value(final_value, composed), ..Default::default() }, &composed.view_value, [composed.width_value, composed.height_value]);
            filters.smooth = false;
            engine_value.per_over(&composed.view_value, &composed.depth_value, |p| { layer_value.draw_value(p); });
            &*composed
        } else { menu_layer = None; final_value };
        if let Some(e) = &mut screen {
            // 60 pictures per second: locked to the screen, otherwise a doubled or lost picture now and then would be visible.
            // Beyond that the screen may be overrun: do not wait for it.
            let mode = match trial_smooth().unwrap_or(d.choice.pace_smooth()) { 0 => ModePresentation::Mailbox, 1..=60 => ModePresentation::Fifo, _ => ModePresentation::WithoutWait };
            if mode != presentation {
                e.change_mode(&engine_value.device, &engine_value.adapter, mode);
                presentation = mode;
            }
            if e.resize(&engine_value.device, d.window_size) {
                match e.image_next(&engine_value.device) {
                    Ok(image) => {
                        let parameters = ParametersPost { aspect, ..Default::default() };
                        post.apply(&engine_value, final_value, &parameters, &Presentation::view_value(&image), e.size_value());
                        image.present();
                    }
                    Err(error_value) => { displays_rates += 1; if displays_rates <= 10 { eprintln!("ENGINE present vbl {}: {error_value}", d.vbl); } }
                }
            }
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let (Some(e), true) = (&screen_sdl, d.window_size.iter().all(|&t| t > 0)) {
            if BACK_ON_SCREEN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                // SAFETY : functions, window and context of SDL2, used by this thread only. SDL skips a context it believes current.
                let r = unsafe { (e.bind)(e.window, std::ptr::null_mut()); (e.bind)(e.window, e.context.get()) };
                eprintln!("ENGINE back on screen: context attached {}", r == 0);
            }
            let parameters = ParametersPost { aspect, return_it: true, ..Default::default() };
            post.apply(&engine_value, final_value, &parameters, &engine_value.screen_gl(d.window_size), d.window_size);
            // Trials (log): real content of the window, beside the internal picture.
            if let Some(f) = d.ppm.as_ref().filter(|_| std::env::var_os("FFX_ENGINE_LOG").is_some()) { e.reading(d.window_size, &f.replace(".ppm", ".window")); }
            // SAFETY: current context on this thread, window valid.
            unsafe { (e.exchange)(e.window) };
        }
        progress.shown_item.fetch_add(1, Ordering::Relaxed);
        engine_value.device.poll(wgpu::Maintain::Poll);
        next_here.drawn();
        cpu += t.elapsed();
        images += 1;
        // About every 20 s: enough to judge the speed of the engine in the user's log.
        if images % 500 == 0 && std::env::var_os("FFX_ENGINE_LOG").is_some() {
            eprintln!("ENGINE memory vbl={} {} {} sent={}", d.vbl, characters_value.memory(), textures_sorts.as_ref().map_or(String::new(), |t| t.memory()), spells_layer.sent());
        }
        if images % 500 == 0 { eprintln!("ENGINE frames={images} skipped={} cpu_per_frame={:.2}ms", progress.skipped.load(Ordering::Relaxed), cpu.as_secs_f64() * 1e3 / images as f64); }
        if let Some(f) = d.ppm {
            write_screen(&engine_value, &mut filters, final_value, post.widen, f);
        }
        // Whole frozen scene: photo of the fade that may follow.
        if put_back.is_some() && freeze.is_some_and(|f| f[1] >= 128) { filters.capture(&engine_value, final_value); }
        let post = match put_back {
            Some((quads, rank, post)) => { d.state_value.texts.quads.truncate(quads); d.state_value.texts.filters = rank; Some(post) }
            None => { let n = d.state_value.texts.quads.len() - on_top; d.state_value.texts.quads.truncate(n); post_guard }
        };
        if let Some(post) = post {
            // What is only done once is not redone: textures sent, floors drawn, photos taken.
            kept = Some(ImageState { post, photo: false, photo_effects: None, floors: Vec::new(), texts: File2d { images: Vec::new(), ..d.state_value.texts }, backgrounds: File2d { images: Vec::new(), ..d.state_value.backgrounds }, ..d.state_value });
        }
    }
    engine_value.device.poll(wgpu::Maintain::Wait);
    eprintln!("ENGINE END frames={images} cpu_per_frame={:.3}ms duration={:.1}s", cpu.as_secs_f64() * 1e3 / images.max(1) as f64, start_data.elapsed().as_secs_f64());
    Ok(())
}

// ------------------------------------------------------------------ in-between pictures (see `ffx_engine::smooth_value`)

/// A request ready to be processed, and the number of the game's requests it completes.
struct Work { request_value: Request, finished_value: u32 }

/// A game picture kept for as long as it is shown.
struct Step {
    image: Image,
    /// Already composed as the starting picture: its sends to the graphics card are all done.
    shown_value: bool,
    /// Counted as finished for the game thread.
    finished: bool,
    /// It does not blend with any other (menu, video, effect with picture memory...).
    isolated: bool,
    /// Possible blend with the previous picture: jumping actors.
    join_value: Option<std::collections::HashSet<u32>>,
}

/// Trials: `FFX_SMOOTH_TEST=<rate>`, all the in-between pictures without a real clock.
fn trial_smooth() -> Option<u32> {
    static TRIAL: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *TRIAL.get_or_init(|| std::env::var("FFX_SMOOTH_TEST").ok().and_then(|v| v.parse().ok()).filter(|&c| c > 0))
}

/// Orders what the engine thread draws. Smooth pictures off: each request passes through as it is.
struct NextValue<'a> {
    progress: &'a Progress,
    trial: Option<u32>,
    pace: u32,
    ready: std::collections::VecDeque<Work>,
    /// The first is on screen, the following ones to come.
    steps_value: std::collections::VecDeque<Step>,
    clock: smooth_motion::Clock,
    depart: std::time::Instant,
    /// Display delay, in VBL.
    lag: f64,
    /// Time of the next display (seconds since `depart`).
    next_data: f64,
    movement: smooth_motion::Movement,
    /// (start VBL, time) of the last composed picture.
    composed: (u64, f32),
    level_step: smooth_motion::LevelStep,
    map_value: u32,
    close_value: bool,
    /// Why in-between pictures are impossible: (reason written to the log, reason of the latest picture, pictures in a row).
    alone: (&'static str, &'static str, u32),
}

impl<'a> NextValue<'a> {
    /// `ceiling`: pictures per second the screen can show.
    fn new_data(progress: &'a Progress, ceiling: u32) -> NextValue<'a> {
        NextValue { progress, trial: trial_smooth(), pace: 0, ready: Default::default(), steps_value: Default::default(), clock: smooth_motion::Clock::new_data(ps2_rt::vbl_hz() as f64),
            depart: std::time::Instant::now(), lag: 2.25, next_data: 0.0, movement: Default::default(), composed: (0, 0.0), level_step: smooth_motion::LevelStep::new_value(ceiling), map_value: u32::MAX, close_value: false, alone: ("", "", 0) }
    }

    fn now_value(&self) -> f64 { self.depart.elapsed().as_secs_f64() }

    /// Next thing to do; `None`: the game has left and everything has been shown.
    fn next_value(&mut self, received: &mpsc::Receiver<Request>) -> Option<Work> {
        use mpsc::{RecvTimeoutError, TryRecvError};
        loop {
            if let Some(t) = self.ready.pop_front() { return Some(t); }
            // Nothing to animate or show: wait for the game.
            if self.steps_value.len() < 2 && self.steps_value.front().is_none_or(|e| e.shown_value) {
                if self.close_value { return None; }
                match received.recv() { Ok(d) => self.receive(d), Err(_) => self.close_value = true }
                continue;
            }
            // The game's pictures go before the in-betweens.
            if !self.close_value {
                match received.try_recv() {
                    Ok(d) => { self.receive(d); continue; }
                    Err(TryRecvError::Disconnected) => self.close_value = true,
                    Err(TryRecvError::Empty) => {}
                }
            }
            if self.close_value { self.empty_value(); self.steps_value.clear(); continue; }
            if self.steps_value.len() == 1 { return Some(self.compose(0.0)); }
            let now_value = self.now_value();
            if now_value < self.next_data {
                match received.recv_timeout(std::time::Duration::from_secs_f64(self.next_data - now_value)) {
                    Ok(d) => self.receive(d),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => self.close_value = true,
                }
                continue;
            }
            // Regular pace; the missed times are skipped, never caught up.
            // Game pictures alone: 60 times per second are enough to show them on time.
            let wanted_value = self.level_step.pace();
            let step = 1.0 / if wanted_value == 0 { 60 } else { wanted_value } as f64;
            self.next_data = if self.next_data + step < now_value { now_value + step } else { self.next_data + step };
            let time_value = self.clock.show_value(now_value, self.lag);
            while self.steps_value.len() >= 2 && (time_value >= self.steps_value[1].image.vbl as f64 || self.steps_value.len() > 3) { self.advance_value(); }
            if !self.ready.is_empty() || self.steps_value.len() < 2 { continue; }
            let (va, vb) = (self.steps_value[0].image.vbl, self.steps_value[1].image.vbl);
            let t = ((time_value - va as f64) / (vb - va) as f64).clamp(0.0, 1.0) as f32;
            let shown_value = self.steps_value[0].shown_value;
            // Blurs and photos: each of the game's pictures must be drawn, in order.
            if !shown_value && feeds_next(&self.steps_value[0].image.state_value) { return Some(self.compose(0.0)); }
            if self.steps_value[1].join_value.is_none() || wanted_value == 0 {
                if !shown_value { return Some(self.compose(0.0)); }
                continue;
            }
            if shown_value && self.composed == (va, t) { continue; }
            return Some(self.compose(t));
        }
    }

    fn receive(&mut self, request_value: Request) {
        let image = match request_value {
            other_value @ (Request::Reading(_) | Request::WaitValue(_)) => {
                self.empty_value();
                self.ready.push_back(Work { request_value: other_value, finished_value: 1 });
                return;
            }
            Request::Draw(image) => image,
        };
        let pace = self.trial.unwrap_or(image.choice.pace_smooth());
        // 0 while the game is sped up: pictures lost then say nothing about normal speed, and the level reached is kept.
        self.pace = pace;
        if pace == 0 {
            self.level_step.interrupt();
            self.empty_value();
            self.steps_value.clear();
            self.ready.push_back(Work { request_value: Request::Draw(image), finished_value: 1 });
            return;
        }
        self.level_step.request_value(pace, std::mem::replace(&mut self.map_value, image.state_value.id_map) != image.state_value.id_map);
        let suit = self.steps_value.back().is_some_and(|p| image.menu.is_none() && image.vbl > p.image.vbl && image.vbl - p.image.vbl <= 8
            && image.choice == p.image.choice && image.window_size == p.image.window_size);
        if !suit {
            self.empty_value();
            self.steps_value.clear();
            self.movement = Default::default();
        }
        let why = alone(&image);
        let isolated = why.is_some();
        let mut join_value = None;
        if let Some(p) = self.steps_value.back() {
            let analyse = smooth_motion::analyse(&p.image.state_value.characters_value, &image.state_value.characters_value, &self.movement);
            self.movement = analyse.movement;
            join_value = (!p.isolated && !isolated && joinable(&p.image.state_value, &image.state_value) && !analyse.cutoff).then_some(analyse.skipped_value);
            let target_value = (image.vbl - p.image.vbl).min(3) as f64 + 0.25;
            self.lag += 0.25 * (target_value - self.lag);
        }
        if join_value.is_none() && std::env::var_os("FFX_ENGINE_LOG").is_some() {
            if let Some(p) = self.steps_value.back() {
                eprintln!("ENGINE smoothness: nothing between {} and {}: {} joinable={}", p.image.vbl, image.vbl, why.unwrap_or("cut"), joinable(&p.image.state_value, &image.state_value));
            }
        }
        self.note_alone(why.unwrap_or(if join_value.is_none() { "cut" } else { "" }));
        let now_value = self.now_value();
        self.clock.arrival(now_value, image.vbl);
        self.steps_value.push_back(Step { image, shown_value: false, finished: false, isolated, join_value });
        if self.trial.is_some() { self.unroll(); }
    }

    /// Log line when in-between pictures stay impossible, or are possible again.
    fn note_alone(&mut self, why: &'static str) {
        let (written, latest, count) = &mut self.alone;
        if *latest == why { *count += 1; } else { (*latest, *count) = (why, 1); }
        if *count == 25 && *written != why {
            *written = why;
            eprintln!("ENGINE smoothness: {}", if why.is_empty() { "in-between pictures possible".to_string() } else { format!("no in-between pictures ({why})") });
        }
    }

    /// Trials: all the in-between pictures up to the one that has just arrived, then it.
    fn unroll(&mut self) {
        if self.steps_value.len() == 2 {
            if self.steps_value[1].join_value.is_some() {
                let (va, vb) = (self.steps_value[0].image.vbl, self.steps_value[1].image.vbl);
                for (n, t) in smooth_motion::instants(va, vb, self.pace, ps2_rt::vbl_hz().round() as u32).into_iter().enumerate() {
                    let ppm = self.steps_value[1].image.ppm.as_ref().map(|p| p.replace(".ppm", &format!("_i{n}.ppm")));
                    let mut work_value = self.compose(t);
                    if let Request::Draw(i) = &mut work_value.request_value { i.ppm = ppm; }
                    self.ready.push_back(work_value);
                }
            }
            self.advance_value();
        }
        let work_value = self.compose(0.0);
        self.ready.push_back(work_value);
    }

    /// The first step goes away: drawn first if it has never been (its sends are needed for what follows).
    fn advance_value(&mut self) {
        if self.steps_value.front().is_some_and(|e| !e.shown_value) {
            let work_value = self.compose(0.0);
            self.ready.push_back(work_value);
        }
        let Some(mut part) = self.steps_value.pop_front() else { return };
        if let Some(e) = self.steps_value.front_mut() {
            let (de, to_value) = (&mut part.image.state_value.characters_value, &mut e.image.state_value.characters_value);
            to_value.models_freed.append(&mut de.models_freed);
            to_value.textures_freed.append(&mut de.textures_freed);
        }
    }

    /// Shows everything that has not been shown and only keeps the last picture.
    fn empty_value(&mut self) {
        while self.steps_value.len() > 1 { self.advance_value(); }
        if self.steps_value.front().is_some_and(|e| !e.shown_value) {
            let work_value = self.compose(0.0);
            self.ready.push_back(work_value);
        }
    }

    /// Picture to draw at time `t` between the first two steps (0: the first one only). What is only done once
    /// goes with the first composed picture that needs it.
    fn compose(&mut self, t: f32) -> Work {
        let (first_data, next_item) = self.steps_value.make_contiguous().split_at_mut(1);
        let a = &mut first_data[0];
        let mut state_value = copy(&mut a.image.state_value);
        let mut finished_value = 0;
        if t > 0.0 {
            if let Some(b) = next_item.first_mut() {
                if let Some(skipped_value) = &b.join_value {
                    blend_state(&mut state_value, &a.image.state_value, &mut b.image.state_value, t, skipped_value);
                    // The blur goes from the game's picture itself (weight 1) to its full strength on the next one.
                    state_value.post.blur = a.image.state_value.post.blur.map(|w| w.powf(t));
                    if !std::mem::replace(&mut b.finished, true) { finished_value += 1; }
                }
            }
        }
        if !std::mem::replace(&mut a.finished, true) { finished_value += 1; }
        a.shown_value = true;
        self.composed = (a.image.vbl, t);
        let i = &mut a.image;
        Work { request_value: Request::Draw(Image { state_value, vbl: i.vbl, ppm: i.ppm.take(), window_size: i.window_size, choice: i.choice, menu: i.menu.take(), between: t > 0.0 }), finished_value }
    }

    /// A picture has just been shown: more or fewer in-between pictures depending on what the card manages to do.
    fn drawn(&mut self) {
        if self.pace == 0 || self.trial.is_some() { return; }
        // Only the pictures taken during a continuous movement count.
        if self.steps_value.get(1).is_some_and(|e| e.join_value.is_none()) { return self.level_step.interrupt(); }
        if self.level_step.shown_value(self.now_value(), self.progress.skipped.load(Ordering::Relaxed)) {
            eprintln!("ENGINE smoothness: {} requested, step {}", self.pace, self.level_step.pace());
        }
    }
}

/// Effect that reuses the game's previous picture, or takes a photo of this one: the picture must be drawn as the game made it.
fn feeds_next(e: &ImageState) -> bool {
    e.post.blur.is_some() || e.photo_effects.is_some() || e.mists.iter().chain(&e.sorts).any(|s| s.tex0 == effects::TEX0_PREVIOUS)
}

/// Why a picture cannot be mixed with another one, if so.
fn alone(i: &Image) -> Option<&'static str> {
    let e = &i.state_value;
    let reasons = [(i.menu.is_some(), "menu"), (!e.scene_3d && e.sphere_grid_value.is_none(), "no 3D scene"), (e.freeze.is_some(), "frozen picture"), (e.video.is_some(), "video"), (e.film.is_some(), "film"),
        (e.photo, "snapshot"), (e.post.chain_on.is_some(), "cross-fade"),
        // Ripple: a picture memory only with its trail.
        (e.waves.is_some_and(|o| o.trail.is_some_and(|k| k < 1.0)), "ripple trail")];
    reasons.iter().find(|r| r.0).map(|r| r.1)
}

/// No sphere grid on either side, or the same one. A memory copy comes with a grid whose geometry has to be built again.
fn sphere_grids_joinable(a: &ImageState, b: &ImageState) -> bool {
    match (&a.sphere_grid_value, &b.sphere_grid_value) {
        (None, None) => true,
        (Some((a, _)), Some((b, memory))) => memory.is_none() && sphere_grid::joinable(a, b),
        _ => false,
    }
}

/// Two pictures of the same scene.
fn joinable(a: &ImageState, b: &ImageState) -> bool {
    sphere_grids_joinable(a, b) && b.textures_sorts.is_none() && a.id_map == b.id_map && a.framing == b.framing && a.wide_value == b.wide_value && a.battle == b.battle && a.scenery_value.scenery_off == b.scenery_value.scenery_off
}

/// Frozen scene redrawn from the kept picture: models and textures are sent only once, those of the new picture must
/// not be lost with it. Same actors on both sides: they also take their new look (option changed during the pause).
fn send_again(kept: &mut CharactersState, new: &mut CharactersState) {
    if kept.camera == new.camera && kept.instances.iter().map(|i| i.actor).eq(new.instances.iter().map(|i| i.actor)) {
        kept.instances = std::mem::take(&mut new.instances);
        kept.models_freed = std::mem::take(&mut new.models_freed);
        kept.textures_freed = std::mem::take(&mut new.textures_freed);
    } else {
        // The kept actors still use what the new picture frees: it stays in memory.
        kept.models_freed.clear();
        kept.textures_freed.clear();
    }
    kept.new_models = std::mem::take(&mut new.new_models);
    kept.textures_new = std::mem::take(&mut new.textures_new);
    kept.texture_reflection = new.texture_reflection.take();
}

/// Copy of a picture to draw: what is only done once (sends, floors, photos) leaves the original.
fn copy(e: &mut ImageState) -> ImageState {
    use std::mem::take;
    let p = &mut e.characters_value;
    let characters_value = CharactersState { planned: Vec::new(), camera: p.camera, screen: p.screen, instances: p.instances.clone(), shadows_value: p.shadows_value.clone(), shadows_after: p.shadows_after, new_models: take(&mut p.new_models),
        textures_new: take(&mut p.textures_new), models_freed: take(&mut p.models_freed), textures_freed: take(&mut p.textures_freed), texture_reflection: p.texture_reflection.take() };
    let layer_value = |f: &mut File2d| File2d { quads: f.quads.clone(), images: take(&mut f.images), filters: f.filters, plateau: f.plateau };
    ImageState { characters_value, backgrounds: layer_value(&mut e.backgrounds), texts: layer_value(&mut e.texts), floors: take(&mut e.floors), photo_effects: e.photo_effects.take(), photo: take(&mut e.photo),
        textures_sorts: e.textures_sorts.take(), images_sorts: take(&mut e.images_sorts), sphere_grid_value: e.sphere_grid_value.as_mut().map(|(s, memory)| (s.clone(), memory.take())), framing: e.framing, id_map: e.id_map, battle: e.battle,
        view_value: e.view_value, background: e.background, scenery_value: e.scenery_value.clone(), sprites: e.sprites.clone(), halos: e.halos.clone(), sorts: e.sorts.clone(), gradients: e.gradients.clone(), layers: e.layers.clone(),
        rolls: e.rolls.clone(), video: e.video, scene_3d: e.scene_3d, post: e.post.clone(), waves: e.waves, mists: e.mists.clone(), film: e.film.clone(),
        wide_value: e.wide_value, fps: e.fps, freeze: e.freeze }
}

/// Places the scene of `state_value` (copy of `a`) at time `t` towards `b`. Interface, texts and filters remain those of `a`.
fn blend_state(state_value: &mut ImageState, a: &ImageState, b: &mut ImageState, t: f32, skipped_value: &std::collections::HashSet<u32>) {
    state_value.view_value = smooth_motion::blend_ambience(&a.view_value, &b.view_value, t);
    state_value.background = smooth_motion::blend_background(a.background, b.background, t);
    state_value.scenery_value = smooth_motion::blend_rendering(&a.scenery_value, &b.scenery_value, t);
    let mut characters_value = smooth_motion::blend_characters(&a.characters_value, &b.characters_value, t, skipped_value);
    // Sends of the two pictures; releases of the first only, the second may still be used.
    for p in [&mut state_value.characters_value, &mut b.characters_value] {
        characters_value.new_models.append(&mut p.new_models);
        characters_value.textures_new.append(&mut p.textures_new);
        if let Some(r) = p.texture_reflection.take() { characters_value.texture_reflection = Some(r); }
    }
    characters_value.models_freed.append(&mut state_value.characters_value.models_freed);
    characters_value.textures_freed.append(&mut state_value.characters_value.textures_freed);
    state_value.characters_value = characters_value;
    state_value.floors.append(&mut b.floors);
    state_value.images_sorts.append(&mut b.images_sorts);
    let cameras = smooth_motion::Cameras::new_item(&a.characters_value.camera, &b.characters_value.camera, t);
    state_value.sprites = cameras.sprites(&a.sprites, &b.sprites);
    state_value.sorts = cameras.sprites(&a.sorts, &b.sorts);
    state_value.mists = cameras.sprites(&a.mists, &b.mists);
    state_value.halos = cameras.halos(&a.halos, &b.halos);
    if let (Some((shown, _)), Some((a, _)), Some((b, _))) = (&mut state_value.sphere_grid_value, &a.sphere_grid_value, &b.sphere_grid_value) { *shown = sphere_grid::blend(a, b, t); }
    if t >= 0.5 { state_value.gradients = b.gradients.clone(); state_value.layers = b.layers.clone(); }
}

/// Handles of the SDL2 window (`SDL_GetWindowWMInfo`). `None` if the video system is not recognised.
/// C structure: version (3 bytes), subsystem (u32 at +4), pointers from +8.
pub fn handles_sdl(lib: &libloading::Library, window: *mut std::ffi::c_void) -> Option<Handles> {
    #[cfg(target_os = "macos")]
    // SAFETY: public SDL2 signatures; the view and its layer live as long as the window.
    unsafe {
        let view = lib.get::<unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void>(b"SDL_Metal_CreateView\0").ok()?(window);
        if view.is_null() { return None; }
        let layer = lib.get::<unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void>(b"SDL_Metal_GetLayer\0").ok()?(view);
        // `Engine::with_window` takes the drawing layer in place of the view.
        return Some(Handles(RawDisplayHandle::AppKit(wgpu::rwh::AppKitDisplayHandle::new()), RawWindowHandle::AppKit(wgpu::rwh::AppKitWindowHandle::new(std::ptr::NonNull::new(layer)?))));
    }
    #[cfg(not(target_os = "macos"))]
    {
    use std::{num::NonZeroIsize, ptr::NonNull};
    #[repr(C, align(8))]
    struct Infos { bytes_value: [u8; 128] }
    let mut i = Infos { bytes_value: [0; 128] };
    // SAFETY: public SDL2 signatures; the real structure (72 bytes) fits in the buffer.
    unsafe {
        lib.get::<unsafe extern "C" fn(*mut u8)>(b"SDL_GetVersion\0").ok()?(i.bytes_value.as_mut_ptr());
        if lib.get::<unsafe extern "C" fn(*mut std::ffi::c_void, *mut u8) -> i32>(b"SDL_GetWindowWMInfo\0").ok()?(window, i.bytes_value.as_mut_ptr()) != 1 { return None; }
    }
    let word_value = |n: usize| usize::from_ne_bytes(i.bytes_value[8 + 8 * n..16 + 8 * n].try_into().unwrap());
    let pointer = |n: usize| NonNull::new(word_value(n) as *mut std::ffi::c_void);
    match u32::from_ne_bytes(i.bytes_value[4..8].try_into().unwrap()) {
        1 => { // Windows: window, context, instance
            let mut f = wgpu::rwh::Win32WindowHandle::new(NonZeroIsize::new(word_value(0) as isize)?);
            f.hinstance = NonZeroIsize::new(word_value(2) as isize);
            Some(Handles(RawDisplayHandle::Windows(wgpu::rwh::WindowsDisplayHandle::new()), RawWindowHandle::Win32(f)))
        }
        2 => Some(Handles(RawDisplayHandle::Xlib(wgpu::rwh::XlibDisplayHandle::new(pointer(0), 0)), RawWindowHandle::Xlib(wgpu::rwh::XlibWindowHandle::new(word_value(1) as _)))),
        6 => Some(Handles(RawDisplayHandle::Wayland(wgpu::rwh::WaylandDisplayHandle::new(pointer(0)?)), RawWindowHandle::Wayland(wgpu::rwh::WaylandWindowHandle::new(pointer(1)?)))),
        9 => Some(Handles(RawDisplayHandle::Android(wgpu::rwh::AndroidDisplayHandle::new()), RawWindowHandle::AndroidNdk(wgpu::rwh::AndroidNdkWindowHandle::new(pointer(0)?)))),
        other_value => { eprintln!("ENGINE SDL video system {other_value} has no direct display: offscreen rendering"); None }
    }
    }
}
