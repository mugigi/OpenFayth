// Plain comments: lib.rs (Android) includes this file.
// `ffx-play`: the recompiled game in an SDL2 window.
//
// The game (program and disc image of the player) runs on this thread; at each vertical blank the runtime calls
// `App::on_frame`, which reads the keyboard and controller and notifies the native graphics engine (`engine.rs`, on its own
// thread). SDL2 is loaded at run time; it only handles the window, the input and the sound output: the picture comes from wgpu.
//
// Variables: FFX_ISO=<disc image>, FFX_GLES=1 (OpenGL ES, Linux), FFX_PLAY_SCALE=1..6, FFX_PLAY_FULLSCREEN=1,
// FFX_PLAY_STATS_STDOUT=1, FFX_PLAY_MAX_VBL=N, FFX_PLAY_SDL=<library name>, FFX_PLAY_NOSDL=1 (no window),
// FFX_PLAY_PPM_EVERY=N + FFX_PLAY_PPM_DIR=d (a picture every N frames), FFX_PLAY_QUIT_PAD=1 (console without keyboard).

mod captures;
mod direct_start;
mod disc_choice;
mod import_saves;
mod game_code;
mod earlier;
mod save_states;
mod launcher;
mod live_language;
mod menu;
mod menu_help;
mod news;
mod gpu;
mod measurements;
mod engine;
mod settings;
mod ui_text;
mod update;
mod self_update;

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::ManuallyDrop;
use std::rc::Rc;

use ffx_dispatch::{dispatch, Ctx};
use libloading::Library;
use ps2_elf::Elf;
use ps2_rt::frontend::{self, Actions, Frame, Stats, BTN_BOTTOM, BTN_SQUARE, BTN_CROSS, BTN_RIGHT, BTN_LEFT, BTN_TOP, BTN_L1, BTN_L2, BTN_L3, BTN_R1, BTN_R2, BTN_R3, BTN_ROUND, BTN_SELECT, BTN_START, BTN_TRIANGLE};

// --- SDL2 constants used (values of SDL 2.0.x) -----------------------
const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_INIT_GAMECONTROLLER: u32 = 0x0000_2000;
const SDL_WINDOW_SHOWN: u32 = 0x0000_0004;
/// Window with an OpenGL ES context (console).
const SDL_WINDOW_OPENGL: u32 = 0x2;
/// Without it, SDL gives every Android window to OpenGL and Vulkan cannot use it.
const SDL_WINDOW_VULKAN: u32 = 0x1000_0000;
/// Android: the game is on screen again, with a new drawing surface.
const SDL_APP_DIDENTERFOREGROUND: u32 = 0x106;
const SDL_WINDOW_METAL: u32 = 0x2000_0000;
const SDL_WINDOW_ALLOW_HIGHDPI: u32 = 0x2000;
const SDL_WINDOW_RESIZABLE: u32 = 0x20;
/// `FFX_PLAY_FULLSCREEN=1` or F11: full screen without changing the definition (0x1 | 0x1000). The old value 0x1000_1000
/// actually requested a Vulkan window, which SDL refuses with OpenGL.
const SDL_WINDOW_FULLSCREEN_DESKTOP: u32 = 0x1001;
/// Reduced: the surface no longer has pixels, nothing to draw.
const SDL_WINDOW_MINIMIZED: u32 = 0x40;
const SDL_WINDOWPOS_UNDEFINED: c_int = 0x1FFF_0000;
const SDL_QUIT: u32 = 0x0000_0100;
const SDL_KEYDOWN: u32 = 0x0000_0300;

// Physical codes (scancodes) of SDL2, stable from one platform to another.
const SC_A: usize = 4;
const SC_D: usize = 7;
const SC_C: usize = 6;
const SC_E: usize = 8;
const SC_1: usize = 30;
const SC_3: usize = 32;
const SC_V: usize = 25;
const SC_Q: usize = 20;
const SC_S: usize = 22;
const SC_W: usize = 26;
const SC_X: usize = 27;
const SC_Z: usize = 29;
const SC_RETURN: usize = 40;
const SC_ESCAPE: usize = 41;
const SC_SPACE: usize = 44;
const SC_F1: usize = 58;
const SC_F2: usize = 59;
const SC_F5: usize = 62;
const SC_F6: usize = 63;
const SC_F11: usize = 68;

/// VBlank number of the PARTIAL picture sent by `frontend::f5_start_vbl`
/// (F5 in GS-LIGHT): neither capture, nor FFX_PLAY_MAX_VBL stop, nor F5 consumed.
const VBL_IMAGE_PARTIAL: u64 = u64::MAX - 2;

/// `FFX_PLAY_SAVE_AT=v1,v2,...`: triggers F5 (state save) at the given
/// VBLs, without keyboard (automatic save/resume tests).
fn save_auto(vbl: u64) -> bool {
    // `FFX_PLAY_AUTOSAVE=N`: rotating automatic save every N VBLs (0 = inactive).
    static N: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    let n = *N.get_or_init(|| std::env::var("FFX_PLAY_AUTOSAVE").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
    // partial pictures carry a sentinel number close to u64::MAX: ignore them
    if n > 0 && vbl < u64::MAX / 2 && !ps2_rt::frontend::VU1_CORRUPT.load(Relaxed) && vbl / n > LAST.load(Relaxed) {
        let first_value = LAST.swap(vbl / n, Relaxed) == 0;
        if !first_value {
            ps2_rt::frontend::AUTOSAVE_REQUEST.store(true, Relaxed);
            return true;
        }
    }
    static L: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        std::env::var("FFX_PLAY_SAVE_AT")
            .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default()
    })
    .contains(&vbl)
}
const SC_RIGHT: usize = 79;
const SC_LEFT: usize = 80;
const SC_DOWN: usize = 81;
const SC_UP: usize = 82;

// SDL_GameController buttons (indices of SDL_GameControllerButton).
const GC_A: c_int = 0;
const GC_B: c_int = 1;
const GC_X: c_int = 2;
const GC_Y: c_int = 3;
const GC_BACK: c_int = 4;
const GC_START: c_int = 6;
const GC_LEFTSHOULDER: c_int = 9;
const GC_RIGHTSHOULDER: c_int = 10;
const GC_LEFTSTICK: c_int = 7;
const GC_RIGHTSTICK: c_int = 8;
const GC_DPAD_UP: c_int = 11;
const GC_DPAD_DOWN: c_int = 12;
const GC_DPAD_LEFT: c_int = 13;
const GC_DPAD_RIGHT: c_int = 14;
// Axes: sticks (-32768..32767) and analog triggers (0..32767).
const GC_AXIS_LEFTX: c_int = 0;
const GC_AXIS_LEFTY: c_int = 1;
const GC_AXIS_RIGHTX: c_int = 2;
const GC_AXIS_RIGHTY: c_int = 3;
const GC_AXIS_TRIGGERLEFT: c_int = 4;
const GC_AXIS_TRIGGERRIGHT: c_int = 5;

type FnInit = unsafe extern "C" fn(u32) -> c_int;
type FnErrStr = unsafe extern "C" fn() -> *const c_char;
type FnCreateWindow = unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, c_int, u32) -> *mut c_void;
type FnVoid1 = unsafe extern "C" fn(*mut c_void);
type FnRet1 = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnPollEvent = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnKeyboardState = unsafe extern "C" fn(*mut c_int) -> *const u8;
type FnRetI = unsafe extern "C" fn() -> c_int;
type FnIsGc = unsafe extern "C" fn(c_int) -> c_int;
type FnGcOpen = unsafe extern "C" fn(c_int) -> *mut c_void;
type FnGcButton = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnGcAxis = unsafe extern "C" fn(*mut c_void, c_int) -> i16;
type FnGcName = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type FnGetDriver = unsafe extern "C" fn() -> *const c_char;
type FnSize = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int);
type FnFlags = unsafe extern "C" fn(*mut c_void) -> u32;
type FnTitle = unsafe extern "C" fn(*mut c_void, *const c_char);
type FnFullScreen = unsafe extern "C" fn(*mut c_void, u32) -> c_int;

#[repr(align(8))]
struct SdlEvent {
    raw: [u8; 64],
}

