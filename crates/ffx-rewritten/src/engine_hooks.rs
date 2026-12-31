//! Native engine (`FFX_ENGINE=1`): game functions that only served to build drawing packets for the GS.
//! The engine draws from the game state; these functions therefore hand control back without doing anything.
//! Those of the menus and of the battle interface record their arguments ([`calls_image`]).
//! Names and addresses: PAL decompilation (ref/ffxdecomp/config/funcs.txt). `FFX_REWRITTEN_WITHOUT=<address>` restores one.
use ffx_engine::{help_pages, map::Image, battle_lines, effects::{self, Sprite}, mdc::{self, TrackingMdc}, weather, module_drawings, module_flashes, compose, ripples, refraction, spells::{self, CallSpell}};
use crate::{regs::{call, return_value, return_value_value, A0, A1, SP, V0}, Rewritten};
use ps2_rt::Ctx;
use std::sync::Mutex;

const MATRICES_SCENERY: u32 = 0x0017_5c08;
/// Some snapshots lost the handler for disk and sound replies (`_sceSifCmdIntrHdlr`,
/// set by `sceSifInitCmd`): without it, no file loads any more.
fn repair_resume(c: &mut Ctx) {
    const ANSWERS: usize = 5; // SIF0 DMA channel
    if c.dmac_handlers[ANSWERS].is_none() {
        c.dmac_handlers[ANSWERS] = Some((0x2faab0, 0x20));
        c.dmac_enabled_mask |= 1 << ANSWERS;
        eprintln!("RESUME: disc and sound reply handler reinstalled");
    }
}

/// `TkSignalSemaBGThread`: wakes the background thread, which then runs the registered function (decompression of the
/// file read). It is run here directly: same work, without depending on the thread, which is absent after a resume.
fn background_work(c: &mut Ctx) {
    let f = c.lw(0x0078ac60); // g_TkBgThreadFuncs[0]
    if f != 0 { call(c, f); }
    return_value(c);
}

/// Tests only, with `FFX_TEST_BATTLE`: `FFX_TEST_AEONS=1` gives all the chimeras and fills the trance gauges.
fn give_aeons(c: &mut Ctx) {
    const MS_DEBUG_FULL_SUMMON: u32 = 0x1bcc50;
    const RECORDS: u32 = 0x31ea9c; // g_SavePartySlots, 18 records of 0x94 bytes
    if std::env::var("FFX_TEST_AEONS").as_deref() != Ok("1") { return; }
    call(c, MS_DEBUG_FULL_SUMMON);
    for i in 0..18 {
        let a = RECORDS + i * 0x94 + 0x38; // mode, gauge, maximum gauge, levels
        let v = c.lw(a);
        c.ww(a, v & !0xff00 | (v >> 8 & 0xff00));
    }
    eprintln!("TEST-AEONS");
}

/// Tests only, with `FFX_TEST_BATTLE`: `FFX_TEST_PARTY=a,b,c` makes these three fight (0 Tidus, 1 Yuna, 2 Auron, 3 Kimahri,
/// 4 Wakka, 5 Lulu, 6 Rikku), with every command learnt.
fn choose_party(c: &mut Ctx) {
    const MS_DEBUG_FULL_MEMBER: u32 = 0x1bcba8;
    const MS_DEBUG_FULL_COMMAND: u32 = 0x1bcc90;
    const MS_SET_SAVE_PARTY_MEMBER: u32 = 0x1be2f0;
    let Ok(v) = std::env::var("FFX_TEST_PARTY") else { return };
    let party: Vec<u32> = v.split(',').filter_map(|n| n.parse().ok()).collect();
    if party.len() != 3 { return; }
    call(c, MS_DEBUG_FULL_MEMBER);
    call(c, MS_DEBUG_FULL_COMMAND);
    for (k, &n) in party.iter().enumerate() { c.set32(A0 + k, n); }
    call(c, MS_SET_SAVE_PARTY_MEMBER);
    eprintln!("TEST-PARTY {party:?}");
}

/// Tests only: `FFX_TEST_BATTLE=<vbl>:<zone>:<scene>` requests a battle as the game's scripts do.
fn launch_battle(c: &mut Ctx) {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, OnceLock};
    const MS_BATTLE_LABEL_EXE: u32 = 0x1ae9b8;
    static REQUEST: OnceLock<Option<[u64; 3]>> = OnceLock::new();
    static DONE: AtomicBool = AtomicBool::new(false);
    let read_back = REQUEST.get_or_init(|| {
        let v: Vec<u64> = std::env::var("FFX_TEST_BATTLE").ok()?.split(':').map_while(|n| n.parse().ok()).collect();
        v.try_into().ok()
    });
    let Some([vbl, zone, scene]) = *read_back else { return };
    if (c.vblank_frames as u64) < vbl || DONE.swap(true, Relaxed) { return; }
    give_aeons(c);
    choose_party(c);
    c.set32(A0, (zone << 16 | scene) as u32);
    c.set32(A1, 0);
    c.set32(A1 + 1, 0);
    call(c, MS_BATTLE_LABEL_EXE);
    eprintln!("TRIAL-BATTLE zone={zone} scene={scene} accepted={}", c.u32(crate::regs::V0));
}

/// Tests only: `FFX_TEST_PLACES=<vbl>:<duration>:<event>,<event>...` visits places one after the other.
fn visit_places(c: &mut Ctx) {
    const ATEL_SET_EVENT_JUMP2: u32 = 0x0013a070;
    use std::sync::{atomic::{AtomicUsize, Ordering::Relaxed}, OnceLock};
    static REQUEST: OnceLock<Option<(u64, u64, Vec<u32>)>> = OnceLock::new();
    static RANK: AtomicUsize = AtomicUsize::new(0);
    let read_back = REQUEST.get_or_init(|| {
        let v = std::env::var("FFX_TEST_PLACES").ok()?;
        let mut m = v.splitn(3, ':');
        Some((m.next()?.parse().ok()?, m.next()?.parse().ok()?, m.next()?.split(',').filter_map(|n| n.parse().ok()).collect()))
    });
    let Some((start_data, duration, places)) = read_back else { return };
    let rank = RANK.load(Relaxed);
    if rank >= places.len() || (c.vblank_frames as u64) < start_data + duration * rank as u64 { return; }
    RANK.store(rank + 1, Relaxed);
    c.set32(A0, places[rank]);
    c.set32(A0 + 1, 0);
    c.set32(A0 + 2, 0);
    call(c, ATEL_SET_EVENT_JUMP2);
    eprintln!("TRIAL-PLACE {} vbl={}", places[rank], c.vblank_frames);
}

/// `MsEffectFileNumber(effect, part)`: file of the module of a battle effect.
/// Tests only: `FFX_TEST_SPELLS=a,b,c` replaces the requested effects, one after the other,
/// starting from the forced battle (`FFX_TEST_BATTLE=vbl:...`): the maps also request effects, outside battle.
fn effect_file(c: &mut Ctx) {
    use std::sync::{atomic::{AtomicUsize, Ordering::Relaxed}, OnceLock};
    const FILES: u32 = 0x00317370; // g_BtlEffectFiles
    static TRIAL: OnceLock<Vec<i32>> = OnceLock::new();
    static RANK: AtomicUsize = AtomicUsize::new(0);
    let trial = TRIAL.get_or_init(|| std::env::var("FFX_TEST_SPELLS").map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect()).unwrap_or_default());
    let (mut effect, part) = (c.u32(A0) as i32, c.u32(A0 + 1) as i32 + 1);
    static START_VALUE: OnceLock<u64> = OnceLock::new();
    let battle_start = *START_VALUE.get_or_init(|| std::env::var("FFX_TEST_BATTLE").ok().and_then(|v| v.split(':').next()?.parse().ok()).unwrap_or(0));
    if part == 0 && !trial.is_empty() && c.vblank_frames as u64 >= battle_start {
        let request_value = effect;
        effect = trial[RANK.fetch_add(1, Relaxed).min(trial.len() - 1)];
        eprintln!("TRIAL-SPELL {effect} instead of {request_value} vbl={}", c.vblank_frames);
    }
    let mut file_value = -1;
    if effect < 0x400 {
        let table = c.lw(FILES).wrapping_add(2 * effect as u32);
        let read_data = |c: &mut Ctx, a: u32| (c.lw(a & !3) >> (8 * (a & 2)) & 0xffff) as i32;
        let (start_data, end_value) = (read_data(c, table), read_data(c, table + 2));
        if part < end_value - start_data { file_value = start_data + part; }
    }
    return_value_value(c, file_value as u32)
}

/// Tests only: `FFX_TEST_SPHERE_GRID=<vbl>[:<menu>]` opens the sphere grid (or another menu: 16 = save) as soon as
/// the main menu is active.
fn open_sphere_grid(c: &mut Ctx) {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, OnceLock};
    const MENUS_ACTIVE: u32 = 0x69a86c; // g_TkMenuMainActiveMask
    static REQUEST: OnceLock<Option<(u64, u32)>> = OnceLock::new();
    static DONE: AtomicBool = AtomicBool::new(false);
    let read_back = REQUEST.get_or_init(|| {
        let v = std::env::var("FFX_TEST_SPHERE_GRID").ok()?;
        let (vbl, menu) = v.split_once(':').unwrap_or((&v, "19"));
        Some((vbl.parse().ok()?, menu.parse().ok()?))
    });
    let Some((vbl, menu)) = *read_back else { return };
    if (c.vblank_frames as u64) < vbl || c.lw(MENUS_ACTIVE) & 2 == 0 || DONE.swap(true, Relaxed) { return; }
    c.set32(A0, menu);
    c.set32(A0 + 1, 0);
    call(c, 0x243dc0); // TkMenuMainActiveMenu(menu, 0)
    c.set32(A0, 1);
    call(c, 0x243cb8); // TkMenuMainSleepMenu(1)
    eprintln!("TRIAL-MENU {menu} opened");
}

