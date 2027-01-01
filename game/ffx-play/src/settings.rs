//! Player choices, changed during play from the menu (`menu.rs`) and kept in `settings.txt`.
use ffx_assets::language_pack::{self, Language};
use crate::{launcher::font, ui_text::{self, pick}};
use ffx_engine::{button_style, map::Image, sharp_font::{self, NAMES}};
use ps2_rt::{frame_pacing::SPEED, frontend::{BTN_BOTTOM, BTN_SQUARE, BTN_CROSS, BTN_RIGHT, BTN_LEFT, BTN_TOP, BTN_L1, BTN_L2, BTN_L3, BTN_R1, BTN_R2, BTN_R3, BTN_ROUND, BTN_SELECT, BTN_START, BTN_TRIANGLE}};
use std::sync::{atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}, Mutex};

/// Player choices. `aniso`: 1 = original filter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice { /** Buttons of each action of `SHORTCUTS`; 0: none. */ pub shortcuts: [u16; SHORTCUTS.len()], /** Rows of the internal picture: see `RESOLUTIONS`. */ pub lines_value: u16, pub wide_value: bool, pub smooth: bool, /** The window opens full screen, as the player left it. */ pub full_screen: bool, pub aniso: u16, /** Textures of the player's pack. */ pub hd: bool, /** Shadows cast by the game's light. */ pub shadows_value: bool, pub shadow: ffx_engine::shadows::Choice, /** Scene computed one notch lower, then enlarged by FSR 1. */ pub fsr: bool, /** FPS corner, 0 = hidden: see `COINS`. */ pub fps: u8, /** Shows during the logos how to open the menu. */ pub menu_hint: bool, /** Ask at the start whether a newer version exists. */ pub updates: bool, /** Text font: 0 = the game's, otherwise `police_nette::NAMES`. */ pub font_value: u8, /** Where that font applies: subtitles, menus, icons and damage. */ pub font_scope: [bool; 3], /** Pictures per second displayed, with in-between pictures; 0 = the game's own. */ pub smooth_value: u16, /** Every picture waits for the screen, whatever the rate. */ pub vsync: bool, /** Volumes in percent: master, music, sound effects, voices. */ pub volumes: [u8; 4], /** Japanese voices, if their file is there: see `ffx_assets::language_value`. */ pub japanese_value: bool, /** Text language: 0 = the disc's, else `Language::id` of a pack; applied at once, see `live_language`. */ pub language: u8, /** Mods: see `Mods`. */ pub mods: Mods, /** Last version whose news were shown: see `news`. */ pub seen: u32, /** Controller shown by the button pictures: `button_style::ALL`. */ pub buttons: u8 }

/// Everything the player may put on buttons of their choice: names in the settings file, in the order of `menu::shortcut_line`.
pub const SHORTCUTS: [&str; 42] = ["quick_save", "quick_load", "full_screen", "resolution", "widescreen", "frame_rate", "fps_counter", "fsr", "antialias", "anisotropy", "hd_textures",
    "shadows", "shadows_on_characters", "shadows_by_characters", "shadows_by_scenery", "shadow_strength", "language", "voices", "font", "volume", "music", "effects", "voices_volume",
    "detailed", "encounters", "sensor", "enemies", "enemy_hp", "damage", "defense", "ap", "ap_all", "gil",
    "invincible", "magic", "overdrive", "rare_items", "lightning", "butterflies", "race", "blitzball", "al_bhed"];
/// Loading loses the game in progress: its buttons must be held.
pub const QUICK_LOAD: usize = 1;

/// Optional aids: they change the game's rules. `encounters` and `speed` in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mods { pub encounters: u16, pub sensor: bool, pub ap_all: bool, /** Multipliers in percent: damage dealt, resistance of the party, AP earned, strength of the enemies. */ pub damage: u16, pub defense: u16, pub ap: u16, pub enemies: u16, /** Resistance of the enemies: their HP do not change, they lose less at each hit. */ pub enemy_hp: u16, /** The main characters always wear their detailed model. */ pub detailed: bool, /** Cross held during a cutscene: it scrolls without a picture. */ pub skip_value: bool, /** Speed triggered by `buttons_value`. */ pub speed: u16, /** Meanwhile: music at its own speed, sound effects and voices cut. */ pub fast_music: bool, pub fast_cut: bool, /** Buttons to hold together. */ pub buttons_value: u16, /** Letters of the text boxes without a voice. */ pub text_speed: u16, /** Gil won in battle, in percent. */ pub gil: u16, /** In the order of `ffx_rewritten::mods::Cheat`. */ pub cheats: [bool; 9] }