/// SDL2 loaded dynamically + window, events and gamepad.
///
/// `lib` is in `ManuallyDrop`: the library is NEVER unloaded. After
/// `SDL_Quit`, a `dlclose` of SDL2 brings the process down on some
/// combinations (`offscreen`/`dummy` test driver, Windows) although all the
/// useful work is already written. Leaving the library mapped until the end
/// of the process costs nothing (the kernel frees it) and avoids this exit crash.
struct Sdl {
    lib: ManuallyDrop<Library>,
    win: *mut c_void,
    gc: *mut c_void,
    /// Counter to look for a gamepad plugged in during play.
    gc_scan: u32,
    // symbols
    f_poll: FnPollEvent,
    f_keys: FnKeyboardState,
    f_num_joysticks: FnRetI,
    f_is_gc: FnIsGc,
    f_gc_open: FnGcOpen,
    f_gc_button: FnGcButton,
    f_gc_axis: FnGcAxis,
    f_gc_close: FnVoid1,
    f_gc_attached: FnRet1,
    f_quit: unsafe extern "C" fn(),
    f_hide: FnVoid1,
    f_destroy_window: FnVoid1,
    f_size: FnSize,
    f_flags: FnFlags,
    f_title: FnTitle,
    f_full_screen: FnFullScreen,
    f_set_size: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    f_set_place: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    f_display: unsafe extern "C" fn(*mut c_void) -> c_int,
    f_room: unsafe extern "C" fn(c_int, *mut [c_int; 4]) -> c_int,
    /// Format and resolution the window was last given the size of.
    fitted: std::cell::Cell<(bool, u16)>,
    f_pump: unsafe extern "C" fn(),
}

fn sym<'a, T>(lib: &'a Library, name: &[u8]) -> Result<T, String>
where
    T: Copy,
{
    unsafe {
        lib.get::<T>(name)
            .map(|s| *s)
            .map_err(|e| format!("missing SDL2 symbol {}: {e}", String::from_utf8_lossy(name)))
    }
}