/// `MovieViewer_IntraDecode` / `MovieViewer_PredictedDecode`: the engine decodes the picture itself, but these functions
/// also advanced the read pointer (g_MovieStrWork + 0x5059C) just after the picture, onto the sound block then the
/// camera block. Without this advance, no movie has sound.
fn skip_image_film(c: &mut Ctx) {
    const G_MOVIE_STR_WORK: u32 = 0x30ddf0;
    const IN_HEAD: u32 = 16;
    let pointer = c.lw(G_MOVIE_STR_WORK).wrapping_add(0x5059c);
    let image = c.lw(pointer);
    let size_value = c.lw(image);
    c.ww(pointer, image.wrapping_add(IN_HEAD).wrapping_add(size_value));
    return_value_value(c, 0)
}

const ATEL_STREAM_SEEK: u32 = 0x002d_72f8;
const AUDIO_DMA: u32 = 0x0015_a8b0;

/// `Atel_StreamSeek(&sector, &count, &mode, line, position)`: sector where to read a line. Japanese voices
/// requested: that of the same line in the voice file, with its own length; otherwise, the English one.
fn find_line_spoken(c: &mut Ctx) {
    const COUNT: u32 = 0x0078_ba20; // g_SndStreamDVDSectorCount
    // Without an address or returning the sector, the game's script only moves the read head of the real disc.
    let (read, number_value) = (c.u32(A0) != 0, c.u32(A0 + 3) >> 12);
    original(c, ATEL_STREAM_SEEK);
    if !read { return; }
    let journal = std::env::var_os("FFX_VOICE_LOG").is_some();
    if journal { eprintln!("VOICE line {number_value} vbl {} sector {} ({} sectors), japanese {:?}", c.vblank_frames, c.u32(V0), c.lw(COUNT), ffx_assets::voices::line_spoken_chosen(number_value)); }
    if let Some((sector_value, count_data)) = ffx_assets::voices::line_spoken_chosen(number_value) {
        c.ww(COUNT, count_data);
        c.set32(V0, sector_value);
    }
}

/// `audioDma(samples, Dolby track, movie)`: sound of a movie ready to play, in blocks of 256 samples left then
/// right. Japanese voices requested: the same passage of the Japanese movie takes its place.
fn sound_film(c: &mut Ctx) {
    use ffx_assets::voices::{film_key, film_chosen, BLOCK, JAPANESE};
    static INPUTS: std::sync::OnceLock<Vec<ffx_assets::iso::Input>> = std::sync::OnceLock::new();
    let (sound, film) = (c.u32(A0) & 0x1fff_ffff, c.u32(A0 + 2));
    if JAPANESE.load(std::sync::atomic::Ordering::Relaxed) {
        let inputs = INPUTS.get_or_init(|| std::env::var("FFX_ISO").ok().and_then(|p| ffx_assets::iso::Iso::open_data(p.as_ref()).ok()).map(|i| i.inputs).unwrap_or_default());
        let [sector_value, image, count_item, bytes_value] = [0x506e4, 0x50528, 0x50720, 0x50758].map(|o| c.lw(film.wrapping_add(o)));
        let mut pcm = vec![0i16; bytes_value.min(0x7800) as usize / 2];
        // One packet every four pictures, with one packet of lead taken at the start. The game's count is only used there: it is
        // late in a save made while packets had been skipped.
        let rank = if image >= 8 { image / 4 + 1 } else { count_item };
        let first_value = rank as usize * (pcm.len() / BLOCK);
        if film_key(inputs, sector_value).is_some_and(|key_value| film_chosen(key_value, first_value, &mut pcm)) {
            if let Some(m) = c.ram.get_mut(sound as usize..sound as usize + 2 * pcm.len()) { for (o, e) in m.chunks_exact_mut(2).zip(&pcm) { o.copy_from_slice(&e.to_le_bytes()); } }
        }
    }
    original(c, AUDIO_DMA);
}

/// Tests only: `FFX_TEST_VIDEO=vbl:identifier:flags` starts a cutscene.
fn launch_video(c: &mut Ctx) {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, OnceLock};
    const MOVIE_START_BY_ID: u32 = 0x1596c8;
    static REQUEST: OnceLock<Option<[u64; 3]>> = OnceLock::new();
    static DONE: AtomicBool = AtomicBool::new(false);
    let read_back = REQUEST.get_or_init(|| {
        let v: Vec<u64> = std::env::var("FFX_TEST_VIDEO").ok()?.split(':').map_while(|n| n.parse().ok()).collect();
        v.try_into().ok()
    });
    let Some([vbl, id, flags_value]) = *read_back else { return };
    if (c.vblank_frames as u64) < vbl { return; }
    if DONE.swap(true, Relaxed) {
        // The cutscene is ready (0x200) but held back (0x100): it is the game's script that normally releases it.
        const MOVIE_RELEASE_START_HOLD: u32 = 0x159c88;
        let record = c.lw(0x58fe54);
        if c.lw(0x30d410) == 1 && record != 0 && c.lw(record + 0x505c0) & 0x300 == 0x300 { call(c, MOVIE_RELEASE_START_HOLD); }
        under_title_trial(c);
        return;
    }
    c.set32(A0, id as u32);
    c.set32(A0 + 1, flags_value as u32);
    call(c, MOVIE_START_BY_ID);
    let record = c.lw(0x58fe54);
    let word_value = |o: u32| c.lw(record + o);
    eprintln!("TRIAL-VIDEO id={id} mode={} entry={record:x} stream=sector {} size {} index=sector {} size {} flags={:x} input={:x} source={:x}/{:x}", c.lw(0x30d410), word_value(0x506e4), word_value(0x506e8), word_value(0x506ec), word_value(0x506f0), word_value(0x505c0), c.lw(0x30d438 + 2 * (id as u32 & !1)), word_value(0x5075c), word_value(0x50764));
}

/// Tests only, with `FFX_TEST_VIDEO`: the message opened before the cutscene is placed in the subtitle strip
/// (512x128); then it is the game that draws it through its video path (TODrawMovieMessage).
fn under_title_trial(c: &mut Ctx) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    const ACTIVE: u32 = 0x3238c8; // g_TOMovieMessageEnable
    const WINDOWS: u32 = 0x668740; // g_TOMsgWindows
    static DONE: AtomicBool = AtomicBool::new(false);
    if c.lw(ACTIVE) & 0xff == 0 || DONE.swap(true, Relaxed) { return; }
    let window = c.lw(WINDOWS);
    let (open_value, corner) = (c.lw(window) & 0xffff, c.lw(window + 0x40));
    let y = (corner >> 16) as i16;
    eprintln!("TRIAL-VIDEO message open={open_value} x={} y={y} words={}", corner as u16 as i16, c.lw(window + 0x90));
    if y >= 288 { c.ww(window + 0x40, corner & 0xffff | (y as u32 - 288) << 16); }
}

/// Tests only (`FFX_IMPORT_STATE=1`): the states imported from PCSX2 do not have the game's threads woken at each
/// VBL. Their work is run here, once per elapsed VBL: controller read, then the game clock and history
/// of the buttons.
fn replace_threads_vbl(c: &mut Ctx) {
    use std::sync::{atomic::{AtomicU64, Ordering::Relaxed}, OnceLock};
    const READ_PAD: u32 = 0x2d3868; // TkUpdateScanControler
    const CLOCK: u32 = 0x11ad90; // Sg_SyncVCallback
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    if !*ACTIVE.get_or_init(|| std::env::var_os("FFX_IMPORT_STATE").is_some()) { return; }
    let before_value = LAST.load(Relaxed);
    // The VBL wait (`TkSyncV`) hands control back at once without these threads: a picture lasts at least one VBL.
    if c.vblank_frames as u64 == before_value { c.fire_vblank(); }
    let vbl = c.vblank_frames as u64;
    LAST.store(vbl, Relaxed);
    if before_value == 0 { return; }
    c.ww(0x78b124, 1); // g_TkSoundSyncVFlag: the game loop then re-reads the state of the voices (end of a battle cry)
    call(c, READ_PAD);
    for _ in 0..(vbl - before_value).min(4) { call(c, CLOCK); }
}

fn nothing(c: &mut Ctx) { return_value(c) }

/// `sceGsExecStoreImage(request, destination)`: read-back of the video memory to the processor. There is none any more:
/// the wait for the GS would never complete (1.5 s lost per call). A depth reading (lens halos: is the point
/// hidden?) returns zero, so visible; otherwise the destination keeps its content.
fn reread_video(c: &mut Ctx) {
    let (request, destination) = (c.u32(A0), c.u32(A0 + 1));
    if (c.lw(request + 0x20) >> 24) & 0x3f == 0x31 {
        let bytes_value = (c.lw(request + 0x40) & 0xfff) * (c.lw(request + 0x44) & 0xfff) * 3;
        for i in 0..bytes_value.min(0x3000) / 4 { c.ww(destination + 4 * i, 0); }
    }
    crate::regs::return_value_value(c, 0);
}