impl Mods {
    pub const NONE: Mods = Mods { encounters: 100, sensor: false, ap_all: false, damage: 100, defense: 100, ap: 100, enemies: 100, enemy_hp: 100, detailed: false, skip_value: false, speed: 100, fast_music: true, fast_cut: false, buttons_value: BTN_SQUARE | BTN_R2, text_speed: 100, gil: 100, cheats: [false; 9] };
    pub const TEXT_SPEEDS: [u16; 7] = [100, 200, 400, 800, 25, 50, 75];
    /// Names in the settings file.
    const CHEATS: [&'static str; 9] = ["cheat_invincible", "cheat_magic", "cheat_overdrive", "cheat_rare_items", "cheat_lightning", "cheat_butterflies", "cheat_race", "cheat_blitzball", "cheat_al_bhed"];
    pub const ENCOUNTERS: [u16; 4] = [100, 50, 0, 200];
    pub const MULTIPLIERS: [u16; 6] = [100, 150, 200, 300, 500, 1000];
    pub const ENEMIES: [u16; 5] = [100, 150, 200, 300, 50];
    pub const ENEMY_HP: [u16; 7] = [100, 150, 200, 300, 500, 1000, 50];
    pub const SPEEDS: [u16; 7] = [100, 150, 200, 300, 400, 600, 800];
    /// Buttons allowed in `buttons_value`: neither START nor SELECT (menu, exit), nor the arrows (the menu also takes them from the stick).
    pub const ALLOWED: u16 = !(BTN_START | BTN_SELECT | BTN_TOP | BTN_BOTTOM | BTN_LEFT | BTN_RIGHT);
    pub fn buttons_name(&self) -> String { Self::name_of(self.buttons_value) }
    pub fn name_of(buttons: u16) -> String {
        let names: [(u16, &str); 10] = [(BTN_SQUARE, ui_text::SQUARE), (BTN_TRIANGLE, ui_text::TRIANGLE), (BTN_ROUND, ui_text::CIRCLE), (BTN_CROSS, ui_text::CROSS), (BTN_L1, ui_text::L1), (BTN_R1, ui_text::R1), (BTN_L2, ui_text::L2), (BTN_R2, ui_text::R2), (BTN_L3, ui_text::L3), (BTN_R3, ui_text::R3)];
        names.iter().filter(|n| buttons & n.0 != 0).map(|n| n.1).collect::<Vec<_>>().join(" ")
    }
    pub fn speed_name(&self) -> &'static str {
        match self.speed { 150 => pick(["x1,5", "x1.5", "x1,5", "x1,5", "x1,5"]), 200 => "x2", 300 => "x3", 400 => "x4", 600 => "x6", 800 => "x8", _ => pick(["Non", "Off", "Aus", "No", "No"]) }
    }
}

/// Rows of the internal picture; the first is that of the console (512 x 416, non-square pixels), the others the
/// usual ones. The menu offers those that suit the screen: see `resolutions`.
pub const RESOLUTIONS: [u16; 6] = [416, 480, 720, 1080, 1440, 2160];
const LINES_MAX: u32 = 4320;
/// Width and height of the player's screen; 0: unknown.
pub static SCREEN: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// Widest picture the graphics chip takes.
pub static WIDEST: AtomicU32 = AtomicU32::new(8192);
/// Notches that FSR enlarges from.
const FSR_FROM: [u16; 5] = [416, 480, 720, 1080, 1440];

/// Size of the internal picture for `lines_value`, in 4/3 or in 16/9.
pub fn size_value(wide_value: bool, lines_value: u16) -> [u32; 2] {
    let h = lines_value as u32;
    [match (lines_value, wide_value) { (416, false) => 512, (416, true) => ffx_engine::WIDTH_169, (480, true) => 854, (_, false) => h * 4 / 3, _ => h * 16 / 9 }, h]
}

/// Rows that fill a screen of this size exactly with a picture of this format.
fn native([l, h]: [u32; 2], wide_value: bool) -> u32 { h.min(if wide_value { l * 9 / 16 } else { l * 3 / 4 }) }

/// Rows of the player's screen for this format, if it is known.
pub fn screen_lines(wide_value: bool) -> Option<u16> {
    let n = native([0, 1].map(|k| SCREEN[k].load(Relaxed)), wide_value);
    (n >= 416).then_some(n.min(LINES_MAX) as u16)
}

/// Resolutions offered: that of the screen (`own`), the usual ones below it and, unless `bare`, up to twice as fine, which
/// smooths the edges. `now`: the one in use stays in the list.
pub fn resolutions(own: Option<u16>, now: u16, bare: bool) -> Vec<u16> {
    let Some(own) = own else { return if bare { RESOLUTIONS[..3].to_vec() } else { RESOLUTIONS.to_vec() } };
    let top = if bare { own } else { own.saturating_mul(2).min(LINES_MAX as u16) };
    // A usual one within a few rows of the screen's own would only be a worse copy of it.
    let mut all: Vec<u16> = RESOLUTIONS.into_iter().filter(|n| *n <= top && n.abs_diff(own) * 50 > own).chain([own, top, now]).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Largest number of rows, up to `lines_value`, that the graphics chip can draw.
pub fn drawable(wide_value: bool, lines_value: u16) -> u16 {
    let widest = WIDEST.load(Relaxed);
    if size_value(wide_value, lines_value)[0] <= widest { lines_value } else { (if wide_value { widest * 9 / 16 } else { widest * 3 / 4 }) as u16 }
}

/// Recorded resolution, or an old multiple of the original picture (1 to 4).
fn lines_value(v: u32) -> u16 {
    match v { 0 | 1 => 416, 2 => 720, 3 => 1080, 4 => 1440, _ => v.clamp(416, LINES_MAX) as u16 }
}

/// Places of the FPS display (`speed=` in the file).
pub fn corners() -> [&'static str; 5] {
    [pick(["Non", "Off", "Aus", "No", "No"]),
        pick(["En haut à droite", "Top right", "Oben rechts", "In alto a destra", "Arriba a la derecha"]),
        pick(["En haut à gauche", "Top left", "Oben links", "In alto a sinistra", "Arriba a la izquierda"]),
        pick(["En bas à droite", "Bottom right", "Unten rechts", "In basso a destra", "Abajo a la derecha"]),
        pick(["En bas à gauche", "Bottom left", "Unten links", "In basso a sinistra", "Abajo a la izquierda"])]
}

/// Rates of the smooth pictures (`smooth_value=`); the last one is unlimited.
pub const FRAME_RATES: [u16; 8] = [0, 30, 60, 90, 120, 144, 165, ffx_engine::smooth_motion::UNLIMITED as u16];

const VOLUMES: [&str; 4] = ["volume", "music", "effects", "voices"];

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);

pub fn file_value() -> std::path::PathBuf {
    std::env::var_os("FFX_SETTINGS").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("FFX_DATA_DIR").map(std::path::PathBuf::from).unwrap_or_default().join("settings.txt")
    })
}
/// Folder of the player's texture pack: `FFX_TEXTURES`, otherwise `textures`.
pub fn textures_folder() -> std::path::PathBuf {
    std::env::var_os("FFX_TEXTURES").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("FFX_DATA_DIR").map_or("textures".into(), |d| std::path::PathBuf::from(d).join("textures"))
    })
}