impl Sdl {
    fn load() -> Result<Self, String> {
        let names_value: Vec<String> = match std::env::var("FFX_PLAY_SDL") {
            Ok(n) => vec![n],
            Err(_) => vec![
                "libSDL2-2.0.so.0".into(),
                "libSDL2-2.0.so".into(),
                "SDL2.dll".into(),
                "libSDL2.dylib".into(),
            ],
        };
        let mut last_value = String::new();
        let mut lib = None;
        for n in &names_value {
            match unsafe { Library::new(n) } {
                Ok(l) => {
                    lib = Some(l);
                    break;
                }
                Err(e) => last_value = format!("{n}: {e}"),
            }
        }
        let lib = lib.ok_or_else(|| format!("SDL2 not found ({last_value})"))?;
        unsafe {
            let init: FnInit = sym(&lib, b"SDL_Init\0")?;
            let f_err: FnErrStr = sym(&lib, b"SDL_GetError\0")?;
            let sdlerr = |e: FnErrStr| -> String {
                let p = e();
                if p.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            if init(SDL_INIT_VIDEO | SDL_INIT_GAMECONTROLLER) != 0 {
                return Err(format!("SDL_Init: {}", sdlerr(f_err)));
            }
            let create_window: FnCreateWindow = sym(&lib, b"SDL_CreateWindow\0")?;
            let scale: i32 = std::env::var("FFX_PLAY_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 6);
            // FFX_169: 16:9 window. The logical height stays 512 (the vertical scale
            // does not change) and the width goes from 640 to 854: the game's
            // 512x448 frame is therefore stretched horizontally by 854/640 = 4/3, which
            // exactly cancels the 0.75 factor applied to the camera by the
            // option (wider field of view, shapes and texts unchanged).
            let (log_w, log_h) = logical_169();
            let (ww, wh) = (log_w * scale, log_h * scale);
            let title = CString::new("Final Fantasy X").unwrap();
            if engine::gles() { engine::prepare_gles(&lib); }
            let full_value = if std::env::var("FFX_PLAY_FULLSCREEN").map_or(settings::choice().full_screen, |v| v == "1") { SDL_WINDOW_FULLSCREEN_DESKTOP } else { 0 };
            let gl = if engine::gles() { SDL_WINDOW_OPENGL } else if cfg!(target_os = "android") { SDL_WINDOW_VULKAN } else if cfg!(target_os = "macos") { SDL_WINDOW_METAL | SDL_WINDOW_ALLOW_HIGHDPI } else { 0 };
            // The native engine draws in the window itself; SDL only keeps the events.
            let win = create_window(title.as_ptr(), SDL_WINDOWPOS_UNDEFINED, SDL_WINDOWPOS_UNDEFINED, ww, wh, SDL_WINDOW_SHOWN | SDL_WINDOW_RESIZABLE | full_value | gl);
            if win.is_null() {
                return Err(format!("SDL_CreateWindow({ww}x{wh}): {}", sdlerr(f_err)));
            }
            let driver = match lib.get::<FnGetDriver>(b"SDL_GetCurrentVideoDriver\0") {
                Ok(f) => {
                    let p = f();
                    if p.is_null() {
                        "?".into()
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                }
                Err(_) => "?".into(),
            };
            eprintln!("PLAY SDL2 loaded ({}) video driver={driver} window={ww}x{wh}", names_value[0]);
            // Gamepad: first available controller.
            let f_num_joysticks: FnRetI = sym(&lib, b"SDL_NumJoysticks\0")?;
            let f_is_gc: FnIsGc = sym(&lib, b"SDL_IsGameController\0")?;
            let f_gc_open: FnGcOpen = sym(&lib, b"SDL_GameControllerOpen\0")?;
            let mut gc = std::ptr::null_mut();
            let n = f_num_joysticks();
            for i in 0..n {
                if f_is_gc(i) != 0 {
                    gc = f_gc_open(i);
                    if !gc.is_null() {
                        let f_name: FnGcName = sym(&lib, b"SDL_GameControllerName\0")?;
                        let p = f_name(gc);
                        let name_value = if p.is_null() { "?".into() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
                        eprintln!("PLAY controller {i}: {name_value}");
                        break;
                    }
                }
            }
            if gc.is_null() {
                eprintln!("PLAY controller: none (keyboard only); joysticks={n}");
            }
            let sdl = Sdl {
                win,
                gc,
                gc_scan: 0,
                f_poll: sym(&lib, b"SDL_PollEvent\0")?,
                f_keys: sym(&lib, b"SDL_GetKeyboardState\0")?,
                f_num_joysticks,
                f_is_gc,
                f_gc_open,
                f_gc_button: sym(&lib, b"SDL_GameControllerGetButton\0")?,
                f_gc_axis: sym(&lib, b"SDL_GameControllerGetAxis\0")?,
                f_gc_close: sym(&lib, b"SDL_GameControllerClose\0")?,
                f_gc_attached: sym(&lib, b"SDL_GameControllerGetAttached\0")?,
                f_quit: sym(&lib, b"SDL_Quit\0")?,
                f_hide: sym(&lib, b"SDL_HideWindow\0")?,
                f_destroy_window: sym(&lib, b"SDL_DestroyWindow\0")?,
                // On a Mac a window has more pixels than its size says.
                f_size: sym(&lib, if cfg!(target_os = "macos") { b"SDL_GetWindowSizeInPixels\0" } else { b"SDL_GetWindowSize\0" })?,
                f_flags: sym(&lib, b"SDL_GetWindowFlags\0")?,
                f_title: sym(&lib, b"SDL_SetWindowTitle\0")?,
                f_full_screen: sym(&lib, b"SDL_SetWindowFullscreen\0")?,
                f_pump: sym(&lib, b"SDL_PumpEvents\0")?,
                f_set_size: sym(&lib, b"SDL_SetWindowSize\0")?,
                f_set_place: sym(&lib, b"SDL_SetWindowPosition\0")?,
                f_display: sym(&lib, b"SDL_GetWindowDisplayIndex\0")?,
                f_room: sym(&lib, b"SDL_GetDisplayUsableBounds\0")?,
                fitted: std::cell::Cell::new((false, 0)),
                lib: ManuallyDrop::new(lib),
            };
            if std::env::var_os("FFX_PLAY_SCALE").is_none() { sdl.fit(); }
            Ok(sdl)
        }
    }

    /// Reads the pending events: (types of keys seen, quit).
    fn poll(&mut self, keys: &mut Vec<usize>) -> bool {
        let mut ev = SdlEvent { raw: [0u8; 64] };
        let mut quit = false;
        unsafe {
            while (self.f_poll)(&mut ev as *mut SdlEvent as *mut c_void) != 0 {
                let p: &[u8] = &ev.raw;
                let ty = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                if ty == SDL_APP_DIDENTERFOREGROUND { engine::BACK_ON_SCREEN.store(true, std::sync::atomic::Ordering::Relaxed); }
                if ty == SDL_QUIT {
                    quit = true;
                } else if ty == SDL_KEYDOWN {
                    // SDL_KeyboardEvent: keysym.scancode at offset 16.
                    let sc = u32::from_le_bytes([p[16], p[17], p[18], p[19]]) as usize;
                    keys.push(sc);
                }
            }
        }
        quit
    }

    /// PS2 button mask from the keyboard and the gamepad.
    fn read_pad(&mut self, keys: &[usize]) -> u16 {
        let mut m = 0u16;
        unsafe {
            let mut n: c_int = 0;
            let st = (self.f_keys)(&mut n);
            let down = |sc: usize| -> bool { !st.is_null() && *st.add(sc) != 0 };
            if down(SC_UP) {
                m |= BTN_TOP;
            }
            if down(SC_DOWN) {
                m |= BTN_BOTTOM;
            }
            if down(SC_LEFT) {
                m |= BTN_LEFT;
            }
            if down(SC_RIGHT) {
                m |= BTN_RIGHT;
            }
            // Z=SQUARE, X=CROSS, C=CIRCLE, V=TRIANGLE, Enter=START, Space=SELECT,
            // Q/E=L1/R1, 1/3=L2/R2. WASD drives the left stick (see read_sticks).
            if down(SC_X) {
                m |= BTN_CROSS;
            }
            if down(SC_C) {
                m |= BTN_ROUND;
            }
            if down(SC_Z) {
                m |= BTN_SQUARE;
            }
            if down(SC_V) {
                m |= BTN_TRIANGLE;
            }
            if down(SC_RETURN) {
                m |= BTN_START;
            }
            if down(SC_SPACE) {
                m |= BTN_SELECT;
            }
            if down(SC_Q) {
                m |= BTN_L1;
            }
            if down(SC_E) {
                m |= BTN_R1;
            }
            if down(SC_1) {
                m |= BTN_L2;
            }
            if down(SC_3) {
                m |= BTN_R2;
            }
        }
        let _ = keys;
        m | self.read_pad_gc()
    }

    /// Gamepad plugged in after the launch: new try about every 2 s.
    fn find_pad(&mut self) {
        self.gc_scan = self.gc_scan.wrapping_add(1);
        if self.gc_scan % 100 != 1 {
            return;
        }
        unsafe {
            for i in 0..(self.f_num_joysticks)() {
                if (self.f_is_gc)(i) != 0 {
                    let gc = (self.f_gc_open)(i);
                    if !gc.is_null() {
                        eprintln!("PLAY controller connected (index {i})");
                        self.gc = gc;
                        return;
                    }
                }
            }
        }
    }

    /// Analog sticks (right x, right y, left x, left y) in PS2 format
    /// (0x00..0xff, 0x80 = center), dead zone of about 12%. `None` without a gamepad.
    fn read_sticks(&mut self) -> Option<[u8; 4]> {
        let axis_value = |a: c_int| -> u8 {
            let v = unsafe { (self.f_gc_axis)(self.gc, a) } as i32;
            if v.abs() < 4000 {
                0x80
            } else {
                ((v + 32768) >> 8).clamp(0, 255) as u8
            }
        };
        if !self.gc.is_null() {
            return Some([axis_value(GC_AXIS_RIGHTX), axis_value(GC_AXIS_RIGHTY), axis_value(GC_AXIS_LEFTX), axis_value(GC_AXIS_LEFTY)]);
        }
        // Fallback keyboard: WASD = left stick, centred at 0x80. The right
        // stick stays centred (no key drives it).
        let mut n: c_int = 0;
        let st = unsafe { (self.f_keys)(&mut n) };
        if st.is_null() {
            return None;
        }
        let down = |sc: usize| unsafe { *st.add(sc) != 0 };
        let (mut x, mut y) = (0i32, 0i32);
        if down(SC_D) { x += 1; }
        if down(SC_A) { x -= 1; }
        if down(SC_S) { y += 1; }
        if down(SC_W) { y -= 1; }
        if x == 0 && y == 0 {
            return None;
        }
        let byte = |v: i32| ((v * 127) + 0x80).clamp(0, 255) as u8;
        Some([0x80, 0x80, byte(x), byte(y)])
    }

    fn read_pad_gc(&mut self) -> u16 {
        // Gamepad unplugged or asleep: close it, otherwise it is never reopened and the WASD keyboard stays ignored.
        // SAFETY: `gc` comes from `SDL_GameControllerOpen` and is only closed here and at exit.
        if !self.gc.is_null() && unsafe { (self.f_gc_attached)(self.gc) } == 0 {
            eprintln!("PLAY controller disconnected");
            unsafe { (self.f_gc_close)(self.gc) };
            self.gc = std::ptr::null_mut();
            self.gc_scan = 0;
        }
        if self.gc.is_null() {
            self.find_pad();
            return 0;
        }
        let mut m = 0u16;
        unsafe {
            let b = |btn: c_int| (self.f_gc_button)(self.gc, btn) != 0;
            if b(GC_A) {
                m |= BTN_CROSS;
            }
            if b(GC_B) {
                m |= BTN_ROUND;
            }
            if b(GC_X) {
                m |= BTN_SQUARE;
            }
            if b(GC_Y) {
                m |= BTN_TRIANGLE;
            }
            if b(GC_BACK) {
                m |= BTN_SELECT;
            }
            if b(GC_START) {
                m |= BTN_START;
            }
            if b(GC_DPAD_UP) {
                m |= BTN_TOP;
            }
            if b(GC_DPAD_DOWN) {
                m |= BTN_BOTTOM;
            }
            if b(GC_DPAD_LEFT) {
                m |= BTN_LEFT;
            }
            if b(GC_DPAD_RIGHT) {
                m |= BTN_RIGHT;
            }
            if b(GC_LEFTSTICK) {
                m |= BTN_L3;
            }
            if b(GC_RIGHTSTICK) {
                m |= BTN_R3;
            }
            if b(GC_LEFTSHOULDER) {
                m |= BTN_L1;
            }
            if b(GC_RIGHTSHOULDER) {
                m |= BTN_R1;
            }
            if (self.f_gc_axis)(self.gc, GC_AXIS_TRIGGERLEFT) > 8192 {
                m |= BTN_L2;
            }
            if (self.f_gc_axis)(self.gc, GC_AXIS_TRIGGERRIGHT) > 8192 {
                m |= BTN_R2;
            }
        }
        m
    }
}

impl Sdl {
    /// [0, 0]: window reduced (SDL then keeps the old size, but the surface is empty).
    fn window_size(&self) -> [u32; 2] {
        let (mut l, mut h) = (0, 0);
        unsafe {
            if (self.f_flags)(self.win) & SDL_WINDOW_MINIMIZED != 0 { return [0, 0]; }
            (self.f_size)(self.win, &mut l, &mut h);
        }
        [l.max(0) as u32, h.max(0) as u32]
    }

    /// Gives the window the format and size of the picture, when the player has just changed them. Full screen: at the return
    /// to a window. A maximised window keeps the size of the screen.
    fn fit(&self) {
        const MAXIMIZED: u32 = 0x80;
        const CENTERED: c_int = 0x2fff_0000;
        let c = settings::choice();
        let wanted = (c.wide_value, c.lines_value);
        if cfg!(target_os = "android") || engine::gles() || self.fitted.get() == wanted || self.in_full_screen() { return; }
        self.fitted.set(wanted);
        // SAFETY: public SDL2 functions, window alive; `room` is an SDL_Rect.
        unsafe {
            if (self.f_flags)(self.win) & (MAXIMIZED | SDL_WINDOW_MINIMIZED) != 0 { return; }
            let mut room = [0; 4];
            if (self.f_room)((self.f_display)(self.win).max(0), &mut room) != 0 { room = [0, 0, 1280, 720]; }
            let [l, h] = window_for(settings::size_value(c.wide_value, c.lines_value.max(480)), [room[2], room[3]]);
            (self.f_set_size)(self.win, l, h);
            (self.f_set_place)(self.win, CENTERED, CENTERED);
        }
    }

    fn hide(&self) { unsafe { (self.f_hide)(self.win) } }

    fn title(&self, text_value: &str) {
        if let Ok(t) = CString::new(text_value) { unsafe { (self.f_title)(self.win, t.as_ptr()) } }
    }

    fn in_full_screen(&self) -> bool { unsafe { (self.f_flags)(self.win) & SDL_WINDOW_FULLSCREEN_DESKTOP == SDL_WINDOW_FULLSCREEN_DESKTOP } }

    fn full_toggle_screen(&self) {
        unsafe {
            let full_value = (self.f_flags)(self.win) & SDL_WINDOW_FULLSCREEN_DESKTOP == SDL_WINDOW_FULLSCREEN_DESKTOP;
            (self.f_full_screen)(self.win, if full_value { 0 } else { SDL_WINDOW_FULLSCREEN_DESKTOP });
            // Kept for the next start.
            settings::rule(settings::Choice { full_screen: !full_value, ..settings::choice() });
            self.fit();
        }
    }
}

/// Size of a window for a picture, as large as the picture if the desktop (`room`) has the place, title bar included.
fn window_for(picture: [u32; 2], room: [c_int; 2]) -> [c_int; 2] {
    let [l, h] = picture.map(|v| v as f32);
    let k = (room[0] as f32 / l).min((room[1] - 40).max(1) as f32 / h).min(1.0);
    [(l * k).round() as c_int, (h * k).round() as c_int]
}

#[cfg(test)]
#[test]
fn window_follows_the_picture() {
    assert_eq!(window_for([1280, 720], [1920, 1040]), [1280, 720]);
    assert_eq!(window_for([1440, 1080], [2560, 1400]), [1440, 1080]);
    // Larger than the desktop: same shape, the title bar stays on screen.
    assert_eq!(window_for([3840, 2160], [1920, 1040]), [1778, 1000]);
}

impl Drop for Sdl {
    fn drop(&mut self) {
        unsafe {
            if !self.gc.is_null() {
                (self.f_gc_close)(self.gc);
            }
            if !self.win.is_null() {
                (self.f_destroy_window)(self.win);
            }
            (self.f_quit)();
        }
    }
}

/// Logical size (width, height) of the window and of the presented render.
///
/// Without `FFX_169`: `(640, 512)`, exactly as before (no change).
/// With `FFX_169=1`: height 512 unchanged (no vertical scaling),
/// width `FFX_169_W` (default **854** = 640 x 4/3), bounded to [640 ; 2048] and
/// rounded to an even value (sharp SDL text).
///
/// The width must stay consistent with the camera factor:
/// `FFX_169_FX = 0.8 x 640 / width`. For 854 this gives 0.5995, i.e. the
/// constant 0.6 of the PCSX2 patch (the 0.08% gap is < 1 pixel over 640).
/// For a strictly 16:9 window at 512 high (width 910, 910/512 = 1.777),
/// launch with `FFX_169_FX=0.562`: the shapes then stay round, but this is no longer
/// the constant of the reference patch.
fn logical_169() -> (i32, i32) {
    if !*ps2_rt::FFX_169 {
        return (640, 512);
    }
    let width = std::env::var("FFX_169_W")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .map(|v| v.clamp(640, 2048))
        .unwrap_or(854);
    (width & !1, 512)
}

/// Stops ffx-play with a message (configuration or initialisation impossible).
/// Programs of the European discs whose code is the one this game was translated from; only the texts and voices differ.
const PROGRAMS: [(&str, &str); 5] = [("SCES_504.91", "French"), ("SCES_504.90", "English"), ("SCES_504.93", "Italian"), ("SCES_504.92", "German"), ("SCES_504.94", "Spanish")];

/// Fingerprint (FNV-1a per word) of the `.text` section: 0x20049c bytes starting at 0x1000 in the file.
fn fingerprint_code(elf: &[u8]) -> Option<u64> {
    let code = elf.get(0x1000..0x1000 + 0x20049c)?;
    Some(code.chunks_exact(4).fold(0xcbf2_9ce4_8422_2325u64, |h, m| (h ^ u32::from_le_bytes(m.try_into().unwrap()) as u64).wrapping_mul(0x100_0000_01b3)))
}
const CODE_TRANSLATE: u64 = 0x259681f7a28c7f30;

/// Game program read from the ISO. A disc with different code would be played with the wrong instructions: it is refused.
fn disc_program(iso: &str) -> Result<Vec<u8>, String> {
    let Some((name_value, language_value, mut bytes_value)) = PROGRAMS.iter().find_map(|&(n, l)| ps2_rt::iso9660::read_file(iso, n).ok().map(|b| (n, l, b))) else {
        return Err(format!("Disc image not found, or not a European Final Fantasy X (SCES-50490 to 50494): {iso}"));
    };
    if language_value == "English" && ffx_assets::language_pack::active().is_none() {
        // Same program, but its files are numbered differently: `activate_language` must have handled it.
        return Err(format!("English disc ({name_value}): its file table could not be read. Extract its language file (--extract-language \"{iso}\"), play with another European disc, then pick English in the menu."));
    }
    if matches!(language_value, "German" | "Spanish") {
        // same program as the other languages, at shifted addresses
        if let Some(o) = ffx_rewritten::eu_discs::program_value(&bytes_value) { bytes_value = o; }
    }
    if fingerprint_code(&bytes_value) != Some(CODE_TRANSLATE) {
        return Err(format!("{language_value} disc ({name_value}): its program differs from the one this build was made for, it is not supported yet."));
    }
    eprintln!("ELF {name_value} ({language_value}) read from the ISO ({} bytes)", bytes_value.len());
    Ok(bytes_value)
}


/// Makes the virtual disc from every language pack found; must run before anything reads the disc.
fn activate_language(iso: &str) {
    use ffx_assets::language_pack as lp;
    let (_, found) = settings::languages();
    let packs: Vec<_> = found.iter().filter_map(|&l| lp::find(l, &lp::directories())).collect();
    let path = std::path::Path::new(iso);
    // A damaged pack must not take the others away.
    if let Err(e) = lp::prepare(path, &packs) {
        eprintln!("LANGUAGE packs: {e}");
        let good: Vec<_> = packs.into_iter().filter(|p| lp::prepare(path, std::slice::from_ref(p)).is_ok()).collect();
        if let Err(e) = lp::prepare(path, &good) { eprintln!("LANGUAGE {iso}: {e}"); }
    }
}

/// `--extract-language <iso>`: writes the language pack of another European disc into the current directory.
fn extract_language(iso: &str) -> i32 {
    use ffx_assets::language_pack;
    let path = std::path::Path::new(iso);
    let Some(language) = language_pack::disc_language(path) else {
        eprintln!("LANGUAGE {iso}: not a European Final Fantasy X disc image");
        return 2;
    };
    let out = language.file_name();
    let base = std::env::var_os("FFX_ISO").map(std::path::PathBuf::from).filter(|p| language_pack::disc_language(p).is_some());
    let mut shown = 0;
    let done = language_pack::extract(path, base.as_deref(), out.as_ref(), |f| {
        let tens = (f * 10.0) as u32;
        if tens > shown { shown = tens; eprintln!("LANGUAGE: {} %", tens * 10); }
    });
    match done {
        Ok(_) => { eprintln!("LANGUAGE: {out} ready"); 0 }
        Err(e) => { eprintln!("LANGUAGE: extraction failed: {e}"); 2 }
    }
}

fn fatal(msg: String) -> ! {
    eprintln!("PLAY error: {msg}");
    // A new version on trial ends at once: the previous one is put back.
    if !self_update::on_trial() { box_error(&msg); }
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    unsafe { dry_output(2) }
}

/// Message window under Windows and macOS, where the console may be hidden or redirected. Elsewhere, the log is enough.
fn box_error(msg: &str) {
    if !cfg!(any(windows, target_os = "macos")) { return; }
    let (Ok(title), Ok(text_value)) = (CString::new("Final Fantasy X"), CString::new(msg)) else { return };
    // SAFETY: public SDL2 signature (0x10 = error); usable even without `SDL_Init`. Library never unloaded.
    unsafe {
        let Ok(lib) = Library::new(if cfg!(windows) { "SDL2.dll" } else { "./libSDL2.dylib" }).map(ManuallyDrop::new) else { return };
        if let Ok(f) = lib.get::<unsafe extern "C" fn(u32, *const c_char, *const c_char, *mut c_void) -> c_int>(b"SDL_ShowSimpleMessageBox\0") {
            f(0x10, title.as_ptr(), text_value.as_ptr(), std::ptr::null_mut());
        }
    }
}

/// Trials: `FFX_MENU_TEST=<vbl>:<keys>` opens the menu at this VBL (H, B, G, D: arrows; f: picture without the menu;
/// w: waits for the end of the download of an update).
fn trial_menu(vbl: u64) -> Option<String> {
    static TRIAL: std::sync::LazyLock<Option<(u64, String)>> = std::sync::LazyLock::new(|| {
        let v = std::env::var("FFX_MENU_TEST").ok()?;
        let (n, t) = v.split_once(':')?;
        Some((n.parse().ok()?, t.to_string()))
    });
    TRIAL.as_ref().filter(|e| e.0 == vbl).map(|e| e.1.clone())
}

/// Trials: `FFX_TEST_COMBINATION=<vbl>,<vbl>` holds the speed combination for 10 VBLs from each of them.
fn trial_combination(vbl: u64) -> bool {
    static TRIAL: std::sync::LazyLock<Vec<u64>> = std::sync::LazyLock::new(|| std::env::var("FFX_TEST_COMBINATION").map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect()).unwrap_or_default());
    TRIAL.iter().any(|&v| (v..v + 10).contains(&vbl))
}

/// Trials only: `FFX_TEST_SHORTCUT=<vbl>:<vbl>:<name>,...` holds the buttons of a shortcut from one to the other.
fn trial_shortcut(vbl: u64) -> u16 {
    static TRIAL: std::sync::LazyLock<Vec<(u64, u64, usize)>> = std::sync::LazyLock::new(|| std::env::var("FFX_TEST_SHORTCUT").map(|v| v.split(',').filter_map(|t| {
        let mut p = t.split(':');
        Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, settings::SHORTCUTS.iter().position({ let n = p.next()?; move |s| *s == n })?))
    }).collect()).unwrap_or_default());
    TRIAL.iter().filter(|t| (t.0..t.1).contains(&vbl)).map(|t| settings::choice().shortcuts[t.2]).fold(0, |a, b| a | b)
}

/// Trials only: `FFX_TEST_SELECT=<vbl>:<vbl>` holds SELECT from one to the other.
fn trial_select(vbl: u64) -> bool {
    static TRIAL: std::sync::LazyLock<Option<(u64, u64)>> = std::sync::LazyLock::new(|| { let v = std::env::var("FFX_TEST_SELECT").ok()?; let (a, b) = v.split_once(':')?; Some((a.parse().ok()?, b.parse().ok()?)) });
    TRIAL.is_some_and(|(a, b)| (a..b).contains(&vbl))
}

/// Trials only: `FFX_TEST_PASS=<vbl>:<vbl>` holds Cross from one to the other.
fn trial_pass(vbl: u64) -> bool {
    static TRIAL: std::sync::LazyLock<Option<(u64, u64)>> = std::sync::LazyLock::new(|| { let v = std::env::var("FFX_TEST_PASS").ok()?; let (a, b) = v.split_once(':')?; Some((a.parse().ok()?, b.parse().ok()?)) });
    TRIAL.is_some_and(|(a, b)| (a..b).contains(&vbl))
}

/// State of the application, shared between the VBlank callback and `main`.
struct App {
    /// Native engine. Declared BEFORE `sdl`: destroyed before the window it displays.
    engine_value: Option<engine::Thread>,
    sdl: Option<Sdl>,
    presented: u64,
    show_stats: bool,
    pad: u16,
    sticks: Option<[u8; 4]>,
    quit: bool,
    max_vbl: Option<u64>,
    /// VBlank of the first callback: `FFX_PLAY_MAX_VBL` counts from there.
    vbl0: Option<u64>,
    save_req: bool,
    last_stats: Option<Stats>,
    /// PPM capture of the presented picture every N absolute VBlanks (0 = never).
    ppm_every: u64,
    ppm_dir: String,
    /// Start of the FPS measurement, pictures already shown, last result.
    fps: Option<(std::time::Instant, u64, f64)>,
    measurements_value: measurements::Measurements,
    /// Native engine: last update of the speed in the window title.
    title_t: Option<std::time::Instant>,
    trigger: settings::Trigger,
    passage: settings::Passage,
    /// `FFX_PLAY_QUIT_PAD=1`: telephone or console, without window nor keyboard.
    handheld: bool,
    /// Settings menu requested: it opens at the next picture finished by the game.
    menu_request: bool,
    select: settings::SelectKey,
    /// An update was installed from the menu: the game starts again once closed.
    restart: bool,
    /// The first picture has been reported to the updater.
    shown_once: bool,
}

impl App {
    fn new() -> Self {
        let sdl = if std::env::var_os("FFX_PLAY_NOSDL").is_some() {
            eprintln!("PLAY windowless mode (FFX_PLAY_NOSDL)");
            None
        } else {
            match Sdl::load() {
                Ok(s) => Some(s),
                Err(e) => fatal(format!("SDL2: {e}")),
            }
        };
        App {
            sdl,
            presented: 0,
            show_stats: !std::env::var("FFX_PLAY_STATS").map(|v| v == "0").unwrap_or(false),
            pad: 0,
            sticks: None,
            quit: false,
            max_vbl: std::env::var("FFX_PLAY_MAX_VBL").ok().and_then(|v| v.parse().ok()),
            vbl0: None,
            save_req: false,
            last_stats: None,
            engine_value: None,
            ppm_every: std::env::var("FFX_PLAY_PPM_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            ppm_dir: std::env::var("FFX_PLAY_PPM_DIR").unwrap_or_else(|_| ".".into()),
            title_t: None, fps: None, measurements_value: Default::default(),
            menu_request: false,
            select: Default::default(),
            restart: false,
            shown_once: false,
            trigger: Default::default(),
            passage: Default::default(),
            handheld: std::env::var("FFX_PLAY_QUIT_PAD").is_ok_and(|v| v == "1"),
        }
    }

    /// The player quits. Direct exit: running the game logic to the end may stay blocked (a task
    /// waiting for another), and ending the process while the GPU draws brings some drivers down.
    /// The saves are already on disk (written and synchronised by the memory card at the moment
    /// the game makes them).
    fn sort(&mut self, vbl: u64) -> ! {
        use std::io::Write as _;
        println!("PLAY exit requested vbl={vbl}");
        let _ = std::io::stdout().flush();
        // Whatever the driver does, the program hands the console back within three seconds.
        static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(3));
            // Closed in time, then waiting for the new version of an update: not to be cut.
            if CLOSED.load(std::sync::atomic::Ordering::Relaxed) { return; }
            // SAFETY: immediate end of the process.
            unsafe { dry_output(0) }
        });
        // The engine thread finishes its picture, waits for the GPU and frees its objects.
        self.engine_value = None;
        // Console: give the screen, the sound and the gamepad back to the menu. Elsewhere, the system takes care of it at the end of the process.
        if engine::gles() { self.sdl = None; }
        println!("PLAY clean exit");
        let _ = std::io::stdout().flush();
        if self.restart && !self_update::BY_HAND {
            CLOSED.store(true, std::sync::atomic::Ordering::Relaxed);
            // Hidden and silent until the new version has shown a picture.
            for v in &ps2_rt::iop::native_sound::VOLUMES { v.store(0, std::sync::atomic::Ordering::Relaxed); }
            if let Some(s) = &self.sdl { s.hide(); }
            self_update::restart();
        } else {
            save_states::relaunch();
        }
        // SAFETY: immediate end of the process, without late destructors.
        unsafe { dry_output(0) }
    }

    /// Settings menu. The game waits here, stopped on a finished picture; the engine redraws it at each change.
    /// Returns true if the player quits the game.
    fn menu(&mut self, vbl: u64, speed: &str, news: bool) -> bool {
        let (Some(sdl), Some(engine_value)) = (self.sdl.as_mut(), self.engine_value.as_ref()) else { return false };
        eprintln!("MENU opened at vbl {vbl}{}", if news { " for the news" } else { "" });
        let computer = !self.handheld;
        let mut menu = menu::Menu::new_value(computer, self.pad | BTN_SELECT | BTN_START, engine::front_screen().is_some());
        if news {
            let mut c = settings::choice();
            menu.news = Some(c.seen);
            c.seen = news::CURRENT;
            settings::rule(c);
        }
        let (mut quit_value, mut open_value, mut size_value) = (false, true, [0, 0]);
        // Game picture without the menu, for the thumbnail of a save.
        let mut view_value = None;
        let mut redraw = true;
        let mut update_seen = self_update::state();
        loop {
            // The download shows its progress.
            let update_state = self_update::state();
            redraw |= std::mem::replace(&mut update_seen, update_state) != update_state;
            let mut buttons_value = Vec::new();
            quit_value |= sdl.poll(&mut buttons_value);
            let mut buttons = sdl.read_pad(&buttons_value);
            if let Some([_, _, x, y]) = sdl.read_sticks() {
                if y < 0x40 { buttons |= BTN_TOP } else if y > 0xc0 { buttons |= BTN_BOTTOM }
                if x < 0x40 { buttons |= BTN_LEFT } else if x > 0xc0 { buttons |= BTN_RIGHT }
            }
            if open_value {
                match menu.button_value(buttons) {
                    menu::NextValue::NothingValue => {}
                    menu::NextValue::Redraw => redraw = true,
                    menu::NextValue::FullScreen => { sdl.full_toggle_screen(); redraw = true; }
                    menu::NextValue::Close => { open_value = false; redraw = true; }
                    menu::NextValue::Measurement => {
                        let pump = || unsafe { (sdl.f_pump)() };
                        menu.measurement = ui_text::pick(["En cours…", "Running…", "Läuft…", "In corso…", "En curso…"]).into();
                        let r = engine_value.redraw(vbl, None, size_value, speed, Some(menu.image(false)), &pump).and_then(|_| engine_value.measurement(vbl, &pump));
                        menu.measurement = r.unwrap_or_else(|e| fatal(format!("the graphics engine stopped: {e}")));
                        redraw = true;
                    }
                    menu::NextValue::QuitValue => quit_value = true,
                    menu::NextValue::Install => if self_update::install() { (self.restart, quit_value) = (true, true); } else { redraw = true; },
                    menu::NextValue::Record(k) => { view_value = save_states::request_value(k); self.save_req = view_value.is_some(); open_value = false; redraw = true; }
                    menu::NextValue::Charge(p) => match save_states::choose(&p) {
                        Ok(()) => quit_value = true,
                        Err(e) => { eprintln!("STATES {}: {e}", p.display()); save_states::announce(ui_text::pick(["Chargement impossible", "Could not load", "Laden fehlgeschlagen", "Caricamento fallito", "No se pudo cargar"])); redraw = true; }
                    },
                }
                if buttons_value.contains(&SC_F11) { sdl.full_toggle_screen(); }
                if buttons_value.contains(&SC_ESCAPE) || buttons_value.contains(&SC_F2) { open_value = false; redraw = true; }
            }
            if quit_value { return true; }
            sdl.fit();
            let new_data = sdl.window_size();
            if std::mem::take(&mut redraw) || new_data != size_value {
                size_value = new_data;
                let image = open_value.then(|| menu.image(sdl.in_full_screen()));
                let pump = || unsafe { (sdl.f_pump)() };
                if let Err(e) = engine_value.redraw(vbl, view_value.take(), size_value, speed, image, &pump) { fatal(format!("the graphics engine stopped: {e}")); }
            }
            // No button of the menu must reach the game: it resumes when everything is released.
            if !open_value && buttons == 0 { self.pad = 0; return false; }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }

    /// Trials without a window: plays `buttons_value` in the menu and writes one picture per key (`menu_<n>.ppm`).
    fn trial_menu(&mut self, vbl: u64, buttons_value: &str) {
        let Some(engine_value) = self.engine_value.as_ref() else { return };
        let mut menu = menu::Menu::new_value(!self.handheld, 0, engine::front_screen().is_some());
        let mut view_value = None;
        for (n, t) in std::iter::once('.').chain(buttons_value.chars()).enumerate() {
            while t == 'w' && matches!(self_update::state(), self_update::State::Downloading(_)) { std::thread::sleep(std::time::Duration::from_millis(50)); }
            match menu.button_value(match t { 'H' => BTN_TOP, 'B' => BTN_BOTTOM, 'G' => BTN_LEFT, 'D' => BTN_RIGHT, 'X' => BTN_CROSS, 'O' => BTN_ROUND, 'R' => BTN_R1, 'L' => BTN_L1, _ => 0 }) {
                menu::NextValue::Record(k) => { view_value = save_states::request_value(k); self.save_req = view_value.is_some(); }
                menu::NextValue::Measurement => menu.measurement = engine_value.measurement(vbl, &|| {}).unwrap_or_else(|e| e),
                menu::NextValue::Charge(p) => match save_states::choose(&p) { Ok(()) => { self.sort(vbl); } Err(e) => eprintln!("STATES {}: {e}", p.display()) },
                menu::NextValue::Install if self_update::install() => { self.restart = true; self.sort(vbl) }
                _ => {}
            }
            menu.button_value(0);
            if t == 'N' { menu.news = Some(0); }
            if t == 'C' { for (k, n) in ffx_rewritten::mods::CAPTURES.iter().enumerate() { n.store((k * 7 % 12) as u8, std::sync::atomic::Ordering::Relaxed); } }
            if view_value.is_some() { let _ = engine_value.redraw(vbl, view_value.take(), [0, 0], "", None, &|| {}); }
            // "f": the same picture without the menu.
            let image = (t != 'f').then(|| menu.image(false));
            if let Err(e) = engine_value.redraw(vbl, Some(format!("{}/menu_{n:02}.ppm", self.ppm_dir)), [0, 0], "25 FPS  CPU 40 %  RAM 300 Mo", image, &|| {}) { eprintln!("menu : {e}"); }
        }
    }

    /// Called at each VBlank: inputs, settings, then the picture of the native engine.
    fn on_frame(&mut self, f: Frame<'_>, act: &mut Actions) {
        self.presented += 1;
        self.last_stats = Some(f.stats.clone());
        let mut keys = Vec::new();
        let mut quit = false;
        let mut toggle = false;
        let mut save = false;
        if let Some(sdl) = self.sdl.as_mut() {
            quit = sdl.poll(&mut keys);
            for sc in &keys {
                match *sc {
                    SC_F1 => toggle = true,
                    SC_F5 => save = true,
                    SC_F6 => { save_states::request_value(save_states::new_value()); save = true; }
                    SC_F11 => sdl.full_toggle_screen(),
                    SC_F2 => self.menu_request = true,
                    SC_ESCAPE => quit = true,
                    _ => {}
                }
            }
            self.pad = sdl.read_pad(&keys);
            self.sticks = sdl.read_sticks();
        }
        if trial_select(f.stats.vbl) { self.pad |= BTN_SELECT; }
        let (pad, open) = self.select.turn(self.pad, std::time::Instant::now());
        self.pad = pad;
        self.menu_request |= open;
        // Cross skips the logos, like START.
        let front = if engine::active_value() { engine::front_screen() } else { None };
        // Phones and handhelds show or have the buttons themselves.
        engine::KEYBOARD_ONLY.store(!self.handheld && self.sdl.as_ref().is_some_and(|s| s.gc.is_null()), std::sync::atomic::Ordering::Relaxed);
        if front == Some(engine::Front::Logos) && self.pad & BTN_CROSS != 0 { self.pad = self.pad & !BTN_CROSS | BTN_START; }
        let mods = settings::choice().mods;
        if trial_combination(f.stats.vbl) { self.pad |= mods.buttons_value; }
        self.pad |= trial_shortcut(f.stats.vbl);
        let (pad, fired) = self.trigger.turn(self.pad, &settings::choice(), std::time::Instant::now());
        let done_value = fired == Some(settings::Fired::Speed);
        self.pad = pad;
        // Cross held: the cutscene scrolls. The pause keeps control.
        if trial_pass(f.stats.vbl) { self.pad |= BTN_CROSS; }
        let scene = if engine::game_in_pause() || self.menu_request { settings::Scene::Player } else { engine::scene_in_course() };
        let (pad, pass) = self.passage.turn(self.pad, mods.skip_value, scene, std::time::Instant::now());
        self.pad = pad;
        if ps2_rt::frame_pacing::PASS.swap(pass, std::sync::atomic::Ordering::Relaxed) != pass { eprintln!("MODS vbl {}: scene skip {}", f.stats.vbl, if pass { "on".into() } else { format!("off ({})", engine::reason_stop()) }); }
        if done_value { let (shown, log) = settings::toggle_speed(); eprintln!("MODS vbl {}: {log}", f.stats.vbl); save_states::announce(shown); }
        match fired {
            Some(settings::Fired::Hold) => save_states::announce(ui_text::pick(["Gardez appuyé pour charger", "Hold to load", "Zum Laden halten", "Tieni premuto per caricare", "Mantén pulsado para cargar"])),
            Some(settings::Fired::Action(k)) => {
                let full = self.sdl.as_ref().is_some_and(|s| s.in_full_screen());
                let (next, shown) = menu::Menu::new_value(!self.handheld, 0, engine::front_screen().is_some()).shortcut(k, full);
                eprintln!("SHORTCUT vbl {}: {}", f.stats.vbl, settings::SHORTCUTS[k]);
                if let Some(t) = shown { save_states::announce(t); }
                match next {
                    menu::NextValue::FullScreen => if let Some(sdl) = self.sdl.as_mut() { sdl.full_toggle_screen() },
                    menu::NextValue::Record(k) => { save_states::request_value(k); save = true; }
                    menu::NextValue::Charge(p) => match save_states::choose(&p) {
                        Ok(()) => quit = true,
                        Err(e) => { eprintln!("STATES {}: {e}", p.display()); save_states::announce(ui_text::pick(["Chargement impossible", "Could not load", "Laden fehlgeschlagen", "Caricamento fallito", "No se pudo cargar"])); }
                    },
                    _ => {}
                }
            }
            _ => {}
        }
        if toggle {
            self.show_stats = !self.show_stats;
        }
        if save || save_auto(f.stats.vbl) {
            self.save_req = true;
        }

        let now_value = std::time::Instant::now();
        save_states::suit();
        let vbl = f.stats.vbl;
        let ppm = (self.ppm_every > 0 && vbl % self.ppm_every == 0).then(|| {
            let _ = std::fs::create_dir_all(&self.ppm_dir);
            format!("{}/vbl_{vbl:05}.ppm", self.ppm_dir)
        });
        let sdl = self.sdl.as_ref();
        let size_value = sdl.map_or([0, 0], |s| s.window_size());
        // Speed of the game in the title, once per second (F1: title only).
        if let Some(s) = sdl.filter(|_| toggle || self.title_t.map_or(true, |t| now_value.duration_since(t).as_secs_f64() >= 1.0)) {
            self.title_t = Some(now_value);
            if self.show_stats { s.title(&format!("Final Fantasy X - {:.0} vbl/s ({:.0} %)", f.stats.vbl_per_s, f.stats.speed_pct)); } else { s.title("Final Fantasy X"); }
        }
        let pump = || if let Some(s) = sdl { unsafe { (s.f_pump)() } };
        // Pictures shown per second, then GPU, processor and memory.
        let shown_item = self.engine_value.as_ref().map_or(0, |m| m.images());
        let (t, n, _) = *self.fps.get_or_insert((now_value, shown_item, 0.0));
        let s = now_value.duration_since(t).as_secs_f64();
        if s >= 0.5 {
            self.fps = Some((now_value, shown_item, shown_item.saturating_sub(n) as f64 / s));
            self.measurements_value.refresh();
            if frontend::stats_stdout() { println!("PERF vbl={vbl} fps={:.0} speed={:.0}% gpu={} cpu={:.0}% ram={}MB", self.fps.map_or(0.0, |f| f.2), f.stats.speed_pct, self.measurements_value.gpu.map_or("?".into(), |g| format!("{g}%")), self.measurements_value.cpu, self.measurements_value.ram); }
        }
        let speed = format!("{:.0} FPS  GPU {} %  CPU {:.0} %  RAM {} {}", self.fps.map_or(0.0, |f| f.2), self.measurements_value.gpu.map_or("?".into(), |g| g.to_string()), self.measurements_value.cpu, self.measurements_value.ram, ui_text::megabytes());
        let finished = self.engine_value.as_ref().is_some_and(|m| m.image_finished());
        let sending = self.engine_value
            .get_or_insert_with(|| engine::Thread::start_value(sdl.and_then(|s| engine::display_value(&s.lib, s.win))))
            .image(vbl, ppm, size_value, &speed, &pump);
        if let Err(e) = sending { fatal(format!("the graphics engine stopped: {e}. Update your graphics driver. To report the problem, keep logs (keep_logs=1 in openfayth.ini) and attach the last one.")); }
        if !self.shown_once && self.engine_value.as_ref().is_some_and(|m| m.drawn() > 0) {
            self.shown_once = true;
            self_update::started();
        }
        if let Some(buttons_value) = trial_menu(vbl) { self.trial_menu(vbl, &buttons_value); }
        // The first picture of an updated version: what it brings. Not without a window (trials): nobody would close it.
        let news = finished && self.sdl.is_some() && news::waiting(settings::choice().seen);
        if (self.menu_request || news) && finished {
            self.menu_request = false;
            quit |= self.menu(vbl, &speed, news);
        }

        act.pad = self.pad;
        act.sticks = self.sticks;
        act.show_stats = self.show_stats;
        if f.stats.vbl != VBL_IMAGE_PARTIAL {
            act.save_state = std::mem::take(&mut self.save_req);
        }
        if quit { self.sort(f.stats.vbl); }
        if let Some(max) = self.max_vbl.filter(|_| f.stats.vbl != VBL_IMAGE_PARTIAL) {
            let v0 = *self.vbl0.get_or_insert(f.stats.vbl);
            if f.stats.vbl >= v0.saturating_add(max) {
                self.quit = true;
            }
        }
        act.quit = self.quit;
    }
}