/// `yiRender_draw(jobs, pass)`: the first pass also computes the matrices of the map, which the engine reads.
fn drawing_scenery(c: &mut Ctx) {
    // Fog coefficients of the current map: the game only recomputes them when drawing the scenery.
    const PARAMETERS_MIST: u32 = 0x001753d8; // yiRender_setfogparam
    let works = c.u32(A0);
    if c.u32(A1) == 0 { call(c, MATRICES_SCENERY); }
    c.set32(A0, works);
    call(c, PARAMETERS_MIST);
    return_value(c);
}

/// `Apply_Envelope(actor)`: the GPU deforms the characters; only the vertices read by the cloth simulation are computed.
fn envelope(c: &mut Ctx) {
    use std::cell::RefCell;
    thread_local!(static CACHE: RefCell<ffx_engine::characters::EnvelopeCloth> = Default::default());
    let actor = c.u32(A0);
    ffx_engine::characters::note_envelope(&mut c.ram, actor);
    CACHE.with(|k| ffx_engine::characters::envelope_cloth(&mut c.ram, actor, &mut k.borrow_mut()));
    return_value(c);
}

/// A drawing requested by the menus: function (PAL address), registers a0..a7, 9th argument (stack), and copy of the
/// structures pointed to by a0 and a1 when they live on the game's stack. Engine type: nothing to convert.
pub use ffx_engine::menus::CallMenu as Call2;

/// Drawings of the finished picture and of the picture in progress.
static CALLS: Mutex<[Vec<Call2>; 2]> = Mutex::new([Vec::new(), Vec::new()]);
/// [last picture, picture in progress]: number of drawings noted before the screen filters, and photo request.
static FILTERS: Mutex<[(Option<usize>, bool); 2]> = Mutex::new([(None, false); 2]);

/// Screen filters of the last picture: number of 2D drawings that the fades cover (`None`: the game did not
/// apply its filters) and true if the game freezes the picture for a chained fade.
pub fn filters_image() -> (Option<usize>, bool) { FILTERS.lock().unwrap()[0] }

/// [last picture, picture in progress]: number of 2D drawings noted before the sphere grid board or Wakka's reels.
static PLATEAU: Mutex<[Option<usize>; 2]> = Mutex::new([None; 2]);

/// 2D drawings that the sphere grid board covers (the black background of the screen); `None`: no board.
pub fn plateau_image() -> Option<usize> { PLATEAU.lock().unwrap()[0] }

/// `AbmapDrawGridCells`, first drawing of the board.
fn plateau(c: &mut Ctx) {
    PLATEAU.lock().unwrap()[1] = Some(CALLS.lock().unwrap()[1].len());
    return_value(c);
}

/// [last picture, picture in progress]: 2D drawings noted between `TODrawMessageWindow` and `TODrawBtlWindow`.
static MESSAGES: Mutex<[std::ops::Range<usize>; 2]> = Mutex::new([0..0, 0..0]);
const WINDOWS_MESSAGE: u32 = 0x0020_aa48;
const WINDOWS_BATTLE: u32 = 0x0021_4ad8;
/// 2D drawings of the message windows (subtitles, dialogues): they never follow the edges of a wide picture.
pub fn messages_image() -> std::ops::Range<usize> { MESSAGES.lock().unwrap()[0].clone() }
fn windows_message(c: &mut Ctx) {
    let n = CALLS.lock().unwrap()[1].len();
    MESSAGES.lock().unwrap()[1] = n..usize::MAX;
    original(c, WINDOWS_MESSAGE);
}
fn windows_battle(c: &mut Ctx) {
    let n = CALLS.lock().unwrap()[1].len();
    let mut messages = MESSAGES.lock().unwrap();
    if messages[1].end == usize::MAX { messages[1].end = n; }
    drop(messages);
    original(c, WINDOWS_BATTLE);
}

/// `sg_AccSetCurrent`, just after `Sg_DrawFilter`: copies the picture into the photo of the chained fade if requested.
/// The engine takes one instead; the message windows, drawn afterwards, escape the fades.
fn photo(c: &mut Ctx) {
    const REQUEST: u32 = 0x307eac; // g_SgAccCurrentRequest
    let requested = c.lw(REQUEST) != 0;
    if requested { c.ww(REQUEST, 0); }
    FILTERS.lock().unwrap()[1] = (Some(CALLS.lock().unwrap()[1].len()), requested);
    return_value(c);
}

/// [last picture, picture in progress]: shapes and meshes drawn by the spell and battle effect modules.
static SORTS: Mutex<[Vec<CallSpell>; 2]> = Mutex::new([Vec::new(), Vec::new()]);
/// Particle drawings of the sphere grid (activation of a node, warp...), apart: they have their own textures and layer.
static SPHERE_GRID: Mutex<[Vec<CallSpell>; 2]> = Mutex::new([Vec::new(), Vec::new()]);

/// Scenery particles reset to the start or removed after their last drawing, at the last pass of `pppFpLoop`, and
/// picture number of that pass. Follows the memory and not `image_end`: the picture is read back after this pass.
static LAST_VALUE: Mutex<(u64, Vec<effects::Last>)> = Mutex::new((0, Vec::new()));
pub fn with_last<R>(f: impl FnOnce(&[effects::Last]) -> R) -> R {
    let d = LAST_VALUE.lock().unwrap();
    // Loop stopped (change of place): these drawings no longer match anything.
    f(if images_count() <= d.0 + 1 { &d.1 } else { &[] })
}
/// Refractions of the scenery particles, at the last pass of `pppFpLoop`.
static REFRACTIONS: Mutex<Vec<Sprite>> = Mutex::new(Vec::new());
pub fn refractions_map() -> Vec<Sprite> { if with_last_valid() { REFRACTIONS.lock().unwrap().clone() } else { Vec::new() } }
fn with_last_valid() -> bool { images_count() <= LAST_VALUE.lock().unwrap().0 + 1 }
/// `pppFpLoop`: advances and draws all the scenery particles, once per picture.
const PPP_FP_LOOP: u32 = 0x0026_9408;
fn loop_particles(c: &mut Ctx) {
    { let mut d = LAST_VALUE.lock().unwrap(); d.0 = images_count(); d.1.clear(); }
    REFRACTIONS.lock().unwrap().clear();
    original(c, PPP_FP_LOOP)
}
const PPP_POBJECT_CON2: u32 = 0x0026_71c0;
const PPP_DELETE_POBJECT: u32 = 0x0026_7440;
fn last_drawing(c: &mut Ctx, function: u32) {
    if let Some(d) = effects::last_drawing(&c.ram, c.u32(A0), c.u32(31), function == PPP_DELETE_POBJECT) { LAST_VALUE.lock().unwrap().1.push(d); }
    original(c, function)
}

/// Raindrops: [last picture, picture in progress].
static WEATHER: Mutex<[Vec<Sprite>; 2]> = Mutex::new([Vec::new(), Vec::new()]);
/// Lens halos, same, and sources measured in the picture in progress (per lens).
static HALOS: Mutex<([Vec<weather::Halo>; 2], Vec<(u32, weather::Source)>)> = Mutex::new(([Vec::new(), Vec::new()], Vec::new()));

/// Rain of the last finished picture (textures of the map effects).
pub fn weather_image() -> Vec<Sprite> {
    static VU: std::sync::Once = std::sync::Once::new();
    let s = WEATHER.lock().unwrap()[0].clone();
    if !s.is_empty() { VU.call_once(|| eprintln!("ENGINE rain: {} drops (first frame)", s.len())); }
    s
}

/// Halos of the last finished picture (same textures), to be drawn by `meteo::HalosLayer`.
pub fn halos_image() -> Vec<weather::Halo> {
    static VU: std::sync::Once = std::sync::Once::new();
    let s = HALOS.lock().unwrap().0[0].clone();
    if !s.is_empty() { VU.call_once(|| eprintln!("ENGINE halos: {} quads, {} measured (first frame)", s.len(), s.iter().filter(|h| h.source.is_some()).count())); }
    s
}

/// `pppKeLnsLpTOtDraw(lens, ...)`: replaced, it read back the depth; the measurement goes to the GPU.
fn measurement_halo(c: &mut Ctx) {
    let lens = c.u32(A0);
    // Two accesses to the game (read and write): the write is applied afterwards.
    let mut off_value = None;
    let source = weather::measurement(lens, |a| c.lw(a), |a, v| off_value = Some((a, v)));
    if let Some((a, v)) = off_value { c.ww(a, v); }
    let mut halos = HALOS.lock().unwrap();
    halos.1.retain(|s| s.0 != lens);
    if let Some(s) = source { halos.1.push((lens, s)); }
    drop(halos);
    return_value(c);
}

/// Shape of the map ignored by the spells and coming from KeLnsShpPlay_Draw.
fn halo(c: &mut Ctx) {
    let lens = weather::lens(c.u32(SP), c.u32(17), |a| c.lw(a));
    let mut halos = HALOS.lock().unwrap();
    let source = halos.1.iter().find(|s| s.0 == lens).map(|s| s.1);
    weather::halo(&c.ram, c.u32(A0), c.u32(A0 + 1), |a| c.lw(a), source, &mut halos.0[1]);
}

/// `pppDrawRainLines`: replaced, it only emitted the raindrop packet.
fn rain(c: &mut Ctx) {
    weather::rain(&c.ram, c.u32(A0), c.u32(A0 + 1), c.u32(A0 + 2), &mut WEATHER.lock().unwrap()[1]);
    return_value(c);
}

/// Spell drawings of the last finished picture.
pub fn with_sphere_grid<R>(f: impl FnOnce(&[CallSpell]) -> R) -> R { f(&SPHERE_GRID.lock().unwrap()[0]) }
pub fn sorts_image() -> Vec<CallSpell> { SORTS.lock().unwrap()[0].clone() }