/// Folder of the player's own `font.ttf`: that of the settings.
fn font_folder() -> std::path::PathBuf { file_value().parent().map(std::path::Path::to_path_buf).unwrap_or_default() }

impl Choice {
    /// Start: `FFX_NATIVE_SCALE` and `FFX_169`, then the kept choices, which take precedence.
    fn read_data(text_value: &str, mut c: Choice) -> Choice {
        for line_value in text_value.lines() {
            let Some((name_value, v)) = line_value.split_once('=') else { continue };
            let Ok(v) = v.trim().parse::<u32>() else { continue };
            if let Some(k) = name_value.trim().strip_prefix("shortcut_").and_then(|n| SHORTCUTS.iter().position(|s| *s == n)) { c.shortcuts[k] = v as u16 & Mods::ALLOWED; continue; }
            match name_value.trim() {
                "resolution" => c.lines_value = lines_value(v),
                "widescreen" => c.wide_value = v != 0,
                "antialias" => c.smooth = v != 0,
                "anisotropy" => c.aniso = [1, 2, 4, 8, 16].into_iter().rfind(|&n| n <= v as u16).unwrap_or(1),
                "hd_textures" => c.hd = v != 0,
                "shadows" => c.shadows_value = v != 0,
                "shadows_on_characters" => c.shadow.on_characters = v != 0,
                "shadows_by_characters" => c.shadow.of_characters = v != 0,
                "shadows_by_scenery" => c.shadow.of_scenery = v != 0,
                "shadow_strength" => c.shadow.force = v.min(2) as u8,
                "fsr" => c.fsr = v != 0,
                "vsync" => c.vsync = v != 0,
                "font" => c.font_value = if v as usize == sharp_font::PLAYER { sharp_font::PLAYER * sharp_font::player() as usize } else { (v as usize).min(NAMES.len() - 1) } as u8,
                "font_subtitles" => c.font_scope[0] = v != 0,
                "font_menus" => c.font_scope[1] = v != 0,
                "font_icons" => c.font_scope[2] = v != 0,
                // 200: former maximum.
                "frame_rate" => {
                    c.smooth_value = if v >= 200 { FRAME_RATES[7] } else { FRAME_RATES.into_iter().rfind(|&n| n as u32 <= v).unwrap_or(0) };
                    // Older files say nothing of `vsync`, written after this line: up to 60 the picture was always locked to the screen.
                    c.vsync = (1..=60).contains(&c.smooth_value);
                }
                k if VOLUMES.contains(&k) => c.volumes[VOLUMES.iter().position(|n| *n == k).unwrap()] = v.min(100) as u8,
                "japanese_voices" => c.japanese_value = v != 0,
                "language" => c.language = v.min(5) as u8,
                "button_style" => c.buttons = (v as usize).min(button_style::ALL.len() - 1) as u8,
                "mod_encounters" => c.mods.encounters = Mods::ENCOUNTERS.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_sensor" => c.mods.sensor = v != 0,
                "mod_detailed" => c.mods.detailed = v != 0,
                "mod_ap_all" => c.mods.ap_all = v != 0,
                "mod_damage" => c.mods.damage = multiplier(v),
                "mod_defense" => c.mods.defense = multiplier(v),
                "mod_ap" => c.mods.ap = multiplier(v),
                "news_seen" => c.seen = v,
                "mod_text_speed" => c.mods.text_speed = Mods::TEXT_SPEEDS.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "cheat_gil" => c.mods.gil = multiplier(v),
                k if Mods::CHEATS.contains(&k) => c.mods.cheats[Mods::CHEATS.iter().position(|n| *n == k).unwrap()] = v != 0,
                // Until 1.2.5, one setting did both: the other one follows it unless it is written after.
                "mod_enemies" => { c.mods.enemies = Mods::ENEMIES.into_iter().find(|&n| n as u32 == v).unwrap_or(100); c.mods.enemy_hp = c.mods.enemies; }
                "mod_enemy_hp" => c.mods.enemy_hp = Mods::ENEMY_HP.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_skip" => c.mods.skip_value = v != 0,
                "mod_speed" => c.mods.speed = Mods::SPEEDS.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_speed_music" => c.mods.fast_music = v != 0,
                "mod_speed_cut" => c.mods.fast_cut = v != 0,
                "mod_buttons" => c.mods.buttons_value = Some(v as u16 & Mods::ALLOWED).filter(|&t| t != 0).unwrap_or(Mods::NONE.buttons_value),
                "full_screen" => c.full_screen = v != 0,
                "menu_hint" => c.menu_hint = v != 0,
                "check_updates" => c.updates = v != 0,
                "fps_counter" => c.fps = v.min(4) as u8,
                _ => {}
            }
        }
        c
    }
    /// Scene rows: the chosen resolution, or the notch below that FSR enlarges.
    pub fn lines_scene(&self) -> u16 { if self.fsr { FSR_FROM.into_iter().rfind(|&n| n < self.lines_value).unwrap_or(self.lines_value) } else { self.lines_value } }
    /// Smooth pictures requested; none when the game is accelerated.
    pub fn pace_smooth(&self) -> u32 { if SPEED.load(Relaxed) > 100 { 0 } else { self.smooth_value as u32 } }
    fn text_value(&self) -> String {
        let m = &self.mods;
        format!("resolution={}\nfull_screen={}\nwidescreen={}\nantialias={}\nanisotropy={}\nhd_textures={}\nshadows={}\nfsr={}\nfps_counter={}\nmenu_hint={}\ncheck_updates={}\nfont={}\nframe_rate={}\nvsync={}\njapanese_voices={}\nlanguage={}\n", self.lines_value, self.full_screen as u8, self.wide_value as u8, self.smooth as u8, self.aniso, self.hd as u8, self.shadows_value as u8, self.fsr as u8, self.fps, self.menu_hint as u8, self.updates as u8, self.font_value, self.smooth_value, self.vsync as u8, self.japanese_value as u8, self.language) + &std::iter::zip(VOLUMES, self.volumes).map(|(n, v)| format!("{n}={v}\n")).collect::<String>()
            + &format!("shadows_on_characters={}\nshadows_by_characters={}\nshadows_by_scenery={}\nshadow_strength={}\n", self.shadow.on_characters as u8, self.shadow.of_characters as u8, self.shadow.of_scenery as u8, self.shadow.force)
            + &format!("mod_encounters={}\nmod_sensor={}\nmod_ap_all={}\nmod_detailed={}\nmod_skip={}\nmod_speed={}\nmod_speed_music={}\nmod_speed_cut={}\nmod_buttons={}\nmod_damage={}\nmod_defense={}\nmod_ap={}\nmod_enemies={}\nmod_enemy_hp={}\n", m.encounters, m.sensor as u8, m.ap_all as u8, m.detailed as u8, m.skip_value as u8, m.speed, m.fast_music as u8, m.fast_cut as u8, m.buttons_value, m.damage, m.defense, m.ap, m.enemies, m.enemy_hp)
            + &std::iter::zip(SHORTCUTS, self.shortcuts).filter(|s| s.1 != 0).map(|(n, b)| format!("shortcut_{n}={b}\n")).collect::<String>()
            + &format!("news_seen={}\ncheat_gil={}\nmod_text_speed={}\n", self.seen, m.gil, m.text_speed) + &std::iter::zip(Mods::CHEATS, m.cheats).map(|(n, v)| format!("{n}={}\n", v as u8)).collect::<String>()
            + &format!("font_subtitles={}\nfont_menus={}\nfont_icons={}\nbutton_style={}\n", self.font_scope[0] as u8, self.font_scope[1] as u8, self.font_scope[2] as u8, self.buttons)
    }
}