/// Wrapper `Send` of the application state, the only `unsafe` of the binary.
///
/// `App` holds the SDL2 window (raw pointers, not `Send`) and lives in an
/// `Rc<RefCell<_>>`. The runtime's VBlank callback can be called from
/// any host thread of the game in `FFX_SCHED_FIX=3` (`kthread.rs`):
///  - these threads pass a BATON between them, only one executes game code
///    at a time, so two VBlanks cannot overlap;
///  - `ps2_rt::frontend` also holds a `Mutex` around the callback call.
/// The reference count of the `Rc` is therefore never modified by two
/// threads at once (the clone in `main` is created before the first VBlank and
/// destroyed after `frontend::clear_sink`), and the SDL calls do not overlap.
/// The wrapper is there to satisfy the `Send` bound required by
/// `set_sink`, not to allow concurrent access.
struct Handle(Rc<RefCell<App>>);

// SAFETY: see the comment above (mode 3 baton + frontend Mutex).
unsafe impl Send for Handle {}

impl Handle {
    /// Method (and not `a.0.borrow_mut()` in the closure): edition 2021
    /// captures field by field, and `a.0` alone would be a non-`Send` `Rc`; a
    /// method call captures the complete wrapper, which is `Send`.
    fn on_frame(&self, f: Frame<'_>, act: &mut Actions) {
        self.0.borrow_mut().on_frame(f, act);
    }
}