/// The same, ready without copy. `f` must not call `sorts_image` again.
pub fn with_spells<R>(f: impl FnOnce(&[CallSpell]) -> R) -> R { f(&SORTS.lock().unwrap()[0]) }

/// Copies of characters drawn by the spells: [last picture, picture in progress], textures to send, tracking.
#[derive(Default)]
struct Copies { images: [Vec<Sprite>; 2], modules: [Vec<Sprite>; 2], /** Overlays on the 2D drawings already noted. */ rolls: [Vec<Sprite>; 2], /** Screen photo requested; true: that of the picture already displayed. */ photo: [Option<bool>; 2], /** Blurs placed after all the spells. */ blurs: [Vec<Sprite>; 2], textures: Vec<(u64, Image)>, tracking: TrackingMdc }
static COPIES: Mutex<Option<Copies>> = Mutex::new(None);

/// Copies of characters of the last finished picture, and their textures not yet taken.
pub fn copies_image() -> (Vec<Sprite>, Vec<(u64, Image)>) {
    COPIES.lock().unwrap().as_mut().map(|k| (k.images[0].clone(), std::mem::take(&mut k.textures))).unwrap_or_default()
}

/// Faces drawn by the modules' own code, in the last finished picture (before all the others).
pub fn modules_image() -> Vec<Sprite> { COPIES.lock().unwrap().as_ref().map(|k| k.modules[0].clone()).unwrap_or_default() }

/// Wakka's reels of the last finished picture, to be drawn just after the first `plateau_image` 2D drawings.
pub fn rolls_image() -> Vec<Sprite> { COPIES.lock().unwrap().as_ref().map(|k| k.rolls[0].clone()).unwrap_or_default() }

/// Module functions already examined: address -> (witness words of the code, recognized drawing).
type Examined = std::collections::HashMap<u32, ([u32; 4], Option<module_drawings::Drawing>)>;

/// Call of a module function (interpreter of the modules). Returns true if the engine draws it in place of the game.
pub fn function_module(c: &mut Ctx, address_value: u32) -> bool {
    thread_local! { static EXAMINED: std::cell::RefCell<Examined> = Default::default(); }
    let witnesses = [0u32, 0x3c, 0x7c, 0xbc].map(|o| c.lw(address_value + o));
    let drawing = EXAMINED.with(|e| {
        let mut e = e.borrow_mut();
        match e.get(&address_value) {
            Some((t, d)) if *t == witnesses => *d,
            _ => { let d = module_drawings::recognize(&c.ram, address_value); e.insert(address_value, (witnesses, d)); d }
        }
    });
    let Some(drawing) = drawing else { return false };
    if drawing == module_drawings::Drawing::Glows {
        SORTS.lock().unwrap()[1].push(module_flashes::note(c.u32(A0)));
        return false;
    }
    let stack = c.u32(SP);
    let call = module_drawings::Call { address_value, r: std::array::from_fn(|i| c.u32(A0 + i)), stack: std::array::from_fn(|i| c.lw(stack + 4 * i as u32)), f: std::array::from_fn(|i| c.f(12 + i)), r64: std::array::from_fn(|i| c.u64(A0 + i)) };
    if drawing == module_drawings::Drawing::MistTrail {
        SORTS.lock().unwrap()[1].extend(ffx_engine::ripples::mist_trail(&call, &c.ram));
        return false;
    }
    let mut copies = COPIES.lock().unwrap();
    let k = copies.get_or_insert_with(Default::default);
    let batch_value = module_drawings::note(drawing, &call, &mut c.ram, &mut k.tracking);
    if drawing.on_window() {
        k.rolls[1].extend(batch_value.sprites);
        PLATEAU.lock().unwrap()[1] = Some(CALLS.lock().unwrap()[1].len());
    } else if drawing.per_over() { k.images[1].extend(batch_value.sprites) } else { k.modules[1].extend(batch_value.sprites) }
    if drawing.capture() { k.photo[1] = Some(true); }
    k.textures.extend(batch_value.textures);
    drawing.skippable()
}

/// The module changed: its textures will be sent again.
pub fn forget_textures_copies() { if let Some(k) = COPIES.lock().unwrap().as_mut() { k.tracking.forget_textures(); } }

fn copy_model(c: &mut Ctx, function: u32) {
    let r = |i: usize| c.u32(i);
    let a = mdc::Arguments { a0: r(4), a1: r(5), a2: r(6), a3: r(7), t0: r(8), t1: r(9), t2: r(10), f12: c.f(12) };
    let mut copies = COPIES.lock().unwrap();
    let k = copies.get_or_insert_with(Default::default);
    let (batch_value, end_list) = mdc::note(function, &a, &mut c.ram, &mut k.tracking);
    k.images[1].extend(batch_value.sprites);
    k.textures.extend(batch_value.textures);
    drop(copies);
    return_value_value(c, end_list)
}

/// `KeMdl_MkTkClut`: the palette is applied by the GPU, the game has no need to compute it.
fn palette_gradient(c: &mut Ctx) {
    let a = spells::note_palette(c.u32(A0), c.u32(A0 + 1), c.u32(A0 + 2), c.f(12), |a| c.lw(a));
    SORTS.lock().unwrap()[1].push(a);
    return_value(c);
}

fn drawing_spell(c: &mut Ctx, function: u32) {
    let map_value = spells::map_drawing(c.u32(31)) && refraction::is_map(&c.ram);
    // Spells and effects of a monster (a boss's glows): their resources may be in the heap, outside the modules.
    let sphere_grid = spells::particle_drawing(c.u32(31)) && spells::of_sphere_grid(|a| c.lw(a)) && ffx_engine::sphere_grid::open_value(&c.ram);
    let effect = sphere_grid || spells::effect_drawing(c.u32(31))
        || !map_value && spells::particle_drawing(c.u32(31)) && !refraction::is_map(&c.ram) && !spells::of_sphere_grid(|a| c.lw(a));
    let (call, end_list) = spells::note_de(function, c.u32(A0), c.u32(A0 + 1), map_value || effect, |a| c.lw(a));
    match call {
        Some(a) if sphere_grid => SPHERE_GRID.lock().unwrap()[1].push(a),
        Some(a) if map_value => {
            let d = effects::direct_drawing(&c.ram, a);
            LAST_VALUE.lock().unwrap().1.push(d)
        }
        // Mini-map plan: drawn with it.
        Some(_) if function == spells::OP1_MD_DRAW && ffx_engine::minimap::est_le_plan(c.u32(A0), |a| c.lw(a)) => {}
        Some(a) => {
            let mut list_value = SORTS.lock().unwrap();
            if function == spells::OP1_MD_DRAW {
                if let Some(p) = list_value[1].last_mut() { spells::rule_palette(p, c.u32(A0 + 1), |a| c.lw(a)); }
            }
            list_value[1].push(a)
        }
        // Map shape ignored by the spells: lens halo if it comes from KeLnsShpPlay_Draw.
        None if function == spells::OP_SHAPE_DRAW && c.u32(31) == weather::RETURN_VALUE_SHAPE_HALO => halo(c),
        None => {}
    }
    return_value_value(c, end_list)
}

/// `opp_blur(thread_value, reserve)` (in the list, after the spells) or `opus_blur_path3(object)` (drawn at once).
fn blur(c: &mut Ctx, in_list: bool) {
    let object = if in_list { c.lw(c.u32(A0).wrapping_add(spells::THREAD_OBJECT)) } else { c.u32(A0) };
    let sprite = spells::blur(&c.ram, object);
    let mut copies = COPIES.lock().unwrap();
    let k = copies.get_or_insert_with(Default::default);
    if in_list { k.blurs[1].push(sprite); } else { k.modules[1].push(sprite); }
    drop(copies);
    return_value(c);
}

fn new_module(c: &mut Ctx) {
    spells::SENDINGS.lock().unwrap().new_module();
    original(c, spells::OP_OVL_EFFECT_INIT);
}

/// `op_oef2_texture_load` and `op_oef2_clut_load`: what the module sends to the GPU, before it reuses its memory.
fn sending_image(c: &mut Ctx) { note_sending(c, spells::OP_OEF2_TEXTURE_LOAD, false) }
fn sending_palette(c: &mut Ctx) { note_sending(c, spells::OP_OEF2_CLUT_LOAD, true) }
fn note_sending(c: &mut Ctx, function: u32, palette: bool) {
    spells::SENDINGS.lock().unwrap().note(&c.ram, c.u32(A0), palette);
    original(c, function);
}

/// Help pages: their images when the game sends them, then each drawing. The game goes on as before.
fn help_shapes(c: &mut Ctx) { help_pages::note_shapes(&c.ram, c.u32(A0)); original(c, help_pages::LOAD_SHAPES); }
fn help_picture(c: &mut Ctx) { help_pages::note_picture(&c.ram, c.u32(A0)); original(c, help_pages::LOAD_PICTURE); }
fn help_drawing(c: &mut Ctx, function: u32) { note(c, function, [0, if function == help_pages::SHAPE { 48 } else { 0 }]); original(c, function); }

/// `op_flash_ot`: full-screen flash; the end of the packet list is unchanged.
fn lightning(c: &mut Ctx) {
    let a = spells::note_lightning(c.u32(A0 + 1), c.u32(A0 + 2), c.u32(A0 + 3));
    SORTS.lock().unwrap()[1].push(a);
    return_value_value(c, c.u32(A0));
}

/// `rcefColorDrawBuffered`: veil on the scene, under the effects; the end of the packet list is unchanged.
fn veil_scene(c: &mut Ctx) {
    let a = spells::note_veil(c.u32(A0 + 2), c.u32(A0 + 3), c.u32(A0 + 4));
    SORTS.lock().unwrap()[1].push(a);
    return_value_value(c, c.u32(A0 + 1));
}