fn multiplier(v: u32) -> u16 { Mods::MULTIPLIERS.into_iter().find(|&n| n as u32 == v).unwrap_or(100) }

/// Languages the menu can offer: the disc's first (if known), then the packs found next to the game.
pub fn languages() -> &'static (Option<Language>, Vec<Language>) {
    static FOUND: std::sync::OnceLock<(Option<Language>, Vec<Language>)> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let disc = std::env::var_os("FFX_ISO").and_then(|p| language_pack::disc_language(p.as_ref()));
        let directories = language_pack::directories();
        (disc, Language::ALL.into_iter().filter(|&l| Some(l) != disc && language_pack::find(l, &directories).is_some()).collect())
    })
}

/// Choices in force.
pub fn choice() -> Choice {
    *CHOICE.lock().unwrap().get_or_insert_with(|| {
        sharp_font::load_player(&font_folder());
        let depart = Choice { lines_value: lines_value(std::env::var("FFX_NATIVE_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1)), wide_value: *ps2_rt::FFX_169, smooth: false, full_screen: false, aniso: 1, fps: 0, menu_hint: true, updates: true, font_value: 0, font_scope: [true; 3], shortcuts: [0; SHORTCUTS.len()], smooth_value: 0, vsync: false, volumes: [100; 4], japanese_value: false, language: 0, hd: false, shadows_value: false, shadow: Default::default(), fsr: false, mods: Mods::NONE, seen: 0, buttons: 0 };
        let c = { crate::earlier::carry_over(&file_value(), &crate::save_states::folder()); std::fs::read_to_string(file_value()) }.map_or(Choice { seen: crate::news::CURRENT, ..depart }, |t| Choice::read_data(&t, depart));
        apply(&c);
        c
    })
}

/// Passes on the choices that act outside the drawing of the picture.
fn apply(c: &Choice) {
    button_style::rule(c.buttons as usize);
    sharp_font::rule(c.font_value as usize);
    sharp_font::scope(c.font_scope[0], c.font_scope[1], c.font_scope[2]);
    crate::live_language::want(c.language);
    ffx_assets::voices::JAPANESE.store(c.japanese_value, std::sync::atomic::Ordering::Relaxed);
    use ffx_rewritten::mods;
    mods::ENCOUNTERS.store(c.mods.encounters, Relaxed);
    mods::SENSOR.store(c.mods.sensor, Relaxed);
    if let Ok(disc) = std::env::var("FFX_ISO") { ffx_engine::characters::detailed::set(c.mods.detailed, &disc); }
    mods::AP_FOR_ALL.store(c.mods.ap_all, Relaxed);
    for (place, percent) in [(&mods::DAMAGE, c.mods.damage), (&mods::DEFENSE, c.mods.defense), (&mods::AP, c.mods.ap), (&mods::ENEMIES, c.mods.enemies), (&mods::ENEMY_HP, c.mods.enemy_hp), (&mods::TEXT_SPEED, c.mods.text_speed), (&mods::GIL, c.mods.gil)] { place.store(percent, Relaxed); }
    for (place, on) in std::iter::zip(&mods::CHEATS, c.mods.cheats) { place.store(on, Relaxed); }
    ps2_rt::iop::native_sound::FAST_MUSIC_NORMAL.store(c.mods.fast_music, Relaxed);
    ps2_rt::iop::native_sound::FAST_EFFECTS_CUT.store(c.mods.fast_cut, Relaxed);
    SPEED.store(if SPEEDS_UP.load(Relaxed) { c.mods.speed } else { 100 }, Relaxed);
    // The game must no longer discard what goes beyond the old 4:3 frame.
    ps2_rt::FFX_169_FIX.rule(c.wide_value);
    for (n, v) in std::iter::zip(&ps2_rt::iop::native_sound::VOLUMES, c.volumes) { n.store(v, std::sync::atomic::Ordering::Relaxed); }
}

/// The player has triggered the chosen speed; never at the start.
static SPEEDS_UP: AtomicBool = AtomicBool::new(false);

/// What a combination asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fired { Speed, /** Index in `SHORTCUTS`. */ Action(usize), /** The buttons of the quick load are down: they must be held. */ Hold }

/// Two combinations that would get in each other's way: the same one, or one inside the other.
pub fn collide(a: u16, b: u16) -> bool { a != 0 && b != 0 && (a & b == a || a & b == b) }

/// Follows the combinations chosen by the player.
#[derive(Default)]
pub struct Trigger { /** Triggered: these buttons stay hidden from the game until they are all released. */ held_value: u16, /** Quick load asked for since. */ since: Option<std::time::Instant> }

impl Trigger {
    const HELD: std::time::Duration = std::time::Duration::from_millis(1000);
    /// One turn: buttons pressed; returns those the game must see, and what has just been asked for.
    pub fn turn(&mut self, buttons: u16, c: &Choice, now: std::time::Instant) -> (u16, Option<Fired>) {
        if buttons & self.held_value == 0 { self.held_value = 0; }
        let made = |mask: u16| mask != 0 && buttons & mask == mask;
        let mut hidden = self.held_value;
        let mut fired = None;
        if self.held_value == 0 {
            let found = if c.mods.speed > 100 && made(c.mods.buttons_value) { Some((c.mods.buttons_value, Fired::Speed)) }
                else { c.shortcuts.iter().position(|&m| made(m)).map(|k| (c.shortcuts[k], Fired::Action(k))) };
            match found {
                Some((mask, Fired::Action(QUICK_LOAD))) => {
                    hidden = mask;
                    match self.since {
                        None => (self.since, fired) = (Some(now), Some(Fired::Hold)),
                        Some(t) if now.duration_since(t) >= Self::HELD => (self.held_value, self.since, fired) = (mask, None, Some(Fired::Action(QUICK_LOAD))),
                        Some(_) => {}
                    }
                }
                Some((mask, f)) => (self.held_value, hidden, self.since, fired) = (mask, mask, None, Some(f)),
                None => self.since = None,
            }
        }
        // A single button also keeps its role in the game.
        (if hidden.count_ones() > 1 { buttons & !hidden } else { buttons }, fired)
    }
}

/// SELECT: a short press is the game's own button (help in battle), held it opens our menu, anywhere and at any time. The
/// game only learns of the short press when the button is released: the menu opens without anything else happening.
#[derive(Default)]
pub struct SelectKey { from: Option<std::time::Instant>, /** The menu opened: ignored until released. */ used: bool, /** Turns during which the game still sees the short press. */ given: u8 }

impl SelectKey {
    const HELD: std::time::Duration = std::time::Duration::from_millis(400);
    /// The game reads its buttons once per picture, at worst every second turn.
    const GIVEN: u8 = 4;
    /// One turn: buttons pressed; returns those the game must see, and true if the menu opens.
    pub fn turn(&mut self, buttons: u16, now: std::time::Instant) -> (u16, bool) {
        let rest = buttons & !BTN_SELECT;
        if buttons & BTN_SELECT == 0 {
            if self.from.take().is_some() && !self.used { self.given = Self::GIVEN; }
            self.used = false;
            let give = self.given > 0;
            self.given = self.given.saturating_sub(1);
            return (if give { rest | BTN_SELECT } else { rest }, false);
        }
        let open = !self.used && now.duration_since(*self.from.get_or_insert(now)) >= Self::HELD;
        self.used |= open;
        if open { self.given = 0; }
        (rest, open)
    }
}

/// What the game waits for, as seen by the key that skips the cutscenes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene { /** The player has control: exploration, combat, menu, choices, input. */ Player, /** Cutscene or film. */ Play, /** Cutscene waiting for Cross for the next page. */ Page, /** The flags say playable, the character is not there: almost surely a cutscene. */ Doubt }

/// Cross held for one second during a cutscene skips it, without picture or sound, until the player has control again. Once
/// started it no longer depends on the button; pausing the game stops it.
#[derive(Default)]
pub struct Passage { from_value: Option<std::time::Instant>, /** One second went by: Cross stays hidden from the game until released. */ held_data: bool, skipping: bool, /** Turns since the player got control. */ control: u32, turns: u32 }

impl Passage {
    const DELAY: std::time::Duration = std::time::Duration::from_secs(1);
    /// Control given back for a shorter time is only a gap between two scenes.
    const CONTROL: u32 = 10;
    /// In doubt, the picture comes back after thirty seconds of game rather than never.
    const DOUBT: u32 = 1500;
    /// Twenty minutes of game: something is stuck, show it.
    const LIMIT: u32 = 60_000;

    /// One turn: the buttons for the game, and true while the scene is being skipped.
    pub fn turn(&mut self, buttons: u16, active_value: bool, scene: Scene, now_value: std::time::Instant) -> (u16, bool) {
        let held = buttons & BTN_CROSS != 0;
        if !active_value { *self = Passage::default(); return (buttons, false); }
        if !self.skipping {
            if !held || (scene == Scene::Player && !self.held_data) { *self = Passage::default(); return (buttons, false); }
            self.held_data |= now_value.duration_since(*self.from_value.get_or_insert(now_value)) >= Self::DELAY;
            if !self.held_data { return (buttons, false); }
            if scene == Scene::Player { return (buttons & !BTN_CROSS, false); }
            (self.skipping, self.control, self.turns) = (true, 0, 0);
        }
        self.turns += 1;
        self.control = if matches!(scene, Scene::Player | Scene::Doubt) { self.control + 1 } else { 0 };
        if self.control >= (if scene == Scene::Doubt { Self::DOUBT } else { Self::CONTROL }) || self.turns > Self::LIMIT {
            *self = Passage { from_value: self.from_value, held_data: held, ..Default::default() };
            return (buttons & !BTN_CROSS, false);
        }
        // Next page of a dialogue: short presses, repeated.
        let press = scene == Scene::Page && self.turns % 8 < 2;
        (if press { buttons | BTN_CROSS } else { buttons & !BTN_CROSS }, true)
    }
}

/// Switch from normal speed to the chosen speed, or the reverse; returns the announcement to display, and the log line.
pub fn toggle_speed() -> (String, String) {
    let (c, quickly) = (choice(), !SPEEDS_UP.fetch_xor(true, Relaxed));
    apply(&c);
    if !quickly { return (pick(["Vitesse normale", "Normal speed", "Normales Tempo", "Velocità normale", "Velocidad normal"]).into(), "normal speed".into()); }
    let shown = format!("{} {}", pick(["Vitesse", "Speed", "Tempo", "Velocità", "Velocidad"]), c.mods.speed_name());
    (shown, format!("speed {}", match c.mods.speed { 150 => "x1.5", 200 => "x2", 300 => "x3", 400 => "x4", 600 => "x6", 800 => "x8", _ => "off" }))
}

/// Trial choice, never saved.
pub fn rule_time(c: Choice) { *CHOICE.lock().unwrap() = Some(c); }

pub fn rule(c: Choice) {
    *CHOICE.lock().unwrap() = Some(c);
    apply(&c);
    if let Err(e) = std::fs::write(file_value(), c.text_value()) { eprintln!("settings not saved: {e}"); }
}

/// Size of the FPS on screen, in game pixels (512 x 416).
pub const FPS_SIZE: [f32; 2] = [252.0, 20.0];

/// How to open the menu, shown during the logos. With a keyboard only, F2 opens it at any time.
pub fn image_hint(keyboard: bool) -> Image {
    use crate::ui_text::{pick, F2, SELECT};
    let text = if keyboard { format!("{F2}  Menu") } else {
        pick(["Menu :  garder {e} appuyé", "Menu:  hold {e}", "Menü:  {e} gedrückt halten", "Menu:  tieni premuto {e}", "Menú:  mantén {e}"]).replace("{e}", SELECT)
    };
    pill(&text)
}

/// Short message on a dark rounded background.
fn pill(text: &str) -> Image {
    const HEIGHT: usize = 60;
    const BODY: f32 = 27.0;
    let l = font::text_width(text, BODY, false).ceil() as usize + 52;
    let mut b = vec![0u8; l * HEIGHT * 4];
    font::fill_rounded(&mut b, l, HEIGHT, 0, 0, l, HEIGHT, 30.0, [10, 14, 24, 255]);
    font::trace_text(&mut b, l, HEIGHT, 26.0, 30.0 + BODY * 0.36, text, [235, 240, 250, 255], BODY, false);
    Image { width_value: l as u32, height_value: HEIGHT as u32, rgba: b, key_value: Default::default(), name_value: None }
}

/// News of an update, on the title screen.
pub fn image_notice(text: &str) -> Image { pill(text) }

/// Pictures per second, processor and memory, or short announcement, in a corner. Drawn at triple size: sharp in high resolution.
pub fn image_fps(text_value: &str) -> Image {
    let [l, h] = FPS_SIZE.map(|t| t as usize * 3);
    let mut b = vec![0u8; l * h * 4];
    font::fill_rounded(&mut b, l, h, 0, 0, l, h, 12.0, [10, 14, 24, 255]);
    // Measures: a column each, as wide as its longest number, so that nothing moves when a digit comes or goes. A message has none.
    let columns: Vec<&str> = text_value.split("  ").collect();
    let number = |w: &str| w == "?" || w.parse::<u32>().is_ok();
    let full = |c: &str| if columns.len() < 2 { c.to_string() } else {
        let digits = if c.starts_with("RAM") { 4 } else { 3 };
        c.split(' ').map(|w| if number(w) { "0".repeat(w.len().max(digits)) } else { w.into() }).collect::<Vec<_>>().join(" ")
    };
    let widest: Vec<String> = columns.iter().map(|c| full(c)).collect();
    let body_value = 39.0 * ((l as f32 - 28.0) / font::text_width(&widest.join("  "), 39.0, true)).min(1.0);
    let width = |t: &str| font::text_width(t, body_value, true);
    let mut x = (l as f32 - width(&widest.join("  "))) / 2.0;
    for (c, w) in columns.iter().zip(&widest) {
        // "60 FPS": the number goes against its unit, which stays in place.
        let shift = if c.split(' ').next().is_some_and(number) { width(w) - width(c) } else { 0.0 };
        font::trace_text(&mut b, l, h, x + shift, 31.0 + body_value * 0.36, c, [235, 240, 250, 255], body_value, true);
        x += width(w) + width("  ");
    }
    Image { width_value: l as u32, height_value: h as u32, rgba: b, key_value: Default::default(), name_value: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the counter stay in place whatever the numbers: only the columns of digits change.
    #[test]
    fn counter_stays_in_place() {
        let [a, b] = ["58 FPS  GPU 99 %  CPU 7 %  RAM 613 MB", "120 FPS  GPU 100 %  CPU 11 %  RAM 1021 MB"].map(|t| image_fps(t));
        let l = a.width_value as usize;
        let column = |i: &Image, x: usize| (0..i.height_value as usize).map(|y| i.rgba[(y * l + x) * 4 + 1]).collect::<Vec<_>>();
        let same: Vec<bool> = (0..l).map(|x| column(&a, x) == column(&b, x)).collect();
        assert!(same.iter().filter(|s| **s).count() * 2 > l, "{}", same.iter().filter(|s| **s).count());
        assert!(same[..14].iter().chain(&same[l - 14..]).all(|s| *s));
    }

    #[test]
    fn resolutions_follow_the_screen() {
        assert_eq!([([1280, 960], false), ([1920, 1080], true), ([1280, 960], true), ([3200, 1440], true)].map(|(s, w)| native(s, w)), [960, 1080, 720, 1440]);
        assert_eq!(resolutions(Some(960), 720, false), [416, 480, 720, 960, 1080, 1440, 1920]);
        assert_eq!(resolutions(Some(1080), 1080, false), [416, 480, 720, 1080, 1440, 2160]);
        assert_eq!(resolutions(Some(1440), 1000, false), [416, 480, 720, 1000, 1080, 1440, 2160, 2880]);
        assert_eq!((resolutions(Some(720), 720, true), resolutions(None, 720, true)), (vec![416, 480, 720], vec![416, 480, 720]));
        assert_eq!(resolutions(None, 720, false), RESOLUTIONS);
    }

    #[test]
    fn choice_guards_and_reread() {
        let d = Choice { lines_value: 416, wide_value: false, smooth: false, full_screen: false, aniso: 1, fps: 0, menu_hint: true, updates: true, font_value: 0, font_scope: [true; 3], shortcuts: [0; SHORTCUTS.len()], smooth_value: 0, vsync: false, volumes: [100; 4], japanese_value: false, language: 0, hd: false, shadows_value: false, shadow: Default::default(), fsr: false, mods: Mods::NONE, seen: 0, buttons: 0 };
        let c = Choice { lines_value: 1080, wide_value: true, smooth: true, full_screen: true, aniso: 8, fps: 4, menu_hint: false, updates: false, font_value: 8, font_scope: [false, true, false], shortcuts: [0; SHORTCUTS.len()], smooth_value: 144, vsync: true, volumes: [0, 50, 100, 10], japanese_value: true, language: 3, hd: true, shadows_value: true, shadow: ffx_engine::shadows::Choice { on_characters: true, of_characters: false, of_scenery: false, force: 2 }, fsr: true, mods: Mods { encounters: 0, sensor: true, ap_all: true, damage: 150, defense: 200, ap: 1000, enemies: 50, enemy_hp: 500, detailed: true, skip_value: true, speed: 200, fast_music: false, fast_cut: true, buttons_value: BTN_L3, text_speed: 25, gil: 300, cheats: [true, false, true, false, false, true, true, true, true] }, seen: 10303, buttons: 3 };
        assert_eq!(Choice::read_data(&c.text_value(), d), c);
        // Damaged file: bounds respected, the rest ignored.
        assert_eq!(Choice::read_data("resolution=99999\nanisotropy=5\nwidescreen=oui\n???", d), Choice { lines_value: 4320, aniso: 4, ..d });
        for (lu, guard_value) in [(1, 416), (2, 720), (4, 1440), (99, 416), (720, 720), (960, 960), (1200, 1200)] { assert_eq!(Choice::read_data(&format!("resolution={lu}"), d).lines_value, guard_value); }
        assert_eq!([(false, 416), (true, 416), (false, 480), (true, 480), (false, 1080), (true, 720), (true, 1080), (true, 2160), (false, 960), (false, 1920)].map(|(g, l)| size_value(g, l)),
            [[512, 416], [684, 416], [640, 480], [854, 480], [1440, 1080], [1280, 720], [1920, 1080], [3840, 2160], [1280, 960], [2560, 1920]]);
        let old = Choice::read_data("mod_enemies=200", d).mods;
        assert_eq!((old.enemies, old.enemy_hp), (200, 200));
        assert_eq!(Choice::read_data("mod_speed=0\nmod_damage=7\nmod_enemies=1000\nmod_encounters=7\nmod_buttons=9", d), d);
        assert_eq!([(720, false), (720, true), (1080, true), (416, true), (960, true), (2160, true)].map(|(lines_value, fsr)| Choice { lines_value, fsr, ..d }.lines_scene()), [720, 480, 720, 416, 720, 1440]);
        assert_eq!(Choice::read_data("fps_counter=9", d).fps, 4);
        assert_eq!(["frame_rate=60", "frame_rate=144", "frame_rate=60\nvsync=0", "frame_rate=1000\nvsync=1"].map(|t| Choice::read_data(t, d).vsync), [true, false, false, true]);
        for (lu, guard_value) in [(20, 0), (30, 30), (60, 60), (143, 120), (200, 1000), (1000, 1000)] { assert_eq!(Choice::read_data(&format!("frame_rate={lu}"), d).smooth_value, guard_value); }
        assert_eq!(Choice::read_data("font=99", d).font_value as usize, NAMES.len() - 1);
    }

    #[test]
    fn a_dream_does_not_end_the_skip_but_doubt_has_a_limit() {
        let t = std::time::Instant::now();
        let mut p = Passage::default();
        p.turn(BTN_CROSS, true, Scene::Play, t);
        assert!(p.turn(BTN_CROSS, true, Scene::Play, t + Passage::DELAY).1);
        for _ in 0..Passage::DOUBT - 1 { assert!(p.turn(0, true, Scene::Doubt, t).1); }
        assert!(!p.turn(0, true, Scene::Doubt, t).1);
    }

    #[test]
    fn held_cross_pass_scene() {
        use Scene::*;
        let t = std::time::Instant::now();
        let a = |ms| t + std::time::Duration::from_millis(ms);
        let mut p = Passage::default();
        // Short press, then held for one second.
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(0)), (BTN_CROSS, false));
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(990)), (BTN_CROSS, false));
        assert_eq!(p.turn(BTN_CROSS | BTN_L1, true, Play, a(1000)), (BTN_L1, true));
        // A waiting page: short presses, with releases between them.
        let seen_value: Vec<_> = (0..16).map(|k| p.turn(BTN_CROSS, true, Page, a(1100 + k)).0).collect();
        assert_eq!((seen_value.iter().filter(|b| **b != 0).count(), seen_value.windows(2).filter(|w| w[0] == 0 && w[1] != 0).count()), (4, 2));
        // Released: the skip goes on by itself, through a short gap, until the player really has control.
        assert_eq!(p.turn(0, true, Play, a(1200)), (0, true));
        assert_eq!([p.turn(0, true, Player, a(1201)), p.turn(0, true, Play, a(1202))], [(0, true); 2]);
        let n = (0..20).take_while(|k| p.turn(BTN_CROSS, true, Player, a(1300 + k)).1).count();
        assert_eq!(n as u32, Passage::CONTROL - 1);
        // Still held: hidden from the game, and the next scene is skipped too.
        assert_eq!(p.turn(BTN_CROSS, true, Player, a(1400)), (0, false));
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(1401)), (0, true));
        p = Passage::default();
        // Held since exploration or option off: nothing.
        assert_eq!([a(1500), a(9000)].map(|t| p.turn(BTN_CROSS, true, Player, t)), [(BTN_CROSS, false); 2]);
        assert_eq!([a(9100), a(19000)].map(|t| p.turn(BTN_CROSS, false, Play, t)), [(BTN_CROSS, false); 2]);
    }

    #[test]
    fn select_short_and_held() {
        let start = std::time::Instant::now();
        let at = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut k = SelectKey::default();
        // Short: nothing while it is down, then the game's button for a few pictures.
        assert_eq!([0, 200, 380].map(|t| k.turn(BTN_SELECT | BTN_L1, at(t))), [(BTN_L1, false); 3]);
        assert_eq!((0..6).filter(|i| k.turn(0, at(390 + i)).0 == BTN_SELECT).count(), 4);
        // Held: the menu, once, and the game sees nothing, even after the release.
        assert_eq!([1000, 1390, 1400, 1420, 9000].map(|t| k.turn(BTN_SELECT, at(t))), [(0, false), (0, false), (0, true), (0, false), (0, false)]);
        assert_eq!([9010, 9020].map(|t| k.turn(0, at(t))), [(0, false); 2]);
    }

    fn plain() -> Choice { Choice { lines_value: 416, wide_value: false, smooth: false, full_screen: false, aniso: 1, fps: 0, menu_hint: true, updates: true, font_value: 0, font_scope: [true; 3], shortcuts: [0; SHORTCUTS.len()], smooth_value: 0, vsync: false, volumes: [100; 4], japanese_value: false, language: 0, hd: false, shadows_value: false, shadow: Default::default(), fsr: false, mods: Mods::NONE, seen: 0, buttons: 0 } }

    #[test]
    fn combination_speed() {
        crate::ui_text::FORCED.set(Some(Language::English));
        let now = std::time::Instant::now();
        let base = Choice { shortcuts: [0; SHORTCUTS.len()], mods: Mods { speed: 200, ..Mods::NONE }, ..Choice::read_data("", plain()) };
        assert_eq!(base.mods.buttons_name(), "\u{e003} \u{e008}");
        let (none, speed) = (None, Some(Fired::Speed));
        let mut d = Trigger::default();
        // Square, then R2: only once while held; releasing R2 first does not give Square back to the game.
        let next_here = [BTN_SQUARE, BTN_SQUARE | BTN_R2 | BTN_L1, BTN_SQUARE | BTN_R2, BTN_SQUARE, 0, BTN_SQUARE | BTN_R2].map(|b| d.turn(b, &base, now));
        assert_eq!(next_here, [(BTN_SQUARE, none), (BTN_L1, speed), (0, none), (0, none), (0, none), (0, speed)]);
        // Option off: nothing; single button: the game always sees it.
        let mut d = Trigger::default();
        assert_eq!(d.turn(BTN_SQUARE | BTN_R2, &Choice { mods: Mods::NONE, ..base }, now), (BTN_SQUARE | BTN_R2, none));
        let only = Choice { mods: Mods { buttons_value: BTN_L3, ..base.mods }, ..base };
        assert_eq!([BTN_L3, BTN_L3, 0, BTN_L3].map(|b| d.turn(b, &only, now)), [(BTN_L3, speed), (BTN_L3, none), (0, none), (BTN_L3, speed)]);
    }

    #[test]
    fn shortcuts_of_the_player() {
        let now = std::time::Instant::now();
        let fsr = SHORTCUTS.iter().position(|n| *n == "fsr").unwrap();
        // Kept in the settings file, without the buttons that are not allowed.
        let c = Choice::read_data(&format!("shortcut_fsr={}\nshortcut_quick_load={}\nshortcut_unknown=3\n", BTN_L1 | BTN_R3 | BTN_START, BTN_L2 | BTN_R2), plain());
        assert_eq!((c.shortcuts[fsr], c.shortcuts[QUICK_LOAD]), (BTN_L1 | BTN_R3, BTN_L2 | BTN_R2));
        assert_eq!(Choice::read_data(&c.text_value(), plain()).shortcuts, c.shortcuts);
        let mut d = Trigger::default();
        assert_eq!([BTN_L1, BTN_L1 | BTN_R3, BTN_L1 | BTN_R3, 0].map(|b| d.turn(b, &c, now)), [(BTN_L1, None), (0, Some(Fired::Action(fsr))), (0, None), (0, None)]);
        // Loading: held for one second; released too soon, nothing happens.
        let at = |ms: u64| now + std::time::Duration::from_millis(ms);
        let both = BTN_L2 | BTN_R2;
        assert_eq!([(both, 0), (both, 900), (0, 950), (both, 1000), (both, 1900), (both, 2010), (both, 9000)].map(|(b, t)| d.turn(b, &c, at(t)).1),
            [Some(Fired::Hold), None, None, Some(Fired::Hold), None, Some(Fired::Action(QUICK_LOAD)), None]);
        assert!(collide(BTN_L1, BTN_L1 | BTN_R3) && collide(both, both) && !collide(BTN_L1 | BTN_R1, BTN_L1 | BTN_R3) && !collide(0, both));
    }
}