fn main() {
    self_update::startup();
    if let Err(e) = direct_start::prepare() { fatal(e); }
    // FFX_DETERMINISTIC=1 (default off): reproducible test mode, logical VBlanks and not paced on the clock. Set
    // BEFORE the launcher and Ctx::new() (settings read only once).
    if std::env::var("FFX_DETERMINISTIC").map(|v| v == "1").unwrap_or(false) {
        for (k, v) in [("FFX_PACE", "0"), ("FFX_FPS60", "0"), ("FFX_MTGS", "0"), ("FFX_MTVU", "0")] {
            std::env::set_var(k, v);
        }
    }
    eprintln!("OpenFayth {}", env!("CARGO_PKG_VERSION"));
    let command: Vec<String> = if cfg!(target_os = "android") { Vec::new() } else { std::env::args().collect() };
    if let Some(i) = command.iter().position(|a| a == "--extract-language") {
        let code = match command.get(i + 1) {
            Some(iso) => extract_language(iso),
            None => { eprintln!("usage: --extract-language <iso>"); 2 }
        };
        std::process::exit(code);
    }
    if command.iter().any(|a| a == "--display-test") {
        let done = Sdl::load().and_then(|s| {
            unsafe { (s.f_pump)() };
            engine::display_test(engine::display_value(&s.lib, s.win), s.window_size())
        }).and_then(|shown| game_code::load().map(|()| shown));
        match done {
            Ok(shown) => println!("display: {shown}; game code library loaded"),
            Err(e) => { eprintln!("display test: {e}"); std::process::exit(2) }
        }
        return;
    }
    // Home page / launcher: MUST come before the settings loop below and
    // Ctx::new(), which initialise the LazyLock/OnceLock of the runtime. The chosen options
    // are set here; --aide, --sans-lanceur and the test modes
    // (FFX_PLAY_NOSDL, SDL_VIDEODRIVER=offscreen) bypass the interface.
    launcher::start_value();
    // Basic runtime settings (validated recipe): set only if absent, so that
    // ffx-play works without the launcher. They must be set before Ctx::new(), which reads them.
    for (k, v) in [
        ("FFX_VU1", "1"), ("FFX_SCHED_FIX", "2"), ("FFX_PAD_P2S", "1"), ("FFX_FILEIO_NEG", "1"),
        ("FFX_MC_CARD", "1"), ("FFX_SPR_DMA", "1"), ("FFX_SPR_SEP", "1"), ("FFX_EXP_DISPFB", "1"),
        ("FFX_GS_VBL_EVERY", "100000"), ("FFX_GS_DRAW", "0"), ("FFX_PLAY_RENDER", "vk"), ("FFX_VBL_HZ", "50"),
        // Game sound (IOPSOUND.IRX driver read from the player's disc) and sticks.
        ("FFX_IOP_LLE", "1"), ("FFX_AUDIO", "1"), ("FFX_AUDIO_CLOCK", "1"), ("FFX_AUDIO_BUFFER", "1"), ("FFX_PAD_ANALOG", "1"),
    ] {
        if std::env::var_os(k).is_none() {
            std::env::set_var(k, v);
        }
    }
    frontend::set_live(true, false);
    // Argument 1: path of the ELF (SCES_504.91). If it is absent, or if it is not a
    // file (for example a number = budget), the ELF is read directly from the ISO (FFX_ISO).
    let args_game = launcher::arguments_game();
    let arg1 = args_game.first().cloned();
    let elf_from_file = arg1.as_deref().map(|p| std::path::Path::new(p).is_file()).unwrap_or(false);
    if let Ok(iso) = std::env::var("FFX_ISO") { activate_language(&iso); }
    let bytes = if elf_from_file {
        std::fs::read(arg1.as_deref().unwrap()).expect("reading the ELF")
    } else {
        let iso = match std::env::var("FFX_ISO") {
            Ok(v) => v,
            Err(_) => fatal("no disc image: FFX_ISO must give the path of the game's disc image".into()),
        };
        disc_program(&iso).unwrap_or_else(|e| fatal(e))
    };
    // Budget: argument 2 if the ELF is given, otherwise argument 1 if it is numeric.
    let budget_arg = if elf_from_file { args_game.get(1).cloned() } else { arg1.clone() };
    let elf = Elf::parse(&bytes).expect("invalid ELF");

    game_code::load().unwrap_or_else(|e| fatal(e));
    let mut c = Ctx::new();
    engine::pose_ram(&c.ram);
    for s in &elf.sections {
        if s.is_loaded() && !s.data.is_empty() {
            let base = (s.addr as usize) & (ps2_rt::RAM_SIZE - 1);
            let end = base + s.data.len();
            if end <= ps2_rt::RAM_SIZE {
                c.ram[base..end].copy_from_slice(s.data);
            }
        }
    }
    c.set32(29, 0x01ff_0000);
    c.set32(31, 0);
    c.trace = std::env::var_os("FFX_TRACE").is_some();
    c.steps_left = budget_arg.and_then(|s| s.parse().ok()).unwrap_or(u64::MAX / 2);

    if let Ok(iso) = std::env::var("FFX_ISO") {
        match ffx_assets::disc_image::DiscValue::open_data(&iso).map(|d| d.for_the_game()) {
            Ok(f) => {
                c.iso = Some(Rc::new(RefCell::new(f)));
                eprintln!("ISO: {iso}");
                ffx_assets::voices::prepare();
            }
            Err(e) => eprintln!("ISO unreadable ({iso}): {e}"),
        }
    }

    import_saves::at_start();
    live_language::want(settings::choice().language);
    // Android asks from its own home screen; trials without a window never go on the internet.
    if settings::choice().updates && (std::env::var_os("FFX_TEST_UPDATE").is_some() || !cfg!(target_os = "android") && std::env::var_os("FFX_PLAY_MAX_VBL").is_none()) { update::ask(self_update::look); }
    *ps2_rt::frontend::EACH_VBLANK.lock().unwrap() = Some(live_language::tick);
    let entry = match std::env::var("FFX_SNAPSHOT_LOAD") {
        Ok(p) => match c.snapshot_load(&p) {
            Ok(()) => {
                if let Some(iso) = c.iso.clone() { live_language::state_loaded(&mut c, &mut *iso.borrow_mut()); }
                eprintln!("SNAPSHOT-LOAD resumed pc=0x{:08x} vbl={}", c.pc, c.vblank_frames);
                c.pc
            }
            Err(e) => {
                eprintln!("SNAPSHOT-LOAD failed ({p}): {e}");
                std::process::exit(1);
            }
        },
        Err(_) => {
            // Same safety net as at a state resume: a game wait loop that does not hand back control still receives
            // a VBlank, as on the console. Five times a heavy picture (~390,000 blocks); FFX_VBLANK_GUARD=0 turns it off.
            if c.vblank_period == 0 {
                c.vbl_guard = std::env::var("FFX_VBLANK_GUARD").ok().and_then(|v| v.parse().ok()).unwrap_or(2_000_000);
                c.maj_tick_fast();
            }
            live_language::boot(&mut c);
            elf.entry
        }
    };

    let app = Rc::new(RefCell::new(App::new()));
    let a = Handle(app.clone());
    frontend::set_sink(move |f: Frame<'_>, act: &mut Actions| {
        a.on_frame(f, act);
    });

    dispatch::call(&mut c, entry);

    // Detaches the callback before reading the state: the `Rc` now has only one
    // owner, and the window is only destroyed after the final capture.
    frontend::clear_sink();

    // Ending the process while the GPU draws brings some drivers down.
    app.borrow_mut().engine_value = None;

    let app = app.borrow();
    println!(
        "calls={} syscalls={} not implemented={} last=0x{:08x} stop=0x{:08x} budget={} vbl={} frame78b110={}",
        c.calls, c.syscalls, c.unimplemented, c.last_unimplemented, c.pc, c.steps_left, c.vblank_frames, c.rw(0x0078_b110)
    );
    println!("PLAY images={}", app.presented);
    if let Some(s) = app.last_stats.clone() {
        println!(
            "PLAY latest stats vbl={} fps={:.2} vbl/s={:.2} speed={:.1}% frame78b110={} prims/f={} game={:.2}ms vbl={:.2}ms front={:.2}ms gamelog={:?}",
            s.vbl, s.fps_host, s.vbl_per_s, s.speed_pct, s.frame_78b110, s.prims_frame, s.game_ms, s.vbl_ms, s.front_ms, s.gamelog
        );
    }
    ps2_rt::prof::report_value("FIN", c.vblank_frames);

    // Exit WITHOUT SDL teardown. Measured: with `SDL_Quit` + destruction of the
    // window, the process ends with an `abort` (glibc "malloc(): invalid
    // size (unsorted)", code 134) AFTER having written the PNG and the stats; the
    // `offscreen` and `dummy` drivers of SDL 2.30 both reproduce it, and never in
    // `FFX_PLAY_NOSDL` mode. As all the useful state is already on
    // disk, we exit via `_exit`: neither the `Drop` of `Sdl`, nor `SDL_Quit`, nor
    // `dlclose`. The kernel frees the memory, the window and the library.
    // (On Windows and handhelds the same choice avoids the exit crashes observed
    // with some drivers; SDL's clean exit brings nothing here.)
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    unsafe { dry_output(0) }
}

/// libc `_exit` (no `atexit`, hence no late SDL destructors).
extern "C" {
    #[link_name = "_exit"]
    fn dry_output(code: i32) -> !;
}