/// `rcefColorDrawImmediate`: the same, sent at once by the game.
fn veil_scene_direct(c: &mut Ctx) {
    let a = spells::note_veil(c.u32(A0 + 1), c.u32(A0 + 2), c.u32(A0 + 3));
    SORTS.lock().unwrap()[1].push(a);
    return_value(c);
}

/// `op_md_ref_nolight`: reflection on a mesh.
fn reflection(c: &mut Ctx) {
    let a = spells::note_reflection(c.u32(A0), c.u32(A0 + 1), c.u32(A0 + 2), c.f(12), |a| c.lw(a));
    SORTS.lock().unwrap()[1].push(a);
    return_value(c);
}

/// `KeHaze_Draw`: the game runs it (movement), then the haze of a module is noted.
fn mist(c: &mut Ctx) {
    let [base, key_value, ctx] = [0, 1, 2].map(|i| c.u32(A0 + i));
    original(c, ripples::DRAWING_MIST);
    if let Some(a) = ripples::note_mist(&c.ram, base, key_value, ctx) { SORTS.lock().unwrap()[1].push(a); }
}

/// `Ch_DrawMainSituation`: the game runs it (visibility, order), the engine will draw these actors with the others.
fn spell_actors(c: &mut Ctx) {
    ffx_engine::characters::note_situation(c.u32(A0));
    original(c, ffx_engine::characters::CH_DRAW_MAIN_SITUATION);
}

/// `pppRefract_Step`: the game runs it, then the deflected triangles are noted.
fn refraction(c: &mut Ctx) {
    let [base, key_value, ctx] = [0, 1, 2].map(|i| c.u32(A0 + i));
    let kept = refraction::coordinates_kept(&c.ram, base, key_value, ctx);
    original(c, refraction::DRAWING_REFRACTION);
    let (sprites, ranks_value) = refraction::read_data(&c.ram, base, key_value, ctx, kept);
    if refraction::is_map(&c.ram) { REFRACTIONS.lock().unwrap().extend(sprites) }
    else if let Some(a) = refraction::in_call(base, &sprites, &ranks_value) { SORTS.lock().unwrap()[1].push(a); }
}

/// `weaponShadowDraw`: weapon trail, stored with the spells; the end of the packet list (a2) is unchanged.
fn trail_arme(c: &mut Ctx) {
    let registers = std::array::from_fn(|i| c.u32(A0 + i));
    let call = battle_lines::note_trail(registers, |a| c.lw(a));
    if let Some(a) = call { SORTS.lock().unwrap()[1].push(a); }
    return_value_value(c, registers[2])
}

/// `KeThCp_Draw`: lightning arcs, which the game sends to the GS at once; the packet (*a4) does not advance.
fn arcs_thunder(c: &mut Ctx) {
    let registers = [0, 1, 2, 3, 5, 6, 7].map(|i| c.u64(A0 + i));
    let call = battle_lines::note_arcs(registers, |a| c.lw(a));
    if let Some(a) = call { SORTS.lock().unwrap()[1].push(a); }
    return_value(c)
}

/// `opus_mdc_break_calc_draw`: shards of a broken enemy. The game runs it (movement), then the faces are re-read;
/// sent at once to the GS by the game, they precede the sorted list.
fn glows(c: &mut Ctx) {
    let (work_value, locale, camera) = (c.u32(A0), c.u32(A0 + 2), c.u32(A0 + 3));
    original(c, battle_lines::OPUS_MDC_BREAK_CALC_DRAW);
    let matrix = |a: u32| -> [[f32; 4]; 4] { std::array::from_fn(|i| std::array::from_fn(|j| f32::from_bits(c.lw(a + (16 * i + 4 * j) as u32)))) };
    let (locale, camera) = (matrix(locale), matrix(camera));
    let mut copies = COPIES.lock().unwrap();
    let k = copies.get_or_insert_with(Default::default);
    let (sprites, textures) = battle_lines::faces_glows(&c.ram, work_value, &locale, &camera, &mut k.tracking);
    k.modules[1].extend(sprites);
    k.textures.extend(textures);
}

/// `opus_encount5_draw`: rays of battle entry no. 5. The game runs it (phases), then the lines are re-read.
fn rays_input(c: &mut Ctx) {
    let (slot_value, work_value, position) = (c.u32(A0 + 1), c.u32(A0 + 2), c.u32(A0 + 3));
    original(c, battle_lines::OPUS_ENCOUNT5_DRAW);
    let sprites = battle_lines::faces_rays(slot_value, work_value, position, |a| c.lw(a));
    COPIES.lock().unwrap().get_or_insert_with(Default::default).modules[1].extend(sprites);
}

/// `opus_frame_grab_path3`: the engine keeps its own photo of the screen.
fn photo_effects(c: &mut Ctx) {
    let shown_data = c.u32(A0 + 2) != 0;
    COPIES.lock().unwrap().get_or_insert_with(Default::default).photo[1] = Some(shown_data);
    return_value(c);
}

/// Frame of the last cut floor, and floor textures to draw.
static FLOORS: Mutex<([[f32; 4]; 4], Vec<spells::FloorEffect>)> = Mutex::new(([[0.0; 4]; 4], Vec::new()));

/// Floor textures requested by the effects since the last call.
pub fn floors_effects() -> Vec<spells::FloorEffect> { std::mem::take(&mut FLOORS.lock().unwrap().1) }

thread_local! { static ORIGINAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
/// Original function currently being called through its observed version.
pub fn ignored(address_value: u32) -> bool { ORIGINAL.get() == address_value }
/// Observed then run as they are: never held back by the dispatcher.
pub const OBSERVED: [u32; 35] = [help_pages::LOAD_SHAPES, help_pages::LOAD_PICTURE, help_pages::SHAPE, help_pages::PICTURE, help_pages::FRAME, SCREEN_CHARACTERS, FAR_CHARACTERS, WINDOWS_MESSAGE, WINDOWS_BATTLE, ffx_engine::characters::CH_DRAW_MAIN_SITUATION, ripples::DRAWING_MIST, refraction::DRAWING_REFRACTION, spells::OP_OVL_EFFECT_INIT, spells::OP_OEF2_TEXTURE_LOAD, spells::OP_OEF2_CLUT_LOAD, crate::mods::MS_BATTLE_ENCOUNT_EXE, crate::mods::TO_CONV_ALBHED_WORD, crate::mods::MS_MENU_CHECK_LOOK, crate::mods::MS_BTL_GET_TERM, crate::mods::MS_CALC_DAMAGE_COMMAND, ATEL_STREAM_SEEK, AUDIO_DMA, EFFECTS_VIEW, SCENERY_VIEW, OBJECTS_VIEW, LEAVES_VIEW, TO_SEQ_GET_POINT, COUNTERS_SNAPSHOT, PPP_FP_LOOP, PPP_POBJECT_CON2, PPP_DELETE_POBJECT, spells::YI_RECT_TO_OMD, spells::YI_POLY_TEX_MAP_XZ, battle_lines::OPUS_MDC_BREAK_CALC_DRAW,
    battle_lines::OPUS_ENCOUNT5_DRAW];
pub(crate) fn original(c: &mut Ctx, address_value: u32) {
    ORIGINAL.set(address_value);
    call(c, address_value);
    ORIGINAL.set(0);
    return_value(c);
}

// Field of view of the game in 16/9: without this it neither animates nor draws what leaves the 4/3 screen.
const EFFECTS_VIEW: u32 = 0x0026_86f0;
const SCENERY_VIEW: u32 = 0x0017_6138;
const OBJECTS_VIEW: u32 = 0x0019_a718;
const LEAVES_VIEW: u32 = 0x0027_0cd8;
/// `pppCheckViewCylinder(view, position, range, radius, half-height)`: non-zero outside the field of view.
fn effects_view(c: &mut Ctx) {
    if !ffx_engine::wide_value() { return original(c, EFFECTS_VIEW); }
    let (view_value, pos) = (c.u32(A0), c.u32(A0 + 1));
    let f = |a: u32| { let a = ffx_engine::place(a); f32::from_le_bytes(c.ram[a..a + 4].try_into().unwrap()) };
    let view_value = std::array::from_fn(|i| std::array::from_fn(|j| f(view_value + 16 * i as u32 + 4 * j as u32)));
    let outside = effects::outside_view(&view_value, std::array::from_fn(|i| f(pos + 4 * i as u32)), c.f(12), c.f(13), c.f(14));
    return_value_value(c, if outside { 15 } else { 0 });
}
/// `yiRender_setfrustum`: horizontal slope of the field of view (g_YiFrustumRatioX) and the two cosines that follow from it.
fn scenery_view(c: &mut Ctx) {
    original(c, SCENERY_VIEW);
    if !ffx_engine::wide_value() { return; }
    const SLOPE: usize = 0x0065_b530;
    let slope = f32::from_le_bytes(c.ram[SLOPE..SLOPE + 4].try_into().unwrap()) / ffx_engine::tighten();
    let cosinus = 1.0 / (slope * slope + 1.0).sqrt();
    for (a, v) in [(SLOPE, slope), (SLOPE + 8, cosinus), (SLOPE + 16, -cosinus)] { c.ram[a..a + 4].copy_from_slice(&v.to_le_bytes()); }
}
/// First term of a projection matrix: visible width.
fn widen_projection(c: &mut Ctx, matrix: u32) {
    let a = ffx_engine::place(matrix);
    let v = f32::from_le_bytes(c.ram[a..a + 4].try_into().unwrap()) * ffx_engine::tighten();
    c.ram[a..a + 4].copy_from_slice(&v.to_le_bytes());
}
/// `rcbgSetClipMatrix` : g_RcbgClipMatrix.
fn objects_view(c: &mut Ctx) { original(c, OBJECTS_VIEW); widen_projection(c, 0x0031_3910); }
/// `Ch_CalcScreenBounds(character, matrix)`: 5 or 6 to the right or left of the 4/3 screen, the game then neither
/// draws nor animates the character or object. In 16/9 the test is redone with the visible width.
const SCREEN_CHARACTERS: u32 = 0x0010_b358;
fn screen_characters(c: &mut Ctx) {
    let (character, matrix) = (c.u32(A0), c.u32(A0 + 1));
    original(c, SCREEN_CHARACTERS);
    if !ffx_engine::wide_value() || !matches!(c.u32(V0), 5 | 6) { return; }
    let (tighten, before_value) = (ffx_engine::tighten(), [0, 1, 2, 3].map(|i| c.lw(matrix + 16 * i)));
    for i in 0..4 {
        // Same centre: x' - 2048 w = (x - 2048 w) * narrowed.
        let (x, w) = (f32::from_bits(before_value[i as usize]), f32::from_bits(c.lw(matrix + 16 * i + 12)));
        c.ww(matrix + 16 * i, (x * tighten + 2048.0 * w * (1.0 - tighten)).to_bits());
    }
    c.set32(A0, character);
    c.set32(A0 + 1, matrix);
    original(c, SCREEN_CHARACTERS);
    for i in 0..4 { c.ww(matrix + 16 * i, before_value[i as usize]); }
}

/// `Ch_CullByDistance(character)`: non-zero if the character is off the screen or further than its own limit (`clipZ`).
/// That limit spared the console: people vanished in full view when the camera moved back. Here a character on the screen
/// is only hidden by it when it is tiny.
const FAR_CHARACTERS: u32 = 0x0010_b558;
/// Larger side on the screen under which a far character stays hidden, in sixteenths of a line of the original picture (416).
const TINY_CHARACTER: f32 = 4.0 * 16.0;
fn far_characters(c: &mut Ctx) {
    let character = c.u32(A0);
    original(c, FAR_CHARACTERS);
    if c.u32(V0) != 0 && stays_shown(&mut c.ram, ffx_engine::place(character)) { c.set32(V0, 0); }
}
/// Takes the "too far" mark (0x20) off a character large enough to be seen, if it is the only reason to hide it.
fn stays_shown(ram: &mut [u8], character: usize) -> bool {
    const CLIP_Z: usize = 0x180;
    const HIDE_FLAGS: usize = 0x18c;
    const SCREEN_SIZE: usize = 0x524;
    let f = |a: usize| ram.get(character + a..character + a + 4).map_or(0.0, |b| f32::from_le_bytes(b.try_into().unwrap()));
    // A limit of zero is a script hiding someone on purpose.
    if ram.get(character + HIDE_FLAGS) != Some(&0x20) || f(CLIP_Z) <= 0.0 || f(SCREEN_SIZE) < TINY_CHARACTER { return false; }
    ram[character + HIDE_FLAGS] = 0;
    true
}
/// `ScreenProjection(matrix)`.
fn leaves_view(c: &mut Ctx) { let m = c.u32(A0); original(c, LEAVES_VIEW); widen_projection(c, m); }

const TO_SEQ_GET_POINT: u32 = 0x0020_e178;
/// Return values of the calls to `TOSeqGetPoint` whose caller re-reads the two numbers as 32 bits (gil plate, battle
/// rewards, buy and sell windows, main menu) whereas the game only writes 16.
const POINTS_32_BITS: [u32; 8] = [0x222fd8, 0x227cc0, 0x228538, 0x228914, 0x24a968, 0x24a9a8, 0x24a9e4, 0x24a9fc];

/// `TOSeqGetPoint(sequences, name, &x, &y)`. The high half re-read is a stack leftover, zero in the original thanks to the
/// drawing functions called before; the engine skips them: without this extension, the drawing starts off the screen.
fn point_sequence(c: &mut Ctx) {
    let (caller, outputs) = (c.u32(31), [c.u32(A0 + 2), c.u32(A0 + 3)]);
    original(c, TO_SEQ_GET_POINT);
    if POINTS_32_BITS.contains(&caller) {
        for a in outputs { let v = c.lh(a); c.ww(a, v); }
    }
}

/// Layer of a texture composed by an effect script: the GPU will draw it, the game's packet is not built.
fn compose_texture(c: &mut Ctx) {
    let sp = c.u32(SP);
    let arguments = std::array::from_fn(|i| if i < 7 { c.u32(A0 + 1 + i) } else { c.lw(sp + 8 * (i as u32 - 7)) & 0xff });
    let call = compose::note(arguments, |a| c.lw(a));
    SORTS.lock().unwrap()[1].push(call);
    let next_here = c.u32(A0) + compose::PACKET;
    return_value_value(c, next_here);
}

fn slice_floor(c: &mut Ctx) {
    let m = c.u32(A0 + 4);
    FLOORS.lock().unwrap().0 = std::array::from_fn(|i| std::array::from_fn(|j| if m == 0 { (i == j) as u8 as f32 } else { f32::from_bits(c.lw(m + (16 * i + 4 * j) as u32)) }));
    original(c, spells::YI_RECT_TO_OMD)
}

fn texture_floor(c: &mut Ctx) {
    let clamp_value = |a: u32| std::array::from_fn(|i| f32::from_bits(c.lw(a + 4 * i as u32)));
    let mut floors = FLOORS.lock().unwrap();
    let floor_value = spells::floor_effect(&floors.0, clamp_value(c.u32(A0 + 1)), clamp_value(c.u32(A0 + 2)), c.u64(A0 + 4), c.u64(A0 + 5));
    floors.1.extend(floor_value);
    drop(floors);
    original(c, spells::YI_POLY_TEX_MAP_XZ)
}

/// Screen photo requested by the effects since the last call (true: the picture already displayed).
pub fn photo_effects_image() -> Option<bool> { COPIES.lock().unwrap().as_mut().and_then(|k| k.photo[0].take()) }

/// Blurs of the last finished picture, to be drawn after all the spells.
pub fn blurs_image() -> Vec<Sprite> { COPIES.lock().unwrap().as_ref().map(|k| k.blurs[0].clone()).unwrap_or_default() }

/// 2D drawings of the last picture finished by the game.
pub fn calls_image() -> Vec<Call2> { CALLS.lock().unwrap()[0].clone() }

/// The same, ready without copy. `f` must not call `calls_image` again.
pub fn with_calls<R>(f: impl FnOnce(&[Call2]) -> R) -> R { f(&CALLS.lock().unwrap()[0]) }

/// Pictures finished by the game since startup (25 per second most often, for 50 VBL).
static IMAGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn images_count() -> u64 { IMAGES.load(std::sync::atomic::Ordering::Relaxed) }

/// The current picture has already been closed by `image_ready`.
static CLOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `Counters_Snapshot`: the main loop calls it when the picture is fully prepared, just before waiting for the VBL.
/// The game's lists and memory then describe the same picture; after the swap, the memory is already at the next one.
const COUNTERS_SNAPSHOT: u32 = 0x0011_abc8;
fn image_ready(c: &mut Ctx) {
    clot_image(&c.ram);
    CLOSE.store(true, std::sync::atomic::Ordering::Relaxed);
    original(c, COUNTERS_SNAPSHOT)
}

/// `sceGsSwapDBuffDc`: swap of the GS buffers, called at the end of each picture by the three game loops
/// (main, main menu, save menus). There is no GS buffer any more: only the end of the picture counts.
fn image_end(c: &mut Ctx) {
    if !CLOSE.swap(false, std::sync::atomic::Ordering::Relaxed) { clot_image(&c.ram); }
    replace_threads_vbl(c);
    repair_resume(c);
    launch_battle(c);
    launch_video(c);
    visit_places(c);
    open_sphere_grid(c);
    crate::mods::cheats(&mut c.ram);
    return_value(c);
}

/// The drawings requested by the game since the last close form the picture to display.
fn clot_image(ram: &[u8]) {
    IMAGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ffx_engine::characters::clot_situations();
    let mut lists = CALLS.lock().unwrap();
    lists.swap(0, 1);
    lists[1].clear();
    drop(lists);
    let mut drawings = SORTS.lock().unwrap();
    // The shards of the modules are now placed.
    for a in drawings[1].iter_mut().filter(|a| a.function == module_flashes::GLOWS) { module_flashes::complete(ram, a); }
    drawings.swap(0, 1);
    drawings[1].clear();
    drop(drawings);
    let mut grid = SPHERE_GRID.lock().unwrap();
    grid.swap(0, 1);
    grid[1].clear();
    drop(grid);
    let mut drops = WEATHER.lock().unwrap();
    drops.swap(0, 1);
    drops[1].clear();
    drop(drops);
    let mut halos = HALOS.lock().unwrap();
    halos.0.swap(0, 1);
    halos.0[1].clear();
    halos.1.clear();
    drop(halos);
    if let Some(k) = COPIES.lock().unwrap().as_mut() { for l in [&mut k.images, &mut k.modules, &mut k.rolls, &mut k.blurs] { l.swap(0, 1); l[1].clear(); } if let Some(p) = k.photo[1].take() { k.photo[0] = Some(p); } }
    let mut filters = FILTERS.lock().unwrap();
    filters[0] = std::mem::take(&mut filters[1]);
    drop(filters);
    let mut rank = PLATEAU.lock().unwrap();
    rank[0] = rank[1].take();
    drop(rank);
    let mut messages = MESSAGES.lock().unwrap();
    messages[0] = std::mem::replace(&mut messages[1], 0..0);
}

/// `abmap_packet_add_gs_reg(64-bit value, register)`: splits the sphere grid panels.
fn register_gs(c: &mut Ctx) {
    let v = c.u64(A0);
    let a = [v as u32, c.u32(A0 + 1), (v >> 32) as u32, 0, 0, 0, 0, 0];
    CALLS.lock().unwrap()[1].push(Call2 { function: 0x257048, a, stack: 0, data_value: Vec::new() });
    return_value(c);
}

/// `abmap_draw_shape(animation, x, y, z)`: the coordinates arrive in floating-point registers.
fn shape_sphere_grid(c: &mut Ctx) {
    let a = [c.u32(A0), c.f(12).to_bits(), c.f(13).to_bits(), 0, 0, 0, 0, 0];
    CALLS.lock().unwrap()[1].push(Call2 { function: 0x256a90, a, stack: 0, data_value: Vec::new() });
    return_value(c);
}

fn note(c: &Ctx, function: u32, copies: [usize; 2]) {
    let a: [u32; 8] = std::array::from_fn(|i| c.u32(A0 + i));
    let zone = |address_value: u32, n: usize| { let d = ffx_engine::place(address_value); c.ram.get(d..d + n) };
    // One single allocation per letter, none for the drawings without structure.
    let mut data_value = Vec::with_capacity(copies[0] + copies[1]);
    for (address_value, n) in [(a[0], copies[0]), (a[1], copies[1])] {
        match zone(address_value, n) { Some(o) => data_value.extend_from_slice(o), None => data_value.resize(data_value.len() + n, 0) }
    }
    let stack = zone(c.u32(SP), 4).map_or(0, |o| u32::from_le_bytes(o.try_into().unwrap()));
    CALLS.lock().unwrap()[1].push(Call2 { function, a, stack, data_value });
}

/// Function without result.
macro_rules! note { ($($address_value:literal $name_value:literal $copy0:literal $copy1:literal)*) => { &[$(Rewritten { address_value: $address_value, name_value: $name_value, f: |c| { note(c, $address_value, [$copy0, $copy1]); return_value(c) } }),*] } }
/// Function that returns the end of the list received in a0: nothing is added to it, so it returns a0.
macro_rules! note_list { ($($address_value:literal $name_value:literal $copy1:literal)*) => { &[$(Rewritten { address_value: $address_value, name_value: $name_value, f: |c| { note(c, $address_value, [0, $copy1]); let l = c.u32(A0); return_value_value(c, l) } }),*] } }

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0017_6778, name_value: "yiRender_draw", f: drawing_scenery },
    Rewritten { address_value: 0x0010_f9f0, name_value: "Ch_CreateVu1Packet", f: nothing },
    Rewritten { address_value: EFFECTS_VIEW, name_value: "pppCheckViewCylinder", f: effects_view },
    Rewritten { address_value: SCENERY_VIEW, name_value: "yiRender_setfrustum", f: scenery_view },
    Rewritten { address_value: SCREEN_CHARACTERS, name_value: "Ch_CalcScreenBounds", f: screen_characters },
    Rewritten { address_value: FAR_CHARACTERS, name_value: "Ch_CullByDistance", f: far_characters },
    Rewritten { address_value: WINDOWS_MESSAGE, name_value: "TODrawMessageWindow", f: windows_message },
    Rewritten { address_value: WINDOWS_BATTLE, name_value: "TODrawBtlWindow", f: windows_battle },
    Rewritten { address_value: OBJECTS_VIEW, name_value: "rcbgSetClipMatrix", f: objects_view },
    Rewritten { address_value: LEAVES_VIEW, name_value: "ScreenProjection", f: leaves_view },
    Rewritten { address_value: COUNTERS_SNAPSHOT, name_value: "Counters_Snapshot", f: image_ready },
    Rewritten { address_value: 0x2db640, name_value: "sceGsSwapDBuffDc", f: image_end },
    Rewritten { address_value: 0x118bc0, name_value: "sg_AccSetCurrent", f: photo },
    Rewritten { address_value: spells::OP_SHAPE_DRAW, name_value: "op_shape_draw", f: |c| drawing_spell(c, spells::OP_SHAPE_DRAW) },
    Rewritten { address_value: 0x002d_add0, name_value: "sceGsExecStoreImage", f: reread_video },
    Rewritten { address_value: spells::YI_RECT_TO_OMD, name_value: "yiRectToOMD", f: slice_floor },
    Rewritten { address_value: compose::OP_TEX_DRAW_TO_FRAME, name_value: "op_tex_draw_to_frame_packet", f: compose_texture },
    Rewritten { address_value: spells::YI_POLY_TEX_MAP_XZ, name_value: "yiPolyTexMapXZ", f: texture_floor },
    Rewritten { address_value: help_pages::LOAD_SHAPES, name_value: "SaMenu_loadSbinTextures", f: help_shapes },
    Rewritten { address_value: help_pages::LOAD_PICTURE, name_value: "HddKabe_LoadImage", f: help_picture },
    Rewritten { address_value: help_pages::SHAPE, name_value: "menu_list_drawShape", f: |c| help_drawing(c, help_pages::SHAPE) },
    Rewritten { address_value: help_pages::PICTURE, name_value: "GsPkt_TexturedSprite", f: |c| help_drawing(c, help_pages::PICTURE) },
    Rewritten { address_value: help_pages::FRAME, name_value: "HddKabe_FramePacket", f: |c| help_drawing(c, help_pages::FRAME) },
    Rewritten { address_value: spells::OP_FLASH_OT, name_value: "op_flash_ot", f: lightning },
    Rewritten { address_value: spells::VEIL_SCENE, name_value: "rcefColorDrawBuffered", f: veil_scene },
    Rewritten { address_value: spells::VEIL_SCENE_DIRECT, name_value: "rcefColorDrawImmediate", f: veil_scene_direct },
    Rewritten { address_value: battle_lines::WEAPON_SHADOW_DRAW, name_value: "weaponShadowDraw", f: trail_arme },
    Rewritten { address_value: battle_lines::KE_TH_CP_DRAW, name_value: "KeThCp_Draw", f: arcs_thunder },
    Rewritten { address_value: battle_lines::OPUS_MDC_BREAK_CALC_DRAW, name_value: "opus_mdc_break_calc_draw", f: glows },
    Rewritten { address_value: battle_lines::OPUS_ENCOUNT5_DRAW, name_value: "opus_encount5_draw", f: rays_input },
    Rewritten { address_value: spells::OP_MD_REF_NOLIGHT, name_value: "op_md_ref_nolight", f: reflection },
    Rewritten { address_value: spells::OP_OVL_EFFECT_INIT, name_value: "op_ovl_effect_init", f: new_module },
    Rewritten { address_value: spells::OP_OEF2_TEXTURE_LOAD, name_value: "op_oef2_texture_load", f: sending_image },
    Rewritten { address_value: spells::OP_OEF2_CLUT_LOAD, name_value: "op_oef2_clut_load", f: sending_palette },
    Rewritten { address_value: spells::OPUS_FRAME_GRAB, name_value: "opus_frame_grab_path3", f: photo_effects },
    Rewritten { address_value: spells::OPP_BLUR, name_value: "opp_blur", f: |c| blur(c, true) },
    Rewritten { address_value: weather::PPP_DRAW_RAIN_LINES, name_value: "pppDrawRainLines", f: rain },
    Rewritten { address_value: weather::PPP_LENS_MEASUREMENT, name_value: "pppKeLnsLpTOtDraw", f: measurement_halo },
    Rewritten { address_value: spells::OPUS_BLUR_PATH3, name_value: "opus_blur_path3", f: |c| blur(c, false) },
    Rewritten { address_value: PPP_FP_LOOP, name_value: "pppFpLoop", f: loop_particles },
    Rewritten { address_value: PPP_POBJECT_CON2, name_value: "pppPObjectCon2", f: |c| last_drawing(c, PPP_POBJECT_CON2) },
    Rewritten { address_value: PPP_DELETE_POBJECT, name_value: "pppDeletePObject", f: |c| last_drawing(c, PPP_DELETE_POBJECT) },
    Rewritten { address_value: ffx_engine::color_ramps::KE_MDL_MK_TK_CLUT, name_value: "KeMdl_MkTkClut", f: palette_gradient },
    Rewritten { address_value: refraction::DRAWING_REFRACTION, name_value: "pppRefract_Step", f: refraction },
    Rewritten { address_value: ripples::DRAWING_MIST, name_value: "KeHaze_Draw", f: mist },
    Rewritten { address_value: spells::OP1_MD_DRAW, name_value: "op1_md_draw", f: |c| drawing_spell(c, spells::OP1_MD_DRAW) },
    // Sphere grid: the board is drawn by the engine (gpu/ffx-engine/src/sphere_grid.rs); the panels and texts stay noted.
    Rewritten { address_value: 0x0025efc0, name_value: "AbmapDrawGridCells", f: plateau },
    Rewritten { address_value: 0x0025c350, name_value: "AbmapDrawMap", f: nothing },
    Rewritten { address_value: 0x0025cd18, name_value: "AbmapDrawNodesEamap", f: nothing },
    Rewritten { address_value: 0x0025f770, name_value: "AbmapDrawBoard", f: nothing },
    Rewritten { address_value: 0x0025e950, name_value: "AbmapDrawLinks", f: nothing },
    Rewritten { address_value: 0x0025f2a0, name_value: "AbmapDrawGridMarks", f: nothing },
    Rewritten { address_value: 0x0025d050, name_value: "AbmapDrawNodeHalos", f: nothing },
    Rewritten { address_value: 0x0025cb68, name_value: "abmap_draw_cursor_ring", f: nothing },
    Rewritten { address_value: 0x00256a90, name_value: "abmap_draw_shape", f: shape_sphere_grid },
    Rewritten { address_value: 0x00257048, name_value: "abmap_packet_add_gs_reg", f: register_gs },
    Rewritten { address_value: 0x001ccd38, name_value: "MsEffectFileNumber", f: effect_file },
    // Cutscenes: the engine decodes and draws the pictures; the game keeps playback, sound, sync and subtitles.
    Rewritten { address_value: 0x0015_de90, name_value: "MovieViewer_IntraDecode", f: skip_image_film },
    Rewritten { address_value: 0x0015_e1d0, name_value: "MovieViewer_PredictedDecode", f: skip_image_film },
    Rewritten { address_value: 0x0015_d940, name_value: "MovieViewer_FrameOut", f: nothing },
    Rewritten { address_value: ATEL_STREAM_SEEK, name_value: "Atel_StreamSeek", f: find_line_spoken },
    Rewritten { address_value: crate::mods::MS_BATTLE_ENCOUNT_EXE, name_value: "MsBattleEncountExe", f: crate::mods::encounter },
    Rewritten { address_value: crate::mods::TO_CONV_ALBHED_WORD, name_value: "TOConvAlbhedWord", f: crate::mods::al_bhed_letter },
    Rewritten { address_value: crate::mods::MS_MENU_CHECK_LOOK, name_value: "MsMenuCheckLook", f: crate::mods::sensor },
    Rewritten { address_value: crate::mods::MS_BTL_GET_TERM, name_value: "MsBtlGetTerm", f: crate::mods::battle_end },
    Rewritten { address_value: crate::mods::MS_CALC_DAMAGE_COMMAND, name_value: "MsCalcDamageCommand", f: crate::mods::damage },
    Rewritten { address_value: AUDIO_DMA, name_value: "audioDma", f: sound_film },
    Rewritten { address_value: mdc::OP1_MDC_DRAW, name_value: "op1_mdc_draw", f: |c| copy_model(c, mdc::OP1_MDC_DRAW) },
    Rewritten { address_value: mdc::OP1_MDC_REF_NOLIGHT, name_value: "op1_mdc_ref_nolight", f: |c| copy_model(c, mdc::OP1_MDC_REF_NOLIGHT) },
    Rewritten { address_value: TO_SEQ_GET_POINT, name_value: "TOSeqGetPoint", f: point_sequence },
    Rewritten { address_value: 0x2d1fd0, name_value: "TkSignalSemaBGThread", f: background_work },
    // Vertex deformation by the processor: the GPU does it (skinning).
    Rewritten { address_value: 0x0010_7ec8, name_value: "Apply_Envelope", f: envelope },
    Rewritten { address_value: ffx_engine::characters::CH_DRAW_MAIN_SITUATION, name_value: "Ch_DrawMainSituation", f: spell_actors },
];

/// 2D drawings without result: address, name, bytes copied from a0 and a1.
pub static TABLE_2D: &[Rewritten] = note! {
    0x1fe7f8 "TOMakePktShapeCursor" 0 0
    0x1efdf8 "TOMakePktBoxXY2RGBA" 0 0
    0x1eff08 "TOMakePktBoxXYWHRGBA" 0 0
    0x1efbf8 "TOMakePktSampleBlueWindowXY2" 0 0
    0x2018d8 "TOMkpMenuSheetCell" 0 0
    0x1f0018 "TOMakePktDirectBoxXYWH" 0 0
    0x1f0328 "TODrawBoxXYWHC2" 0 0
    0x1f0580 "TODrawBoxXYWHC2FW" 0 0
    0x1f2d28 "ToMakeBtlEasyEdgeFontChrName" 0 0
    0x1ff398 "TOMkpSheetABoxXYWHC2" 0 0
    0x245a80 "TkMenuDrawRect" 0 0
    0x244780 "TkMn2DrawScreenStrips" 0 0
    0x225718 "TkMn2DrawRect" 0 0
    0x1f1d08 "TOMakePktScissor" 0 0
    0x1f1d60 "TODrawScissorXY2" 0 0
    0x1f1db8 "TODrawScissorXYWH" 0 0
    0x225800 "TkMn2DrawScissorRect" 0 0
    0x245978 "TkMenuDrawScissorRect" 0 0
    0x1f0108 "TODrawBoxXY2RGBA" 0 0
    0x1f0218 "TODrawBoxXYWHRGBA" 0 0
    0x1f0458 "TODrawBoxXY2C2" 0 0
    0x1f0ec0 "_TOMakePktFont1612Font" 20 32
    0x1f0d58 "TOMakePktFont1612Font" 20 32
    0x1f1028 "TOMakePktFont1612Shadow" 20 32
    0x1f11e0 "_TOMakePktFont1612Shadow" 20 32
    0x1f1408 "TOMakePktFont1612Edge" 20 32
    0x1f1630 "_TOMakePktFont1612Edge" 20 32
    0x1f1850 "TOMakePktFontLItalicFont" 20 32
    0x1f1a48 "TOMakePktFontLItalicEdge" 20 32
    0x1f0870 "TOMakePktMovieFont1612Font" 20 32
    0x1f0a20 "TOMakePktMovieFont1612Edge" 20 32
    0x1fcf88 "TOMkpUiPrimLine" 32 0
    0x1fd0a0 "TOSeqDrawRect" 32 0
    0x1fd260 "TOMakePktSeqPrimLayout" 32 0
    0x1f26b0 "TODrawPolyG4A" 32 0
    0x1fac60 "TOMkpActiveChrCursor" 0 0
    0x2567f0 "abmap_draw_rect_outline" 0 0
    0x2568c8 "abmap_draw_filled_rect" 0 0
    0x256970 "abmap_draw_gradient_rect" 0 0
};

/// 2D drawings that return the end of the list: address, name, bytes copied from a1.
pub static TABLE_2D_LIST: &[Rewritten] = note_list! {
    0x1f6ec8 "TOAdpSetEnvScreenScissor" 0
    0x248910 "TkMenuDrawEndCapBarR" 0
    0x248b30 "TkMenuDrawEndCapBarL" 0
    0x248d50 "MenuDraw_BarV" 0
    0x248e18 "MenuDraw_Bar" 0
    0x248ed8 "MenuDraw_Bar2" 0
    0x248f98 "TkMenuDrawThreeSegmentBar" 0
    0x1fddd8 "TOAdpEasyShapeXYWHC2" 0
    0x1fda70 "TOAdpShapePartIndexXYWHC2" 0
    0x1fe2f8 "TOAdpShapeCursorId8Id9" 0
    0x1fe578 "TOAdpShapeCursorId45Id9" 0
    0x200870 "TOAdpScrollBar" 0
    0x1f6f88 "TOAdpWindowFrameSheet3E00" 0
    0x1f7378 "TOAdpWindowFrameSheet3F00" 0
    0x1f8860 "TOAdpWindow1612Frame" 0
    0x1f9200 "TOAdpBlackBarXYW" 0
    0x1f85d0 "TOAdpBarCaps" 0
    0x1f9790 "TOAddPktMenuIconRGBA" 0
    0x1f9b48 "TOAdpBtlIconRGBA" 0
    0x1f9548 "TOAdpIconSprite" 0
    0x1f9960 "TOAdpBtlDamageNumRGBA" 0
    0x247f70 "MenuDraw_Sp3Body" 0
    0x248168 "MenuDraw_Sp3RBody" 0
    0x248350 "MenuDraw_Sp3UBody" 0
    0x1ffe50 "TOAdpFaceSprite" 0
    0x200040 "TOAdpFacePlySmnSprite" 0
    0x200318 "TODrawUIPicture" 0
    0x201760 "TOAdpMenuSheetCell" 0
    0x1f8bd8 "TOAdpThreePartBarH14" 0
    0x1f9378 "TOAdpThreePartBarH18RGBA" 0
    0x1f8418 "TOAdpCursorFlipRGBA" 0
    0x1efce0 "TOAdpBoxXY2RGBA" 0
    0x1f59f0 "TOAdpFontMCode" 4
    0x1f6108 "TOAdpFontM_ASCII" 4
    0x1f66e8 "TODrawFont3d80Glyph" 4
    0x1f6bd8 "TODrawFont3d80SmallGlyph" 4
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_characters_stay_unless_tiny() {
        let character = |clip: f32, hide: u8, size: f32| {
            let mut ram = vec![0u8; 0x900];
            ram[0x40 + 0x180..][..4].copy_from_slice(&clip.to_le_bytes());
            ram[0x40 + 0x18c] = hide;
            ram[0x40 + 0x524..][..4].copy_from_slice(&size.to_le_bytes());
            let shown = stays_shown(&mut ram, 0x40);
            (shown, ram[0x40 + 0x18c])
        };
        assert_eq!(character(300.0, 0x20, 500.0), (true, 0));
        assert_eq!(character(300.0, 0x20, 30.0), (false, 0x20), "tiny");
        assert_eq!(character(300.0, 0x21, 500.0), (false, 0x21), "also off the screen");
        assert_eq!(character(0.0, 0x20, 500.0), (false, 0x20), "hidden on purpose");
        assert!(!stays_shown(&mut [], 0x40));
    }
}
