//! Player menu (SELECT held, or F2): tabs on the left, lines on the right. The game is stopped while it is open; the engine redraws the same
//! scene behind it at each change.
use crate::{captures, import_saves, menu_help, news, save_states, self_update, launcher::font, settings::{self, choice, collide, corners, rule, size_value, Choice, Mods, QUICK_LOAD, SHORTCUTS, FRAME_RATES}, ui_text::{self, pick}};
use ffx_assets::voices;
use ffx_engine::{map::Image, sharp_font::{self, NAMES}};
use ps2_rt::frontend::{BTN_BOTTOM, BTN_CROSS, BTN_RIGHT, BTN_LEFT, BTN_TOP, BTN_L1, BTN_R1, BTN_ROUND, BTN_SELECT, BTN_SQUARE, BTN_START};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use ffx_rewritten::mods;

const L: usize = 960;
const H: usize = 720;
/// Frame, column of the tabs, first line, line pitch, visible lines.
const FRAME: [usize; 4] = [20, 24, 920, 672];
const COLUMN: usize = 248;
const TOP: usize = 112;
/// Letter heights: help sentence (two lines at most), buttons at the bottom.
const HELP: f32 = 20.0;
const HINT: f32 = 18.0;
const STEP: usize = 50;
/// Height of a tab: eight of them, the version and the preview of a save fit in the column.
const TAB_STEP: usize = 45;
/// Height of the installed version, in the column of the tabs.
const VERSION_ROW: usize = 36;
const VISIBLE: usize = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab { Part, States, Graphics, Interface, Audio, Mods, Help, Update }

/// Lines of the same family, folded under one line. One family is open at a time.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Group { Quality, Shadows, Font, Difficulty, Tempo, Cheats, Sigils }

impl Group {
    fn lines(self) -> Vec<Line> {
        use Line::*;
        match self {
            Group::Quality => vec![Outlines, Textures, Fsr, Pack],
            Group::Shadows if choice().shadows_value => vec![Shadows, ShadowsOnCharacters, ShadowsCharacters, ShadowsScenery, ShadowsForce],
            Group::Shadows => vec![Shadows],
            Group::Font => (0..3).map(FontScope).collect(),
            Group::Difficulty => vec![Enemies, EnemyHp, Damage, Defense, Encounters, Sensor],
            Group::Tempo if choice().mods.speed != 100 => vec![Speed, SpeedMusic, SpeedEffects, Buttons, TextSpeed, Skip],
            Group::Tempo => vec![Speed, Buttons, TextSpeed, Skip],
            Group::Cheats => [Gil, Ap, ApAll].into_iter().chain((0..Mods::NONE.cheats.len()).map(Cheat)).collect(),
            Group::Sigils => (0..SIGILS).map(Sigil).collect(),
        }
    }

    /// What the closed line says: what differs from the original game.
    fn summary(self) -> String {
        let (c, none) = (choice(), Mods::NONE);
        let on = |v: bool| pick(if v { ["Oui", "Yes", "Ja", "Sì", "Sí"] } else { ["Non", "No", "Nein", "No", "No"] }).to_string();
        let changed = match self {
            Group::Quality => return String::new(),
            Group::Shadows => return on(c.shadows_value),
            Group::Sigils => return format!("{} / {SIGILS}", mods::SIGILS_OWNED.load(Relaxed).count_ones()),
            Group::Font => return format!("{} / 3", c.font_scope.iter().filter(|v| **v).count()),
            Group::Difficulty => [c.mods.enemies != none.enemies, c.mods.enemy_hp != none.enemy_hp, c.mods.damage != none.damage, c.mods.defense != none.defense, c.mods.encounters != none.encounters, c.mods.sensor].iter().filter(|v| **v).count(),
            Group::Cheats => [c.mods.gil != none.gil, c.mods.ap != none.ap, c.mods.ap_all].iter().filter(|v| **v).count() + c.mods.cheats.iter().filter(|v| **v).count(),
            Group::Tempo => [c.mods.speed != none.speed, c.mods.text_speed != none.text_speed, c.mods.skip_value].iter().filter(|v| **v).count(),
        };
        match changed {
            0 => pick(["Origine", "Original", "Original", "Originale", "Original"]).into(),
            1 => pick(["1 modifié", "1 changed", "1 geändert", "1 modificato", "1 cambiado"]).into(),
            n => pick(["{n} modifiés", "{n} changed", "{n} geändert", "{n} modificati", "{n} cambiados"]).replace("{n}", &n.to_string()),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Line {
    /// Family of lines, open or closed.
    Family(Group),
    Resume, FastSave, ChargeFast, Restart, Quit,
    /// Download of a newer version, then its installation.
    Update,
    NewState,
    /// Number of a save present.
    State(usize),
    Pcsx2(PathBuf),
    /** Where the font applies. */ FontScope(usize), Resolution, Fsr, Format, Outlines, Shadows, ShadowsOnCharacters, ShadowsCharacters, ShadowsScenery, ShadowsForce, Textures, Pack, Smooth, Vsync, FullScreen, Measurement,
    FontValue, Fps, MenuHint, Updates, /** Sound while the game is sped up. */ SpeedMusic, SpeedEffects, ControllerButtons,
    /// General, music, sound effects, voices.
    Volume(usize),
    LanguageValue,
    /// Language of the game's texts (language packs).
    TextLanguage,
    DetailedModels, Encounters, Sensor, Enemies, EnemyHp, Damage, Defense, Ap, ApAll, Gil, TextSpeed, /** Index in `Mods::cheats`. */ Cheat(usize), /** Sigil to give: bit in `mods::SIGILS_OWNED`. */ Sigil(usize), Skip, Speed, Buttons,
    /// Folder of the memory card.
    SavesFolder,
    /// Saves of other versions of the game.
    ImportSave,
    /// Page of the captured monsters.
    Captures,
    /// Page of the help.
    Topic(usize),
    /// Page of the shortcuts; there: an action that has buttons, the line that adds one, an action to choose.
    Shortcuts, Shortcut(usize), AddShortcut, Action(usize),
    /// Reminder: nothing to change.
    Help(&'static str, &'static str),
}

/// The page of the shortcuts: those that exist, or the choice of an action.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ShortcutPage { List, Choose }

/// Line of the menu that the shortcut number `k` works.
fn shortcut_line(k: usize) -> Line {
    use Line::*;
    match k {
        0 => FastSave, 1 => ChargeFast, 2 => FullScreen, 3 => Resolution, 4 => Format, 5 => Smooth, 6 => Fps, 7 => Fsr, 8 => Outlines, 9 => Textures, 10 => Pack,
        11 => Shadows, 12 => ShadowsOnCharacters, 13 => ShadowsCharacters, 14 => ShadowsScenery, 15 => ShadowsForce, 16 => TextLanguage, 17 => LanguageValue, 18 => FontValue,
        19..=22 => Volume(k - 19), 23 => DetailedModels, 24 => Encounters, 25 => Sensor, 26 => Enemies, 27 => EnemyHp, 28 => Damage, 29 => Defense, 30 => Ap, 31 => ApAll, 32 => Gil,
        _ => Cheat(k - 33),
    }
}

/// What Cross does on a save.
/// Next (or previous) value of a list, looping; the first one if the current value is not in it.
fn next_in(values: &[u16], current: u16, notch: &dyn Fn(usize, usize) -> usize) -> u16 {
    values[notch(values.iter().position(|&n| n == current).unwrap_or(0), values.len())]
}

/// Percentage shown as a multiplier: 150 -> « × 1.5 ».
fn times(percent: u16) -> String { if percent % 100 == 0 { format!("× {}", percent / 100) } else { format!("× {}.{}", percent / 100, format!("{:02}", percent % 100).trim_end_matches('0')) } }

/// Name and explanation of a cheat, in the order of `Mods::cheats`.
fn cheat(k: usize) -> (&'static str, &'static str) {
    match k {
        0 => (pick(["Équipe invincible", "Invincible party", "Unbesiegbare Gruppe", "Squadra invincibile", "Equipo invencible"]),
            pick(["L'équipe ne perd plus de PV en combat.", "The party loses no HP in battle.", "Die Gruppe verliert im Kampf keine HP.", "La squadra non perde PV in battaglia.", "El equipo no pierde PV en combate."])),
        1 => (pick(["PM illimités", "Unlimited MP", "Unbegrenzte MP", "PM illimitati", "PM ilimitados"]),
            pick(["En combat, les magies ne coûtent rien.", "In battle, spells cost nothing.", "Im Kampf kosten Zauber nichts.", "In battaglia le magie non costano nulla.", "En combate, las magias no cuestan nada."])),
        2 => (pick(["Overdrive toujours prêt", "Overdrive always ready", "Ekstase immer bereit", "Turbo sempre pronta", "Turbo siempre listo"]),
            pick(["La jauge de l'équipe et des chimères reste pleine.", "The gauge of the party and aeons stays full.", "Die Leiste von Gruppe und Bestia bleibt voll.", "La barra di squadra ed Eoni resta piena.", "La barra del equipo y los eones sigue llena."])),
        3 => (pick(["Objets rares", "Rare items", "Seltene Items", "Oggetti rari", "Objetos raros"]),
            pick(["Un ennemi qui laisse un objet laisse toujours le rare.", "An enemy that drops an item always drops the rare one.", "Lässt ein Gegner ein Item fallen, dann das seltene.", "Se un nemico lascia un oggetto, è quello raro.", "Si un enemigo suelta un objeto, es el raro."])),
        4 => (pick(["Foudre : une seule esquive", "Lightning: dodge once", "Blitze: einmal ausweichen", "Fulmini: ne basta uno", "Rayos: basta con uno"]),
            pick(["Évite un éclair : toutes les récompenses sont gagnées.", "Dodge one bolt: every reward is earned.", "Ein Blitz genügt für alle Belohnungen.", "Schiva un fulmine: ottieni tutti i premi.", "Esquiva un rayo y ganas todos los premios."])),
        5 => (pick(["Papillons sans chrono", "Butterflies: no timer", "Falter ohne Zeitlimit", "Farfalle senza tempo", "Mariposas sin tiempo"]),
            pick(["Macalania : le temps de la chasse ne s'écoule plus.", "Macalania: the time of the hunt stands still.", "Macalania: Die Zeit der Jagd bleibt stehen.", "Macalania: il tempo della caccia si ferma.", "Macalania: el tiempo de la caza se detiene."])),
        6 => (pick(["Chocobos : course facile", "Chocobos: easy race", "Chocobos: leichtes Rennen", "Chocobo: corsa facile", "Chocobos: carrera fácil"]),
            pick(["Un ballon retire 60 s et les oiseaux ne coûtent rien.", "A balloon takes 60 s off and birds cost nothing.", "Ein Ballon zieht 60 s ab, Vögel kosten nichts.", "Un palloncino toglie 60 s, gli uccelli non contano.", "Un globo quita 60 s y los pájaros no cuestan."])),
        7 => (pick(["Blitzball : prix de Wakka", "Blitzball: Wakka's prizes", "Blitzball: Wakkas Preise", "Blitzball: premi di Wakka", "Blitzbol: premios de Wakka"]),
            pick(["Rouleaux et Sceau de Jupiter proposés vite, gagnés dès la 3e place.", "His reels and Jupiter Sigil come up soon; third place is enough.", "Seine Walzen und das Jupiter-Siegel gibt es bald, ab Platz 3.", "Rulli e Sigillo di Giove arrivano presto: basta il 3° posto.", "Sus rodillos y el sello de Júpiter salen pronto: basta ser 3.º"])),
        _ => (pick(["Al Bhed traduit", "Al Bhed translated", "Al Bhed übersetzt", "Al Bhed tradotto", "Al Bhed traducido"]),
            pick(["Tout se lit sans les manuels, qui restent à trouver.", "Read it all without the primers, which are still to be found.", "Alles lesbar, auch ohne die Lexika. Sie bleiben zu finden.", "Si legge tutto senza i manuali, ancora da trovare.", "Se lee todo sin los manuales, que siguen por encontrar."])),
    }
}

/// Sigils of the celestial weapons.
const SIGILS: usize = 7;

/// Name of a sigil, and whose weapon it completes, in the order of the game's key items.
fn sigil(k: usize) -> (&'static str, &'static str) {
    let of = |name: &'static str| match name {
        "Tidus" => pick(["Complète l'arme ultime de Tidus.", "Completes the celestial weapon of Tidus.", "Vollendet die Solaris-Waffe von Tidus.", "Completa l'arma finale di Tidus.", "Completa el arma final de Tidus."]),
        "Yuna" => pick(["Complète l'arme ultime de Yuna.", "Completes the celestial weapon of Yuna.", "Vollendet die Solaris-Waffe von Yuna.", "Completa l'arma finale di Yuna.", "Completa el arma final de Yuna."]),
        "Auron" => pick(["Complète l'arme ultime d'Auron.", "Completes the celestial weapon of Auron.", "Vollendet die Solaris-Waffe von Auron.", "Completa l'arma finale di Auron.", "Completa el arma final de Auron."]),
        "Kimahri" => pick(["Complète l'arme ultime de Kimahri.", "Completes the celestial weapon of Kimahri.", "Vollendet die Solaris-Waffe von Kimahri.", "Completa l'arma finale di Kimahri.", "Completa el arma final de Kimahri."]),
        "Wakka" => pick(["Complète l'arme ultime de Wakka.", "Completes the celestial weapon of Wakka.", "Vollendet die Solaris-Waffe von Wakka.", "Completa l'arma finale di Wakka.", "Completa el arma final de Wakka."]),
        "Lulu" => pick(["Complète l'arme ultime de Lulu.", "Completes the celestial weapon of Lulu.", "Vollendet die Solaris-Waffe von Lulu.", "Completa l'arma finale di Lulu.", "Completa el arma final de Lulu."]),
        _ => pick(["Complète l'arme ultime de Rikku.", "Completes the celestial weapon of Rikku.", "Vollendet die Solaris-Waffe von Rikku.", "Completa l'arma finale di Rikku.", "Completa el arma final de Rikku."]),
    };
    match k {
        0 => (pick(["Sceau Solaire", "Sun Sigil", "Sonnensiegel", "Sigillo del Sole", "Sello del Sol"]), of("Tidus")),
        1 => (pick(["Sceau Lunaire", "Moon Sigil", "Mondsiegel", "Sigillo della Luna", "Sello de la Luna"]), of("Yuna")),
        2 => (pick(["Sceau de Saturne", "Saturn Sigil", "Saturn-Siegel", "Sigillo di Saturno", "Sello de Saturno"]), of("Kimahri")),
        3 => (pick(["Sceau de Jupiter", "Jupiter Sigil", "Jupiter-Siegel", "Sigillo di Giove", "Sello de Júpiter"]), of("Wakka")),
        4 => (pick(["Sceau de Mercure", "Mercury Sigil", "Merkur-Siegel", "Sigillo di Mercurio", "Sello de Mercurio"]), of("Rikku")),
        5 => (pick(["Sceau de Mars", "Mars Sigil", "Mars-Siegel", "Sigillo di Marte", "Sello de Marte"]), of("Auron")),
        _ => (pick(["Sceau de Vénus", "Venus Sigil", "Venus-Siegel", "Sigillo di Venere", "Sello de Venus"]), of("Lulu")),
    }
}

fn actions() -> [&'static str; 3] {
    [pick(["Charger", "Load", "Laden", "Carica", "Cargar"]), pick(["Remplacer", "Replace", "Ersetzen", "Sostituisci", "Reemplazar"]), pick(["Supprimer", "Delete", "Löschen", "Elimina", "Borrar"])]
}

/// Sentence that shows the chosen font, and its size.
fn sample() -> &'static str {
    pick(["Redonne 200 HP à un allié. 0123456789", "Restores 200 HP to one ally. 0123456789", "Heilt 200 HP eines Gefährten. 0123456789", "Ridà 200 PV a un alleato. 0123456789", "Restaura 200 PV a un aliado. 0123456789"])
}
const SAMPLE_PIXELS: f32 = 28.0;

/// Baseline of the first line of the help sentence.
/// "Version 1.3.3": the same word in the five languages, but for one letter.
fn installed() -> String { format!("{} {}", pick(["Version", "Version", "Version", "Versione", "Versión"]), crate::update::VERSION) }
const HELP_TOP: usize = TOP + VISIBLE * STEP + 48;

/// A sentence cut between words, in lines of `room` pixels.
fn wrap(t: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in t.split(' ') {
        let last = lines.last_mut().unwrap();
        let longer = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
        if last.is_empty() || font::text_width(&longer, HELP, false) as usize <= room { *last = longer } else { lines.push(word.into()) }
    }
    lines
}

/// L1 and R1.
const SHOULDERS: &str = "\u{e005} \u{e006}";
/// Same buttons, or the arrows: they turn the places.
const PLACES_KEYS: &str = "\u{2039} \u{203a}";
/// Letter height of the headings of the help.
const HEADING: f32 = 22.0;
/// Room for the page, above the buttons.
const PAGE_BOTTOM: usize = FRAME[1] + FRAME[3] - 56;

/// Texts of a page of the help: place (from the left margin, baseline), text, true for a heading.
fn lay_out(p: &menu_help::Topic, room: usize) -> Vec<(usize, usize, String, bool)> {
    let (mut out, mut y) = (Vec::new(), TOP + 24);
    for (heading, text) in &p.items {
        out.push((0, y, heading.to_string(), true));
        // Buttons: what they do is beside them. Elsewhere the text is under its heading.
        if p.buttons { out.push((176, y, text.to_string(), false)); y += STEP - 4; continue; }
        for line in wrap(text, room - 2) { y += 27; out.push((0, y, line, false)); }
        y += 44;
    }
    out
}

/// Small drawing of a tab, 22 pixels wide.
fn icon(b: &mut [u8], tab: Tab, x: usize, y: usize, c: [u8; 4]) {
    let mut bar = |dx: usize, dy: usize, w: usize, h: usize, r: f32| font::fill_rounded(b, L, H, x + dx, y + dy, w, h, r, c);
    match tab {
        // A pad: body and two grips.
        Tab::Part => { bar(0, 4, 22, 11, 5.0); bar(0, 9, 7, 10, 3.0); bar(15, 9, 7, 10, 3.0); }
        // Stacked saves.
        Tab::States => for k in 0..3 { bar(1, 1 + 7 * k, 20, 5, 2.0); },
        // A screen on its foot.
        Tab::Graphics => { bar(0, 1, 22, 14, 3.0); bar(9, 15, 4, 3, 0.0); bar(5, 18, 12, 3, 1.0); }
        // Lines of text.
        Tab::Interface => for (k, w) in [22, 15, 19, 10].into_iter().enumerate() { bar(0, 1 + 5 * k, w, 3, 1.0); },
        // Sound level.
        Tab::Audio => for (k, h) in [8, 14, 20, 12, 6].into_iter().enumerate() { bar(1 + 4 * k, 11 - h / 2, 3, h, 1.0); },
        // Four tiles.
        Tab::Mods => for k in 0..4 { bar(1 + 11 * (k % 2), 1 + 11 * (k / 2), 9, 9, 2.0); },
        // An arrow down to a tray.
        Tab::Update => { bar(9, 1, 4, 8, 0.0); for k in 0..5 { bar(5 + k, 8 + k, 12 - 2 * k, 2, 0.0); } bar(2, 17, 18, 3, 1.0); }
        // A directional cross.
        Tab::Help => { font::trace_text(b, L, H, x as f32 + 4.0, y as f32 + 20.0, "?", c, 26.0, true); }
    }
}

/// What the caller must do after a key press.
#[derive(Clone, PartialEq, Debug)]
pub enum NextValue { NothingValue, Redraw, FullScreen, /** Measure the speed of the graphics card. */ Measurement, Close, /** Back to the first logo. */ Restart, QuitValue, /** Number of the state to write. */ Record(usize), /** State to resume: the game restarts from it. */ Charge(PathBuf), /** Install the downloaded update and leave. */ Install }

pub struct Menu {
    window: bool, tab_value: usize,
    /// Opened from the logos or the title screen: there is no game to lose yet.
    title: bool,
    /// Chosen line; `None`: the choice is still on the tabs.
    here_value: Option<usize>,
    /// Family whose lines are shown.
    open: Option<Group>,
    device: menu_help::Device,
    /// Page of the help being read.
    page: Option<usize>,
    captures: Option<captures::View>,
    /// Only the news of this version, for a player who last saw those of this one.
    pub news: Option<u32>,
    first_data: usize, before_value: u16,
    /// Turns since the press: a held arrow repeats.
    held_value: u32,
    /// Saves: what Cross does, index in `actions()`.
    action: usize,
    /// An action that erases something waits for a second press.
    confirm: bool,
    /// What the "Measure the speed" line shows.
    pub measurement: String,
    /// Combination being entered: true as soon as everything has been released, buttons seen since.
    entry_value: Option<(bool, u16)>,
    /// Shortcut whose buttons are being entered; `None`: those of the speed.
    entry_for: Option<usize>,
    /// The buttons just entered are already used: by what.
    refused: Option<&'static str>,
    shortcuts: Option<ShortcutPage>,
    states: Vec<save_states::State>, pcsx2: Vec<PathBuf>,
    preview: Option<(Line, Option<save_states::Thumbnail>)>,
}

impl Menu {
    /// `window`: full screen makes sense (computer). `before_value`: buttons already pressed, to ignore until their release.
    pub fn new_value(window: bool, before_value: u16, title: bool) -> Menu {
        Menu { window, title, tab_value: 0, here_value: Some(0), open: None, page: None, captures: None, news: None, device: menu_help::Device::here(window), first_data: 0, before_value, held_value: 0, action: 0, confirm: false, entry_for: None, refused: None, shortcuts: None, entry_value: None, measurement: String::new(), states: save_states::list_value(), pcsx2: save_states::pcsx2_list(), preview: None }
    }

    fn tabs(&self) -> Vec<(Tab, &'static str)> {
        use Tab::*;
        let mut tabs = vec![(Part, pick(["Partie", "Game", "Spiel", "Partita", "Partida"])), (States, pick(["Sauvegardes", "Saves", "Spielstände", "Salvataggi", "Guardado"])), (Graphics, pick(["Graphismes", "Graphics", "Grafik", "Grafica", "Gráficos"])),
            (Interface, pick(["Interface", "Interface", "Anzeige", "Interfaccia", "Interfaz"])), (Audio, pick(["Audio", "Audio", "Audio", "Audio", "Audio"])), (Mods, "Mods"), (Help, pick(["Aide", "Help", "Hilfe", "Aiuto", "Ayuda"]))];
        // Last, and only while a newer version waits.
        if crate::update::newer().is_some() || self_update::offered().is_some() { tabs.push((Update, pick(["Mise à jour", "Update", "Update", "Update", "Actualizar"]))); }
        tabs
    }

    fn lines_value(&self) -> Vec<Line> {
        // An action keeps its line while its buttons are being entered.
        let bound = |k: usize| choice().shortcuts[k] != 0 || self.entry_value.is_some() && self.entry_for == Some(k);
        let all = 0..SHORTCUTS.len();
        match self.shortcuts {
            Some(ShortcutPage::List) => return all.filter(|&k| bound(k)).map(Line::Shortcut).chain([Line::AddShortcut]).collect(),
            Some(ShortcutPage::Choose) => return all.filter(|&k| !bound(k) && (self.window || shortcut_line(k) != Line::FullScreen)).map(Line::Action).collect(),
            None => {}
        }
        self.closed_lines().into_iter().flat_map(|l| match l {
            Line::Family(g) if self.open == Some(g) => std::iter::once(l).chain(g.lines()).collect(),
            l => vec![l],
        }).collect()
    }

    /// The most used first; what goes together is in one family.
    fn closed_lines(&self) -> Vec<Line> {
        use Line::*;
        match self.tabs()[self.tab_value].0 {
            Tab::Part => {
                let mut l = if self.title { vec![ChargeFast, Resume] } else { vec![Resume, FastSave, ChargeFast] };
                l.extend([Shortcuts, Restart, Quit]);
                l
            }
            Tab::States if self.title && self.states.len() + self.pcsx2.len() > 0 => self.states.iter().map(|e| State(e.k)).chain(self.pcsx2.iter().cloned().map(Pcsx2)).collect(),
            Tab::States => std::iter::once(NewState).chain(self.states.iter().map(|e| State(e.k))).chain(self.pcsx2.iter().cloned().map(Pcsx2)).collect(),
            Tab::Graphics => {
                let mut l = vec![Resolution];
                if self.window { l.push(FullScreen); }
                l.extend([Format, Smooth, Vsync, Family(Group::Quality), Family(Group::Shadows), Measurement]);
                l
            }
            Tab::Interface => {
                let mut l = vec![TextLanguage, ControllerButtons, FontValue];
                if choice().font_value > 0 { l.push(Family(Group::Font)); }
                l.extend([Fps, MenuHint, Updates]);
                if !cfg!(target_os = "android") { l.push(SavesFolder); }
                l.push(ImportSave);
                l
            }
            Tab::Audio => (0..4).map(Volume).chain([LanguageValue]).collect(),
            Tab::Mods => vec![DetailedModels, Family(Group::Difficulty), Family(Group::Tempo), Family(Group::Cheats), Family(Group::Sigils), Captures],
            Tab::Update => {
                let mut l = if self_update::offered().is_some() { vec![Update] } else { Vec::new() };
                if let Some(v) = self_update::offered().or_else(crate::update::newer) { l.push(Help(pick(["Nouvelle version", "New version", "Neue Version", "Nuova versione", "Versión nueva"]), v)); }
                l.push(Help(pick(["Version installée", "Installed version", "Installierte Version", "Versione installata", "Versión instalada"]), crate::update::VERSION));
                if self_update::offered().is_none() { l.push(Help(pick(["À télécharger sur", "Download it from", "Download unter", "Da scaricare su", "Descárgala en"]), "github.com/mugigi/OpenFayth")); }
                l
            }
            Tab::Help => (0..menu_help::topics(self.device).len()).map(Topic).collect(),
        }
    }

    fn change_tab(&mut self, step: usize) -> NextValue {
        let n = self.tabs().len();
        self.tab_value = (self.tab_value + step) % n;
        (self.first_data, self.confirm, self.action, self.open, self.page, self.captures, self.shortcuts, self.refused) = (0, false, 0, None, None, None, None, None);
        if self.here_value.is_some() { self.here_value = Some(0); }
        NextValue::Redraw
    }

    /// One turn: `buttons` pressed at this moment.
    pub fn button_value(&mut self, buttons: u16) -> NextValue {
        const ARROWS: u16 = BTN_TOP | BTN_BOTTOM | BTN_LEFT | BTN_RIGHT;
        self.held_value = if buttons & ARROWS != 0 && buttons == self.before_value { self.held_value + 1 } else { 0 };
        let repeat = if self.held_value >= 24 && self.held_value % 6 == 0 { buttons & ARROWS } else { 0 };
        let new_data = buttons & !self.before_value | repeat;
        self.before_value = buttons;
        let press_value = |b: u16| new_data & b != 0;
        if self.news.is_some() { return if press_value(BTN_CROSS | BTN_ROUND | BTN_START | BTN_SELECT) { NextValue::Close } else { NextValue::NothingValue }; }
        let n = self.tabs().len();
        if let Some((ready, seen_value)) = self.entry_value {
            if press_value(BTN_SELECT | BTN_START) { self.entry_value = None; self.stay_in_list(); return NextValue::Redraw; }
            let seen_value = if ready { seen_value | buttons & Mods::ALLOWED } else { 0 };
            self.entry_value = Some((ready || buttons == 0, seen_value));
            if buttons != 0 || seen_value == 0 { return NextValue::NothingValue; }
            self.entry_value = None;
            let mut c = choice();
            let mut others: Vec<(u16, String)> = (0..SHORTCUTS.len()).filter(|&k| Some(k) != self.entry_for).map(|k| (c.shortcuts[k], self.action_name(k))).collect();
            if self.entry_for.is_some() { others.push((c.mods.buttons_value, self.texts(&Line::Speed, false).0)); }
            if let Some((_, name)) = others.into_iter().find(|o| collide(o.0, seen_value)) {
                let taken = pick(["Trop proche des boutons de : {n}. Choisissez-en d'autres.", "Too close to the buttons of: {n}. Pick others.", "Zu ähnlich den Tasten von: {n}. Andere wählen.", "Troppo simile ai tasti di: {n}. Scegline altri.", "Muy parecido a los botones de: {n}. Elige otros."]);
                self.refused = Some(taken.replace("{n}", &name).leak());
                self.stay_in_list();
                return NextValue::Redraw;
            }
            match self.entry_for { Some(k) => c.shortcuts[k] = seen_value, None => c.mods.buttons_value = seen_value }
            rule(c);
            return NextValue::Redraw;
        }
        if press_value(BTN_SELECT | BTN_START) { return NextValue::Close; }
        // Inside a place, L1 and R1 go to the next one; on the list they change tab as everywhere.
        if let Some(view) = self.captures.as_mut().filter(|v| v.in_place() || new_data & (BTN_L1 | BTN_R1) == 0) {
            return match view.press(new_data) {
                captures::Next::Nothing => NextValue::NothingValue,
                captures::Next::Redraw => NextValue::Redraw,
                captures::Next::Close => { self.captures = None; NextValue::Redraw }
            };
        }
        if press_value(BTN_L1) { return self.change_tab(n - 1); }
        if press_value(BTN_R1) { return self.change_tab(1); }
        let Some(here_value) = self.here_value else {
            if press_value(BTN_ROUND) { return NextValue::Close; }
            if press_value(BTN_TOP) { return self.change_tab(n - 1); }
            if press_value(BTN_BOTTOM) { return self.change_tab(1); }
            if press_value(BTN_RIGHT | BTN_CROSS) { self.here_value = Some(0); return NextValue::Redraw; }
            return NextValue::NothingValue;
        };
        if let Some(page) = self.page {
            let n = menu_help::topics(self.device).len();
            // Up and down turn the pages; the list follows.
            let page = if press_value(BTN_ROUND | BTN_CROSS | BTN_LEFT) { None } else if press_value(BTN_TOP) { Some((page + n - 1) % n) } else if press_value(BTN_BOTTOM | BTN_RIGHT) { Some((page + 1) % n) } else { return NextValue::NothingValue };
            (self.here_value, self.page) = (page.or(Some(here_value)), page);
            return NextValue::Redraw;
        }
        if new_data != 0 { self.refused = None; }
        if self.shortcuts.is_some() && press_value(BTN_ROUND | BTN_LEFT) {
            let list = self.shortcuts == Some(ShortcutPage::Choose);
            self.show_shortcuts(list.then_some(ShortcutPage::List), if list { Line::AddShortcut } else { Line::Shortcuts });
            return NextValue::Redraw;
        }
        if press_value(BTN_SQUARE) {
            if let Some(Line::Shortcut(k)) = self.lines_value().get(here_value) {
                let mut c = choice();
                c.shortcuts[*k] = 0;
                rule(c);
                self.stay_in_list();
                return NextValue::Redraw;
            }
        }
        if press_value(BTN_ROUND) {
            // Back: the question, then the open family, then the tabs.
            if !std::mem::take(&mut self.confirm) && !self.fold() { self.here_value = None; }
            return NextValue::Redraw;
        }
        let lines_value = self.lines_value();
        if press_value(BTN_TOP | BTN_BOTTOM) {
            let here_value = (here_value + if press_value(BTN_TOP) { lines_value.len() - 1 } else { 1 }) % lines_value.len();
            self.first_data = self.first_data.clamp((here_value + 1).saturating_sub(VISIBLE), here_value);
            (self.here_value, self.confirm, self.action) = (Some(here_value), false, 0);
            return NextValue::Redraw;
        }
        let (valid, right_value, left_value) = (press_value(BTN_CROSS), press_value(BTN_RIGHT | BTN_CROSS), press_value(BTN_LEFT));
        if !right_value && !left_value { return NextValue::NothingValue; }
        let mut c = choice();
        if self.change(&lines_value[here_value], &mut c, right_value) { rule(c); return NextValue::Redraw; }
        let notch = |i: usize, n: usize| if right_value { (i + 1) % n } else { (i + n - 1) % n };
        match &lines_value[here_value] {
            Line::Shortcuts if right_value => { self.show_shortcuts(Some(ShortcutPage::List), Line::AddShortcut); self.here_value = Some(0); self.first_data = 0; return NextValue::Redraw; }
            Line::AddShortcut => { self.show_shortcuts(Some(ShortcutPage::Choose), Line::Action(0)); return NextValue::Redraw; }
            Line::Action(k) | Line::Shortcut(k) => {
                (self.entry_for, self.entry_value) = (Some(*k), Some((false, 0)));
                self.show_shortcuts(Some(ShortcutPage::List), Line::Shortcut(*k));
                return NextValue::Redraw;
            }
            Line::FullScreen => return NextValue::FullScreen,
            Line::Family(g) if self.open == Some(*g) => { self.fold(); return NextValue::Redraw; }
            Line::Family(g) if right_value => { self.unfold(*g); return NextValue::Redraw; }
            Line::State(_) if !valid => { (self.action, self.confirm) = (notch(self.action, actions().len()), false); return NextValue::Redraw; }
            // To the left of a line without a value: back to the tabs.
            _ if left_value => { (self.here_value, self.confirm) = (None, false); return NextValue::Redraw; }
            // Not taken back: it could be one that the player has won.
            Line::Sigil(k) => {
                // Already there: nothing to ask. Otherwise a warning first, then a second press.
                if valid && mods::SIGILS_OWNED.load(Relaxed) >> k & 1 == 0 && self.confirmed(NextValue::Close) == NextValue::Close {
                    mods::SIGILS_TO_GIVE.fetch_or(1 << k, Relaxed);
                    mods::SIGILS_OWNED.fetch_or(1 << k, Relaxed);
                }
                return NextValue::Redraw;
            }
            Line::Captures => { self.captures = Some(captures::View::new(&c, VISIBLE)); return NextValue::Redraw; }
            Line::Topic(k) => { self.page = Some(*k); return NextValue::Redraw; }
            Line::SavesFolder => { if valid { import_saves::choose_folder(); } return NextValue::Redraw; }
            Line::ImportSave => { if valid { import_saves::run(); } return NextValue::Redraw; }
            _ if !valid => return NextValue::NothingValue,
            Line::Buttons => { (self.entry_for, self.entry_value) = (None, Some((false, 0))); return NextValue::Redraw; }
            Line::Measurement => return NextValue::Measurement,
            Line::Resume => return NextValue::Close,
            Line::Restart => return self.confirmed(NextValue::Restart),
            Line::Quit => return self.confirmed(NextValue::QuitValue),
            Line::Update => match self_update::state() {
                self_update::State::Downloading(_) => return NextValue::NothingValue,
                self_update::State::Ready => return self.confirmed(NextValue::Install),
                _ => { if self.confirmed(NextValue::Close) == NextValue::Close { self_update::download(); } return NextValue::Redraw; }
            },
            Line::FastSave | Line::NewState => return NextValue::Record(save_states::new_value()),
            Line::ChargeFast => return match self.states.first().map(|e| e.k) { Some(k) => self.load(save_states::file_value(k)), None => NextValue::NothingValue },
            Line::State(k) => {
                if self.action == 0 { return self.load(save_states::file_value(*k)); }
                let s = self.confirmed(match self.action { 1 => NextValue::Record(*k), _ => NextValue::NothingValue });
                if s == NextValue::NothingValue { self.delete_value(*k); return NextValue::Redraw; }
                return s;
            }
            Line::Pcsx2(p) => return self.load(p.clone()),
            _ => return NextValue::NothingValue,
        }
    }

    /// The next (or previous) value of a setting; false if this line is not one.
    fn change(&self, l: &Line, c: &mut Choice, right: bool) -> bool {
        // One notch to the right or left, looping.
        let notch = |i: usize, n: usize| if right { (i + 1) % n } else { (i + n - 1) % n };
        match l {
            Line::Resolution => {
                // Linux handheld: too weak for more than its screen shows.
                let all = settings::resolutions(settings::screen_lines(c.wide_value), c.lines_value, !self.window && !cfg!(target_os = "android"));
                c.lines_value = all[notch(all.iter().position(|&l| l == c.lines_value).unwrap_or(0), all.len())];
            }
            Line::Format => c.wide_value = !c.wide_value,
            Line::Outlines => c.smooth = !c.smooth,
            Line::Textures => c.aniso = 1 << notch(c.aniso.trailing_zeros() as usize, 5),
            Line::Pack => c.hd ^= true,
            Line::Shadows => c.shadows_value ^= true,
            Line::ShadowsOnCharacters => c.shadow.on_characters ^= true,
            Line::ShadowsCharacters => c.shadow.of_characters ^= true,
            Line::ShadowsScenery => c.shadow.of_scenery ^= true,
            Line::ShadowsForce => c.shadow.force = notch(c.shadow.force as usize, 3) as u8,
            Line::Fsr => c.fsr ^= true,
            Line::Vsync => c.vsync ^= true,
            Line::Smooth => c.smooth_value = FRAME_RATES[notch(FRAME_RATES.iter().position(|&n| n == c.smooth_value).unwrap_or(0), FRAME_RATES.len())],
            Line::ControllerButtons => c.buttons = notch(c.buttons as usize, ffx_engine::button_style::ALL.len()) as u8,
            Line::FontValue => c.font_value = notch(c.font_value as usize, sharp_font::count()) as u8,
            Line::FontScope(i) => c.font_scope[*i] ^= true,
            Line::MenuHint => c.menu_hint = !c.menu_hint,
            Line::Updates => c.updates = !c.updates,
            Line::Fps => c.fps = notch(c.fps as usize, corners().len()) as u8,
            Line::Volume(i) => c.volumes[*i] = if right { (c.volumes[*i] + 10).min(100) } else { c.volumes[*i].saturating_sub(10) },
            Line::TextLanguage => {
                let (disc, packs) = crate::settings::languages();
                if packs.is_empty() { return true; }
                // 0 (the disc), then each pack found.
                let ids: Vec<u8> = std::iter::once(0).chain(packs.iter().map(|l| l.id())).collect();
                let n = ids.len();
                let i = ids.iter().position(|&v| v == c.language && Some(v) != disc.map(|d| d.id())).unwrap_or(0);
                c.language = ids[(i + if right { 1 } else { n - 1 }) % n];
            }
            Line::LanguageValue if !voices::available() => return true,
            Line::LanguageValue => c.japanese_value = !c.japanese_value,
            Line::Encounters => c.mods.encounters = Mods::ENCOUNTERS[notch(Mods::ENCOUNTERS.iter().position(|&n| n == c.mods.encounters).unwrap_or(0), Mods::ENCOUNTERS.len())],
            Line::DetailedModels => c.mods.detailed = !c.mods.detailed,
            Line::Sensor => c.mods.sensor = !c.mods.sensor,
            Line::ApAll => c.mods.ap_all = !c.mods.ap_all,
            Line::TextSpeed => c.mods.text_speed = next_in(&Mods::TEXT_SPEEDS, c.mods.text_speed, &notch),
            Line::Gil => c.mods.gil = next_in(&Mods::MULTIPLIERS, c.mods.gil, &notch),
            Line::Cheat(k) => c.mods.cheats[*k] = !c.mods.cheats[*k],
            Line::Damage => c.mods.damage = next_in(&Mods::MULTIPLIERS, c.mods.damage, &notch),
            Line::Defense => c.mods.defense = next_in(&Mods::MULTIPLIERS, c.mods.defense, &notch),
            Line::Ap => c.mods.ap = next_in(&Mods::MULTIPLIERS, c.mods.ap, &notch),
            Line::Enemies => c.mods.enemies = next_in(&Mods::ENEMIES, c.mods.enemies, &notch),
            Line::EnemyHp => c.mods.enemy_hp = next_in(&Mods::ENEMY_HP, c.mods.enemy_hp, &notch),
            Line::SpeedMusic => c.mods.fast_music = !c.mods.fast_music,
            Line::SpeedEffects => c.mods.fast_cut = !c.mods.fast_cut,
            Line::Skip => c.mods.skip_value = !c.mods.skip_value,
            Line::Speed => c.mods.speed = Mods::SPEEDS[notch(Mods::SPEEDS.iter().position(|&n| n == c.mods.speed).unwrap_or(0), Mods::SPEEDS.len())],
            _ => return false,
        }
        true
    }

    /// Name of an action where nothing around it says what it belongs to.
    fn action_name(&self, k: usize) -> String {
        let line = shortcut_line(k);
        let name = self.texts(&line, false).0;
        let shadows = pick(["Ombres", "Shadows", "Schatten", "Ombre", "Sombras"]);
        match line {
            Line::Shadows => pick(["Ombres réalistes", "Realistic shadows", "Echte Schatten", "Ombre realistiche", "Sombras realistas"]).into(),
            Line::ChargeFast => pick(["Chargement rapide", "Quick load", "Schnellladen", "Caricamento rapido", "Carga rápida"]).into(),
            Line::ShadowsOnCharacters => pick(["Ombres sur les héros", "Shadows on characters", "Schatten auf Figuren", "Ombre sui personaggi", "Sombras en personajes"]).into(),
            Line::ShadowsForce => format!("{shadows} : {}", name.to_lowercase()),
            Line::Volume(_) => format!("Volume : {}", name.to_lowercase()),
            _ => name,
        }
    }

    /// Does what the buttons of the shortcut `k` ask for, without opening the menu; the sentence tells the player.
    pub fn shortcut(&mut self, k: usize, full_screen: bool) -> (NextValue, Option<String>) {
        let line = shortcut_line(k);
        match line {
            // Nothing to save yet.
            Line::FastSave => return (if self.title { NextValue::NothingValue } else { NextValue::Record(save_states::new_value()) }, None),
            Line::ChargeFast => return match self.states.first() {
                Some(e) => (NextValue::Charge(save_states::file_value(e.k)), None),
                None => (NextValue::NothingValue, Some(pick(["Aucune sauvegarde rapide", "No quick save yet", "Kein Schnellspeicherstand", "Nessun salvataggio rapido", "Ningún guardado rápido"]).into())),
            },
            Line::FullScreen => return (NextValue::FullScreen, None),
            _ => {}
        }
        let mut c = choice();
        // The arrows stop at the loudest; a button has to come back.
        match line {
            Line::Volume(i) if c.volumes[i] >= 100 => c.volumes[i] = 0,
            // None, or those of the game: what a button is for.
            Line::Encounters => c.mods.encounters = if c.mods.encounters == 0 { Mods::NONE.encounters } else { 0 },
            _ => { self.change(&line, &mut c, true); }
        }
        rule(c);
        (NextValue::NothingValue, Some(format!("{} : {}", self.action_name(k), self.texts(&line, full_screen).1)))
    }

    /// Goes to a page of the shortcuts (`None`: back to the tab), on this line.
    fn show_shortcuts(&mut self, page: Option<ShortcutPage>, on: Line) {
        self.shortcuts = page;
        let lines = self.lines_value();
        let here = lines.iter().position(|l| *l == on).unwrap_or(0);
        self.here_value = Some(here);
        self.first_data = (here + 1).saturating_sub(VISIBLE);
    }

    /// The list has become shorter: the choice stays inside it.
    fn stay_in_list(&mut self) {
        let n = self.lines_value().len();
        self.here_value = self.here_value.map(|i| i.min(n - 1));
        self.first_data = self.first_data.min(n.saturating_sub(VISIBLE));
    }

    /// Opens a family and closes the other one; as many of its lines as possible come on screen.
    fn unfold(&mut self, g: Group) {
        self.open = Some(g);
        let here = self.lines_value().iter().position(|l| *l == Line::Family(g)).unwrap_or(0);
        self.first_data = self.first_data.max((here + 1 + g.lines().len()).saturating_sub(VISIBLE)).min(here);
        self.here_value = Some(here);
    }

    /// Closes the open family if the choice is on it or in it, and goes back to its line.
    fn fold(&mut self) -> bool {
        let (Some(g), Some(here)) = (self.open, self.here_value) else { return false };
        let first = self.lines_value().iter().position(|l| *l == Line::Family(g)).unwrap_or(0);
        if !(first..=first + g.lines().len()).contains(&here) { return false; }
        (self.open, self.here_value) = (None, Some(first));
        self.first_data = self.first_data.min(self.lines_value().len().saturating_sub(VISIBLE));
        true
    }

    /// Lines of the open family are set back.
    fn inset(&self, l: &Line) -> usize { if self.open.is_some_and(|g| g.lines().contains(l)) { 24 } else { 0 } }

    fn delete_value(&mut self, k: usize) {
        match save_states::delete_value(k) { Ok(()) => save_states::announce(pick(["Sauvegarde {k} supprimée", "Save {k} deleted", "Spielstand {k} gelöscht", "Salvataggio {k} eliminato", "Partida {k} borrada"]).replace("{k}", &k.to_string())), Err(e) => { eprintln!("STATES {k}: {e}"); save_states::announce(pick(["Suppression impossible", "Could not delete", "Löschen fehlgeschlagen", "Impossibile eliminare", "No se pudo borrar"])); } }
        (self.states, self.preview, self.action) = (save_states::list_value(), None, 0);
        // The next line takes the place of the one leaving.
        let n = self.lines_value().len();
        self.here_value = self.here_value.map(|i| i.min(n - 1));
        self.first_data = self.first_data.min(n.saturating_sub(VISIBLE));
    }

    /// Loading loses the game in progress: ask first, except on the title screen.
    fn load(&mut self, file: PathBuf) -> NextValue {
        if self.title { NextValue::Charge(file) } else { self.confirmed(NextValue::Charge(file)) }
    }

    /// First press: ask; second: do.
    fn confirmed(&mut self, s: NextValue) -> NextValue {
        self.confirm = !self.confirm;
        if self.confirm { NextValue::Redraw } else { s }
    }

    /// Name, value, explanation; true if the value is changed with the arrows.
    fn texts(&self, l: &Line, full_screen: bool) -> (String, String, &'static str, bool) {
        let c = choice();
        let no = || pick(["Non", "No", "Nein", "No", "No"]);
        let yes = |v: bool| if v { pick(["Oui", "Yes", "Ja", "Sì", "Sí"]) } else { no() }.to_string();
        let original = || pick(["origine", "original", "Original", "originale", "original"]);
        let load = || pick(["Charger", "Load", "Laden", "Carica", "Cargar"]);
        let none = || pick(["aucune", "none", "keiner", "nessuno", "ninguna"]);
        let last_value = self.states.first().map_or_else(|| none().into(), |e| save_states::age(e.seconds));
        let count_data = match self.states.len() { 0 => none().into(), n => format!("{n} · {} {}", self.states.iter().map(|e| e.bytes_value).sum::<u64>() >> 20, ui_text::megabytes()) };
        let language_line = pick(["Langue du jeu", "Game language", "Spielsprache", "Lingua del gioco", "Idioma del juego"]);
        let voice_line = pick(["Langue des voix", "Voice language", "Sprachausgabe", "Lingua delle voci", "Idioma de las voces"]);
        let english = pick(["Anglais", "English", "Englisch", "Inglese", "Inglés"]);
        let japanese = pick(["Japonais", "Japanese", "Japanisch", "Giapponese", "Japonés"]);
        let combination = pick(["Combinaison", "Button combo", "Tastenkombination", "Combinazione", "Combinación"]);
        let (name_value, value, help, change) = match l {
            Line::Topic(k) => { let t = menu_help::topics(self.device).swap_remove(*k); (t.name.into(), "▸".into(), t.about, false) }
            Line::Family(g) => {
                let (name, help) = match g {
                    Group::Quality => (pick(["Qualité de l'image", "Image quality", "Bildqualität", "Qualità dell'immagine", "Calidad de imagen"]),
                        pick(["Anticrénelage, filtre des textures, FSR, textures HD.", "Anti-aliasing, texture filter, FSR, HD textures.", "Kantenglättung, Texturfilter, FSR, HD-Texturen.", "Antialiasing, filtro texture, FSR, texture HD.", "Suavizado, filtro de texturas, FSR, texturas HD."])),
                    Group::Shadows => (pick(["Ombres réalistes (expérimental)", "Realistic shadows (beta)", "Echte Schatten (Beta)", "Ombre realistiche (beta)", "Sombras realistas (beta)"]),
                        pick(["Ombres calculées à partir de la lumière du lieu.", "Shadows computed from the light of the place.", "Aus dem Licht des Ortes berechnete Schatten.", "Ombre calcolate dalla luce del luogo.", "Sombras calculadas con la luz del lugar."])),
                    Group::Font => (pick(["Où l'utiliser", "Where to use it", "Wo verwenden", "Dove usarlo", "Dónde usarla"]),
                        pick(["Sous-titres, menus, icônes et dégâts.", "Subtitles, menus, icons and damage.", "Untertitel, Menüs, Symbole und Schaden.", "Sottotitoli, menu, icone e danni.", "Subtítulos, menús, iconos y daño."])),
                    Group::Difficulty => (pick(["Difficulté", "Difficulty", "Schwierigkeit", "Difficoltà", "Dificultad"]),
                        pick(["Force et PV des ennemis, dégâts, défense, combats aléatoires.", "Enemy strength and HP, damage, defense, random battles.", "Gegnerstärke und -HP, Schaden, Abwehr, Zufallskämpfe.", "Forza e PV dei nemici, danni, difesa, scontri casuali.", "Fuerza y PV enemigos, daño, defensa, combates aleatorios."])),
                    Group::Cheats => (pick(["Triche", "Cheats", "Cheats", "Trucchi", "Trucos"]),
                        pick(["Gils, overdrives, invincibilité, mini-jeux sans la corvée.", "Gil, overdrives, invincibility, minigames made easy.", "Gil, Ekstasen, Unbesiegbarkeit, leichte Minispiele.", "Guil, Turbo, invincibilità, minigiochi facili.", "Guiles, Turbos, invencibilidad, minijuegos fáciles."])),
                    Group::Sigils => (pick(["Sceaux des armes ultimes", "Celestial weapon sigils", "Siegel der Solaris-Waffen", "Sigilli delle armi finali", "Sellos de las armas finales"]),
                        pick(["Donne un sceau, au choix. Il reste dans la sauvegarde.", "Gives the sigil you choose. It stays in the save.", "Gibt ein Siegel deiner Wahl. Es bleibt im Spielstand.", "Dà il sigillo che scegli. Resta nel salvataggio.", "Da el sello que elijas. Se queda en la partida."])),
                    Group::Tempo => (pick(["Vitesse et cinématiques", "Speed and cutscenes", "Tempo und Sequenzen", "Velocità e filmati", "Velocidad y escenas"]),
                        pick(["Accélérer le jeu, passer les cinématiques.", "Speed the game up, skip the cutscenes.", "Spiel beschleunigen, Sequenzen überspringen.", "Accelerare il gioco, saltare i filmati.", "Acelerar el juego, saltar las escenas."])),
                };
                return (name.into(), format!("{}  {}", g.summary(), if self.open == Some(*g) { "\u{25be}" } else { "\u{25b8}" }).trim_start().into(), help, false);
            }
            Line::Resume => (pick(["Reprendre", "Resume", "Weiterspielen", "Riprendi", "Continuar"]), String::new(),
                pick(["Ferme le menu.", "Closes the menu.", "Schließt das Menü.", "Chiude il menu.", "Cierra el menú."]), false),
            Line::FastSave => (pick(["Sauvegarde rapide", "Quick save", "Schnellspeichern", "Salvataggio rapido", "Guardado rápido"]), count_data,
                pick(["Garde l'instant présent dans une nouvelle sauvegarde.", "Keeps this very moment in a new save.", "Sichert genau diesen Moment in einem neuen Spielstand.", "Conserva questo istante in un nuovo salvataggio.", "Guarda este instante en una partida nueva."]), false),
            Line::ChargeFast => (if self.title { pick(["Continuer", "Continue", "Fortsetzen", "Continua", "Continuar"]) } else { pick(["Chargement rapide", "Quick load", "Schnellladen", "Caricamento rapido", "Carga rápida"]) }, last_value,
                pick(["Reprend la sauvegarde la plus récente, en quelques secondes.", "Resumes the latest save, in a few seconds.", "Lädt in wenigen Sekunden den neuesten Spielstand.", "Riprende il salvataggio più recente in pochi secondi.", "Carga la partida más reciente en unos segundos."]), false),
            Line::Update => {
                use self_update::State;
                let name = pick(["Mettre à jour : {v}", "Update to {v}", "Update auf {v}", "Aggiorna alla {v}", "Actualizar a {v}"]).replace("{v}", self_update::offered().unwrap_or_default());
                let download = pick(["Télécharge la nouvelle version. Elle ne sera installée qu'avec ton accord.", "Downloads the new version. It is installed only when you say so.",
                    "Lädt die neue Version. Installiert wird erst auf dein Ja.", "Scarica la nuova versione. Si installa solo se lo vuoi.", "Descarga la versión nueva. Solo se instala si tú quieres."]);
                let (name, value, help) = match self_update::state() {
                    State::Idle => (name, String::new(), download),
                    State::Downloading(percent) => (name, format!("{percent} %"), pick(["Téléchargement : vous pouvez continuer à jouer.", "Downloading: you can go on playing.",
                        "Download läuft: Sie können weiterspielen.", "Download in corso: puoi continuare a giocare.", "Descargando: puedes seguir jugando."])),
                    State::Failed(failure) => (name, pick(["Échec", "Failed", "Fehler", "Errore", "Error"]).into(), failure.message()),
                    State::Ready if self_update::BY_HAND => (pick(["Installer et quitter", "Install and quit", "Installieren und beenden", "Installa ed esci", "Instalar y salir"]).into(), String::new(),
                        pick(["Relancez ensuite le jeu. La progression non sauvegardée sera perdue.", "Then start the game again. Unsaved progress is lost.",
                            "Danach das Spiel neu starten. Ungespeichertes geht verloren.", "Poi riavvia il gioco. I progressi non salvati andranno persi.", "Vuelve a abrir el juego. Se pierde lo no guardado."])),
                    State::Ready => (pick(["Redémarrer maintenant", "Restart now", "Jetzt neu starten", "Riavvia ora", "Reiniciar ahora"]).into(), String::new(),
                        pick(["Installe et relance le jeu. La progression non sauvegardée sera perdue.", "Installs it and restarts. Unsaved progress is lost.",
                            "Installiert und startet neu. Ungespeichertes geht verloren.", "Installa e riavvia. I progressi non salvati andranno persi.", "Instala y reinicia. Se pierde lo no guardado."])),
                };
                return (name, value, help, false);
            }
            Line::Restart => (pick(["Redémarrer le jeu", "Restart the game", "Spiel neu starten", "Riavvia il gioco", "Reiniciar el juego"]), String::new(),
                pick(["Retour au premier logo. Ce qui n'est pas sauvegardé sera perdu.", "Back to the first logo. Anything not saved will be lost.", "Zurück zum ersten Logo. Nicht Gespeichertes geht verloren.",
                    "Torna al primo logo. Ciò che non è salvato andrà perso.", "Vuelve al primer logo. Se perderá lo que no esté guardado."]), false),
            Line::Quit => (pick(["Quitter le jeu", "Quit the game", "Spiel beenden", "Esci dal gioco", "Salir del juego"]), String::new(),
                pick(["Ce qui n'est pas sauvegardé sera perdu.", "Anything not saved will be lost.", "Nicht Gespeichertes geht verloren.", "Ciò che non è salvato andrà perso.", "Se perderá lo que no esté guardado."]), false),
            Line::State(k) => return (format!("{} : {}", if *k == 0 { pick(["Rapide", "Quick", "Schnell", "Rapido", "Rápida"]).into() } else { k.to_string() }, self.states.iter().find(|e| e.k == *k).map_or_else(String::new, |e| save_states::age(e.seconds))),
                actions()[self.action * (self.here_value.and_then(|i| self.lines_value().get(i).cloned()).as_ref() == Some(l)) as usize].into(),
                pick(["Gauche ou droite : charger, remplacer ou supprimer.", "Left or right: load, replace or delete.", "Links oder rechts: laden, ersetzen oder löschen.", "Sinistra o destra: carica, sostituisci o elimina.", "Izquierda o derecha: cargar, reemplazar o borrar."]), true),
            Line::NewState => (pick(["Nouvelle sauvegarde", "New save", "Neuer Spielstand", "Nuovo salvataggio", "Nueva partida"]), count_data,
                pick(["Garde l'instant présent, sans toucher aux autres sauvegardes.", "Keeps this moment, leaving the other saves alone.", "Sichert diesen Moment, die anderen bleiben erhalten.", "Conserva questo istante senza toccare gli altri.", "Guarda este instante sin tocar las otras partidas."]), false),
            Line::Pcsx2(p) => return (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), load().into(),
                pick(["État de PCSX2 (fichier .p2s du dossier « states »).", "PCSX2 state (.p2s file in the \"states\" folder).", "PCSX2-Stand (.p2s-Datei im Ordner „states“).", "Stato di PCSX2 (file .p2s nella cartella «states»).", "Estado de PCSX2 (archivo .p2s en «states»)."]), false),
            Line::Resolution => (pick(["Résolution", "Resolution", "Auflösung", "Risoluzione", "Resolución"]),
                { let [l, h] = size_value(c.wide_value, c.lines_value); let own = settings::screen_lines(c.wide_value).map(u32::from);
                    let screen = pick(["écran", "screen", "Bildschirm", "schermo", "pantalla"]);
                    format!("{l} x {h}{}", if h == 416 { format!(" ({})", original()) } else if own == Some(h) { format!(" ({screen})") } else if own == Some(h / 2) && h % 2 == 0 { format!(" ({screen} x2)") } else { String::new() }) },
                pick(["Plus haute : image plus fine, plus de travail pour la carte graphique.", "Higher: sharper picture, more work for the graphics card.", "Höher: schärferes Bild, mehr Arbeit für die Grafikkarte.", "Più alta: immagine più nitida, più lavoro per la GPU.", "Más alta: imagen más nítida, más trabajo para la GPU."]), true),
            Line::Format => (pick(["Format de l'image", "Aspect ratio", "Bildformat", "Formato immagine", "Formato de imagen"]), if c.wide_value { "16/9".into() } else { format!("4/3 ({})", original()) },
                pick(["En 16/9, on voit davantage de décor sur les côtés.", "In 16/9, you see more scenery on the sides.", "In 16/9 sieht man an den Seiten mehr Umgebung.", "In 16/9 si vede più scenario ai lati.", "En 16/9 se ve más escenario a los lados."]), true),
            Line::Outlines => (pick(["Anticrénelage", "Anti-aliasing", "Kantenglättung", "Antialiasing", "Suavizado"]), yes(c.smooth),
                pick(["Adoucit les bords en escalier.", "Smooths jagged edges.", "Glättet Treppenkanten.", "Ammorbidisce i bordi seghettati.", "Suaviza los bordes dentados."]), true),
            Line::Textures => (pick(["Filtre anisotrope", "Anisotropic filter", "Anisotroper Filter", "Filtro anisotropico", "Filtro anisótropo"]), if c.aniso > 1 { format!("x{}", c.aniso) } else { format!("{} ({})", no(), original()) },
                pick(["Sols et murs plus nets au loin.", "Sharper floors and walls in the distance.", "Schärfere Böden und Wände in der Ferne.", "Pavimenti e muri più nitidi in lontananza.", "Suelos y paredes más nítidos a lo lejos."]), true),
            Line::Shadows => (pick(["Activer", "Turn on", "Einschalten", "Attiva", "Activar"]), yes(c.shadows_value),
                pick(["Défauts possibles selon les lieux. Ralentit le jeu.", "Some places may show flaws. Slows the game down.", "Je nach Ort Fehler möglich. Bremst das Spiel.", "Possibili difetti in certi luoghi. Rallenta il gioco.", "Posibles fallos según el lugar. Ralentiza el juego."]), true),
            Line::ShadowsOnCharacters => (pick(["Sur les personnages", "On characters", "Auf Figuren", "Sui personaggi", "Sobre personajes"]), yes(c.shadow.on_characters),
                pick(["Visages et vêtements reçoivent aussi des ombres.", "Faces and clothes receive shadows too.", "Auch Gesichter und Kleidung erhalten Schatten.", "Anche volti e vestiti ricevono ombre.", "Caras y ropa también reciben sombras."]), true),
            Line::ShadowsCharacters => (pick(["Ombres des personnages", "Character shadows", "Figurenschatten", "Ombre dei personaggi", "Sombras de personajes"]), yes(c.shadow.of_characters),
                pick(["Personnages, monstres et armes. Non : leur ombre d'origine.", "Characters, monsters, weapons. No: original shadow.", "Figuren, Monster, Waffen. Nein: Originalschatten.", "Personaggi, mostri, armi. No: ombra originale.", "Personajes, monstruos, armas. No: sombra original."]), true),
            Line::ShadowsScenery => (pick(["Ombres du décor", "Scenery shadows", "Umgebungsschatten", "Ombre dello scenario", "Sombras del escenario"]), yes(c.shadow.of_scenery),
                pick(["Arbres, murs et objets font de l'ombre autour d'eux.", "Trees, walls and objects cast shadows.", "Bäume, Mauern und Objekte werfen Schatten.", "Alberi, muri e oggetti proiettano ombre.", "Árboles, muros y objetos proyectan sombra."]), true),
            Line::ShadowsForce => (pick(["Intensité", "Strength", "Stärke", "Intensità", "Intensidad"]),
                [pick(["Légère", "Light", "Leicht", "Leggera", "Suave"]), pick(["Normale", "Normal", "Normal", "Normale", "Normal"]), pick(["Forte", "Strong", "Stark", "Forte", "Fuerte"])][c.shadow.force as usize].into(),
                pick(["Noirceur des ombres réalistes.", "How dark the realistic shadows are.", "Wie dunkel die echten Schatten sind.", "Quanto sono scure le ombre realistiche.", "Oscuridad de las sombras realistas."]), true),
            Line::Fsr => ("FSR", if !c.fsr { no().into() } else if c.lines_scene() == c.lines_value { pick(["Déjà au minimum", "Already at minimum", "Schon am Minimum", "Già al minimo", "Ya al mínimo"]).into() } else { format!("{} ({} → {})", yes(true), c.lines_scene(), c.lines_value) },
                if crate::engine::gles() { pick(["Déconseillé sur cette console : le 720p direct y est plus rapide.", "Not advised on this console: plain 720p is faster.", "Hier nicht ratsam: direktes 720p ist schneller.", "Sconsigliato qui: il 720p diretto è più veloce.", "No recomendado aquí: 720p directo es más rápido."]) }
                else { pick(["Plus rapide : image plus petite, agrandie proprement.", "Faster: smaller picture, cleanly upscaled.", "Schneller: kleineres Bild, sauber vergrößert.", "Più veloce: immagine ridotta, ben ingrandita.", "Más rápido: imagen menor, bien ampliada."]) }, true),
            Line::Pack => (pick(["Textures HD", "HD textures", "HD-Texturen", "Texture HD", "Texturas HD"]), yes(c.hd),
                pick(["Pack PCSX2 à placer dans le dossier « textures ». PC seulement.", "PCSX2 pack in the \"textures\" folder. PC only.", "PCSX2-Paket in den Ordner „textures“. Nur PC.", "Pacchetto PCSX2 nella cartella «textures». Solo PC.", "Pack de PCSX2 en la carpeta «textures». Solo PC."]), true),
            Line::Smooth => (pick(["Fluidité", "Frame rate", "Bildrate", "Fluidità", "Fluidez"]), match c.smooth_value {
                    0 => pick(["Origine", "Original", "Original", "Originale", "Original"]).into(),
                    n if n == FRAME_RATES[7] => pick(["Illimitée", "Unlimited", "Unbegrenzt", "Illimitata", "Ilimitada"]).into(),
                    n => format!("{n} {}", pick(["images/s", "fps", "Bilder/s", "fps", "fps"])) },
                pick(["Maximum d'images. Illimitée : tout ce que la puce peut faire.", "Maximum rate. Unlimited: everything the GPU can do.", "Höchstwert. Unbegrenzt: alles, was die GPU schafft.", "Valore massimo. Illimitata: tutto ciò che la GPU può fare.", "Máximo. Ilimitada: todo lo que la GPU pueda dar."]), true),
            Line::Vsync => ("VSync", yes(c.vsync),
                pick(["Cale les images sur l'écran : pas de coupure, jamais plus que sa fréquence.", "Locks pictures to the screen: no tearing, never above its rate.", "Bilder im Takt des Bildschirms: kein Tearing, nie mehr als seine Rate.", "Immagini a tempo con lo schermo: niente tearing, mai oltre la sua frequenza.", "Imágenes al ritmo de la pantalla: sin cortes, nunca más que su frecuencia."]), true),
            Line::FullScreen => (pick(["Plein écran", "Full screen", "Vollbild", "Schermo intero", "Pantalla completa"]), yes(full_screen),
                pick(["Raccourci : F11.", "Shortcut: F11.", "Kurztaste: F11.", "Scorciatoia: F11.", "Atajo: F11."]), true),
            Line::Measurement => (pick(["Mesurer la vitesse", "Measure speed", "Leistung messen", "Misura velocità", "Medir velocidad"]),
                if self.measurement.is_empty() { pick(["Lancer", "Start", "Starten", "Avvia", "Iniciar"]).into() } else { self.measurement.clone() },
                pick(["Moins d'une minute. Détail dans speed_test.txt.", "Under a minute. Details go to speed_test.txt.", "Unter einer Minute. Details in speed_test.txt.", "Meno di un minuto. Dettagli in speed_test.txt.", "Menos de un minuto. Detalles en speed_test.txt."]), false),
            Line::ControllerButtons => (pick(["Boutons affichés", "Button pictures", "Tastensymbole", "Icone dei tasti", "Iconos de botones"]),
                ["PlayStation", "Xbox", pick(["Switch blanc", "Switch white", "Switch weiß", "Switch bianco", "Switch blanco"]), pick(["Switch noir", "Switch dark", "Switch dunkel", "Switch scuro", "Switch oscuro"])][c.buttons as usize].into(),
                pick(["Les images seulement : les boutons gardent leur place.", "Pictures only: the buttons keep their places.", "Nur die Bilder: die Tasten bleiben, wo sie sind.", "Solo le immagini: i tasti restano al loro posto.", "Solo las imágenes: los botones no cambian de sitio."]), true),
            Line::FontValue => (pick(["Police du texte", "Text font", "Schriftart", "Carattere del testo", "Fuente del texto"]),
                if c.font_value == 0 { pick(["Origine", "Original", "Original", "Originale", "Original"]) } else if c.font_value as usize == sharp_font::PLAYER { pick(["La vôtre", "Your own", "Eigene", "La tua", "La tuya"]) } else { NAMES[c.font_value as usize] }.into(),
                pick(["Remplace les lettres d'origine par une police nette. La vôtre : fichier font.ttf à côté de settings.txt.", "Replaces the original letters with a sharp font. Your own: a font.ttf file next to settings.txt.", "Ersetzt die Originalschrift durch eine scharfe. Eigene: Datei font.ttf neben settings.txt.", "Sostituisce le lettere originali. La tua: un file font.ttf accanto a settings.txt.", "Cambia las letras originales. La tuya: un archivo font.ttf junto a settings.txt."]), true),
            Line::FontScope(i) => ([pick(["Sous-titres", "Subtitles", "Untertitel", "Sottotitoli", "Subtítulos"]), pick(["Menus", "Menus", "Menüs", "Menu", "Menús"]), pick(["Icônes et dégâts", "Icons and damage", "Symbole und Schaden", "Icone e danni", "Iconos y daño"])][*i], yes(c.font_scope[*i]),
                [pick(["Dialogues et vidéos. Non : lettres d'origine.", "Dialogue and videos. No: original letters.", "Dialoge und Videos. Nein: Originalschrift.", "Dialoghi e filmati. No: lettere originali.", "Diálogos y vídeos. No: letras originales."]),
                    pick(["Textes des menus et des combats. Non : lettres d'origine.", "Menu and battle texts. No: original letters.", "Menü- und Kampftexte. Nein: Originalschrift.", "Testi di menu e lotte. No: lettere originali.", "Textos de menús y combates. No: letras originales."]),
                    pick(["Mots dessinés (PAUSE, RATÉ...), chiffres des dégâts, symboles.", "Drawn words (PAUSE, MISS...), damage numbers, symbols.", "Gezeichnete Wörter, Schadenszahlen, Symbole.", "Parole disegnate, numeri dei danni, simboli.", "Palabras dibujadas, cifras de daño, símbolos."])][*i], true),
            Line::Updates => (pick(["Chercher les mises à jour", "Check for updates", "Nach Updates suchen", "Cerca aggiornamenti", "Buscar actualizaciones"]), yes(c.updates),
                pick(["Au démarrage. Rien n'est installé sans ton accord.", "At startup. Nothing is installed without your yes.", "Beim Start. Ohne dein Ja wird nichts installiert.", "All'avvio. Nulla è installato senza il tuo sì.", "Al iniciar. Nada se instala sin tu permiso."]), true),
            Line::MenuHint => (pick(["Rappel du menu au démarrage", "Menu reminder at startup", "Menü-Hinweis beim Start", "Promemoria del menu all'avvio", "Aviso del menú al iniciar"]), yes(c.menu_hint),
                pick(["Pendant le logo Square : la touche qui ouvre ce menu.", "During the Square logo: the button that opens this menu.", "Beim Square-Logo: die Taste, die dieses Menü öffnet.", "Durante il logo Square: il tasto che apre questo menu.", "Durante el logotipo de Square: el botón que abre este menú."]), true),
            Line::Fps => (pick(["Afficher les FPS", "Show FPS", "FPS anzeigen", "Mostra FPS", "Mostrar FPS"]), corners()[c.fps as usize].into(),
                pick(["Images par seconde, carte graphique, processeur et mémoire.", "Frames per second, graphics card, processor, memory.", "Bilder pro Sekunde, Grafikkarte, Prozessor, Speicher.", "Fotogrammi al secondo, GPU, processore e memoria.", "Imágenes por segundo, GPU, procesador y memoria."]), true),
            Line::Volume(i) => ([pick(["Volume général", "Master volume", "Gesamtlautstärke", "Volume generale", "Volumen general"]), pick(["Musique", "Music", "Musik", "Musica", "Música"]),
                    pick(["Effets sonores (FX)", "Sound effects (FX)", "Soundeffekte (FX)", "Effetti sonori (FX)", "Efectos (FX)"]), pick(["Voix", "Voices", "Stimmen", "Voci", "Voces"])][*i],
                if c.volumes[*i] == 0 { pick(["Muet", "Muted", "Stumm", "Muto", "Silencio"]).into() } else { format!("{} / 10", c.volumes[*i] / 10) },
                if *i == 0 { pick(["Agit aussi sur le son des vidéos.", "Also applies to the sound of videos.", "Gilt auch für den Ton der Videos.", "Vale anche per l'audio dei filmati.", "También afecta al sonido de los vídeos."]) }
                else { pick(["S'entend dès la reprise du jeu.", "Heard as soon as the game resumes.", "Hörbar, sobald das Spiel weiterläuft.", "Si sente appena il gioco riprende.", "Se oye al volver al juego."]) }, true),
            Line::TextLanguage => {
                let (disc, packs) = crate::settings::languages();
                let chosen = ffx_assets::language_pack::Language::from_id(c.language as u32).filter(|l| packs.contains(l)).or(*disc);
                let name = chosen.map_or_else(|| pick(["Celle du disque", "Disc language", "Disc-Sprache", "Quella del disco", "La del disco"]), |l| ui_text::LANGUAGE_NAMES[l.id() as usize - 1]);
                if packs.is_empty() { (language_line, name.into(), pick(["Autres langues : fichiers language-*.bin dans le dossier du jeu.", "More languages: put language-*.bin files in the game folder.", "Mehr Sprachen: language-*.bin in den Spielordner legen.", "Altre lingue: file language-*.bin nella cartella del gioco.", "Más idiomas: archivos language-*.bin en la carpeta del juego."]), false) }
                else { (language_line, name.into(), pick(["Textes et images traduites. Effet immédiat, sauf dialogue ouvert.", "Texts and pictures. Immediate, except an open dialogue.", "Texte und Bilder. Sofort, außer im offenen Dialog.", "Testi e immagini. Subito, tranne un dialogo aperto.", "Textos e imágenes. Inmediato, salvo diálogo abierto."]), true) }
            }
            Line::LanguageValue => match voices::PREPARATION.load(std::sync::atomic::Ordering::Relaxed) {
                _ if voices::available() => (voice_line, if c.japanese_value { japanese } else { english }.into(),
                    pick(["Dialogues et vidéos, dès la prochaine réplique. Textes inchangés.", "Dialogue and videos, from the next line. Texts unchanged.", "Ab dem nächsten Satz. Texte bleiben unverändert.", "Dalla prossima battuta. I testi non cambiano.", "Desde la próxima frase. Los textos no cambian."]), true),
                0 => (voice_line, english.into(), pick(["Japonais : mettre l'ISO japonaise (SLPS-25050) dans le dossier du jeu.", "Japanese: put the Japanese ISO (SLPS-25050) in the game folder.", "Japanisch: japanische ISO (SLPS-25050) in den Spielordner.", "Giapponese: ISO giapponese (SLPS-25050) nella cartella.", "Japonés: ISO japonesa (SLPS-25050) en la carpeta del juego."]), false),
                n => (voice_line, format!("{japanese} : {n} %"), pick(["Les voix japonaises sont copiées de l'ISO, une seule fois.", "The Japanese voices are copied from the ISO, only once.", "Die japanischen Stimmen werden einmalig kopiert.", "Le voci giapponesi vengono copiate una volta sola.", "Las voces japonesas se copian de la ISO una sola vez."]), false),
            },
            Line::Encounters => (pick(["Combats aléatoires", "Random battles", "Zufallskämpfe", "Scontri casuali", "Combates aleatorios"]), match c.mods.encounters {
                    0 => pick(["Aucun", "None", "Keine", "Nessuno", "Ninguno"]),
                    50 => pick(["Deux fois moins", "Half as many", "Halb so viele", "La metà", "La mitad"]),
                    200 => pick(["Deux fois plus", "Twice as many", "Doppelt so viele", "Il doppio", "El doble"]),
                    _ => pick(["Origine", "Original", "Original", "Originale", "Original"]) }.into(),
                pick(["Les combats de l'histoire ont toujours lieu.", "Story battles always happen.", "Kämpfe der Story finden immer statt.", "Gli scontri della storia avvengono sempre.", "Los combates de la historia siempre ocurren."]), true),
            Line::DetailedModels => (pick(["Modèles détaillés", "Detailed models", "Detaillierte Modelle", "Modelli dettagliati", "Modelos detallados"]), yes(c.mods.detailed),
                pick(["Les héros gardent partout leur modèle des gros plans", "Heroes keep their close-up model everywhere", "Helden behalten überall ihr Nahaufnahme-Modell", "Gli eroi usano sempre il modello dei primi piani", "Los héroes usan siempre el modelo de primer plano"]), true),
            Line::Sensor => (pick(["Infos des ennemis", "Enemy info", "Gegnerinfos", "Info nemici", "Datos del enemigo"]), yes(c.mods.sensor),
                pick(["Points de vie et faiblesses de l'ennemi visé, sans arme spéciale.", "Target's HP and weaknesses, without a special weapon.", "HP und Schwächen des Ziels, ohne Spezialwaffe.", "PV e debolezze del bersaglio, senza armi speciali.", "PV y debilidades del objetivo, sin arma especial."]), true),
            Line::Enemies => (pick(["Force des ennemis", "Enemy strength", "Gegnerstärke", "Forza dei nemici", "Fuerza enemiga"]), match c.mods.enemies {
                    50 => pick(["Facile", "Easy", "Leicht", "Facile", "Fácil"]),
                    150 => pick(["Difficile", "Hard", "Schwer", "Difficile", "Difícil"]),
                    200 => pick(["Très difficile", "Very hard", "Sehr schwer", "Molto difficile", "Muy difícil"]),
                    300 => pick(["Extrême", "Extreme", "Extrem", "Estrema", "Extrema"]),
                    _ => pick(["Origine", "Original", "Original", "Originale", "Original"]) }.into(),
                pick(["Dégâts infligés par les ennemis.", "Damage dealt by the enemies.", "Von Gegnern verursachter Schaden.", "Danni inflitti dai nemici.", "Daño causado por los enemigos."]), true),
            Line::EnemyHp => (pick(["PV des ennemis", "Enemy HP", "Gegner-HP", "PV dei nemici", "PV enemigos"]), times(c.mods.enemy_hp),
                pick(["Même nombre affiché, mais chaque coup en retire moins.", "Same number shown, but each hit takes less of it.", "Gleiche Anzeige, aber jeder Treffer zieht weniger ab.", "Stesso numero mostrato, ma ogni colpo ne toglie meno.", "Mismo número en pantalla, pero cada golpe quita menos."]), true),
            Line::Damage => (pick(["Dégâts infligés", "Damage dealt", "Verursachter Schaden", "Danni inflitti", "Daño causado"]), times(c.mods.damage),
                pick(["Attaques, magies et chimères de l'équipe.", "Attacks, spells and aeons of the party.", "Angriffe, Zauber und Bestia der Gruppe.", "Attacchi, magie ed Eoni della squadra.", "Ataques, magias y eones del equipo."]), true),
            Line::Defense => (pick(["Défense de l'équipe", "Party defense", "Abwehr der Gruppe", "Difesa della squadra", "Defensa del equipo"]), times(c.mods.defense),
                pick(["Les dégâts reçus sont divisés d'autant.", "Damage taken is divided by this number.", "Erlittener Schaden wird dadurch geteilt.", "I danni subiti sono divisi per questo numero.", "El daño recibido se divide por este número."]), true),
            Line::Ap => (pick(["PC gagnés", "AP earned", "Erhaltene AP", "PA ottenuti", "PH ganados"]), times(c.mods.ap),
                pick(["Points de Compétences multipliés à la fin du combat.", "Ability Points multiplied at the end of a battle.", "Abilitypunkte am Kampfende vervielfacht.", "Punti Abilità moltiplicati a fine scontro.", "Puntos de habilidad multiplicados tras el combate."]), true),
            Line::ApAll => (pick(["PC pour toute l'équipe", "AP for the whole team", "AP für alle", "PA a tutta la squadra", "PH para todo el equipo"]), yes(c.mods.ap_all),
                pick(["Les absents du combat gagnent aussi les Points de Compétences.", "Those who did not fight earn Ability Points too.", "Auch wer nicht kämpft, erhält Abilitypunkte.", "Anche chi non combatte ottiene i Punti Abilità.", "Quienes no lucharon también ganan los puntos."]), true),
            Line::Gil => (pick(["Gils gagnés", "Gil earned", "Erhaltene Gil", "Guil ottenuti", "Guiles ganados"]), times(c.mods.gil),
                pick(["Multipliés à la fin de chaque combat.", "Multiplied at the end of each battle.", "Am Ende jedes Kampfes vervielfacht.", "Moltiplicati alla fine di ogni scontro.", "Multiplicados al final de cada combate."]), true),
            Line::Sigil(k) => {
                let (name, about) = sigil(*k);
                let value = if mods::SIGILS_OWNED.load(Relaxed) >> k & 1 != 0 { pick(["Obtenu", "Owned", "Erhalten", "Ottenuto", "Obtenido"]) } else { pick(["Donner", "Give", "Geben", "Dai", "Dar"]) };
                let warning = pick(["Attention, irréversible : le sceau restera dans ta partie. Confirmer ?", "Warning, this cannot be undone: the sigil stays in your game. Confirm?",
                    "Achtung, unwiderruflich: Das Siegel bleibt im Spielstand. Bestätigen?", "Attenzione, irreversibile: il sigillo resterà nella partita. Confermi?", "Atención, irreversible: el sello se quedará en tu partida. ¿Confirmar?"]);
                (name, value.to_string(), if self.confirm { warning } else { about }, false)
            }
            Line::Cheat(k) => {
                let (name, about) = cheat(*k);
                (name, yes(c.mods.cheats[*k]), about, true)
            }
            Line::Skip => (pick(["Passer les cinématiques", "Skip cutscenes", "Sequenzen überspringen", "Salta filmati", "Saltar escenas"]), yes(c.mods.skip_value),
                pick(["Maintenir \u{e001} une seconde : écran noir jusqu'à la suite du jeu.", "Hold \u{e001} for one second: black screen until play resumes.", "\u{e001} 1 s halten: schwarzes Bild bis zum Weiterspielen.", "Tieni \u{e001} 1 s: schermo nero fino al gioco.", "Mantén \u{e001} 1 s: pantalla negra hasta seguir jugando."]), true),
            Line::Speed => (pick(["Accélérer le jeu", "Speed up the game", "Spiel beschleunigen", "Accelera il gioco", "Acelerar el juego"]), c.mods.speed_name().into(),
                pick(["Se déclenche en jeu avec la combinaison ci-dessous.", "Toggled in game with the button combo below.", "Im Spiel mit der Tastenkombination unten.", "Si attiva in gioco con la combinazione qui sotto.", "Se activa jugando con la combinación de abajo."]), true),
            Line::TextSpeed => (pick(["Vitesse du texte", "Text speed", "Textgeschwindigkeit", "Velocità del testo", "Velocidad del texto"]), times(c.mods.text_speed),
                pick(["Dialogues sans voix seulement : les scènes doublées ne changent pas.", "Dialogue without a voice only: voiced scenes do not change.", "Nur Dialoge ohne Stimme: vertonte Szenen bleiben gleich.", "Solo dialoghi senza voce: le scene doppiate non cambiano.", "Solo diálogos sin voz: las escenas dobladas no cambian."]), true),
            Line::SpeedMusic => (pick(["– Musique", "– Music", "– Musik", "– Musica", "– Música"]),
                if c.mods.fast_music { pick(["vitesse normale", "normal speed", "normales Tempo", "velocità normale", "velocidad normal"]) } else { pick(["accélérée", "sped up", "beschleunigt", "accelerata", "acelerada"]) }.into(),
                pick(["La musique de fond pendant l'accélération.", "The background music while the game is sped up.", "Die Hintergrundmusik während der Beschleunigung.", "La musica di sottofondo durante l'accelerazione.", "La música de fondo durante la aceleración."]), true),
            Line::SpeedEffects => (pick(["– Bruitages et voix", "– Effects and voices", "– Effekte und Stimmen", "– Effetti e voci", "– Efectos y voces"]),
                if c.mods.fast_cut { pick(["coupés", "muted", "stumm", "muti", "silenciados"]) } else { pick(["accélérés", "sped up", "beschleunigt", "accelerati", "acelerados"]) }.into(),
                pick(["Les bruitages, les voix et le son des vidéos pendant l'accélération.", "Sound effects, voices and film sound while the game is sped up.", "Effekte, Stimmen und Filmton während der Beschleunigung.", "Effetti, voci e audio dei filmati durante l'accelerazione.", "Efectos, voces y sonido de vídeos durante la aceleración."]), true),
            Line::Shortcuts => (pick(["Raccourcis", "Shortcuts", "Tastenkürzel", "Scorciatoie", "Atajos"]), format!("{}  \u{25b8}", match c.shortcuts.iter().filter(|b| **b != 0).count() { 0 => String::new(), n => n.to_string() }).trim_start().into(),
                pick(["Vos propres boutons pour l'action de votre choix.", "Your own buttons for the action of your choice.", "Eigene Tasten für die Aktion deiner Wahl.", "I tuoi tasti per l'azione che vuoi.", "Tus propios botones para la acción que quieras."]), false),
            Line::AddShortcut => (pick(["Ajouter un raccourci", "Add a shortcut", "Tastenkürzel hinzufügen", "Aggiungi una scorciatoia", "Añadir un atajo"]), "+".into(),
                self.refused.unwrap_or(pick(["Choisissez d'abord l'action, puis les boutons.", "First choose the action, then the buttons.", "Erst die Aktion wählen, dann die Tasten.", "Prima scegli l'azione, poi i tasti.", "Primero elige la acción, luego los botones."])), false),
            Line::Action(k) => return (self.action_name(*k), String::new(), self.texts(&shortcut_line(*k), full_screen).2, false),
            Line::Shortcut(k) if self.entry_value.is_some() && self.entry_for == Some(*k) => return (self.action_name(*k), pick(["Appuyez maintenant…", "Press now…", "Jetzt drücken…", "Premi ora…", "Pulsa ahora…"]).into(),
                pick(["Un ou plusieurs boutons ensemble, puis relâchez. \u{e00b} : annuler.", "One or more buttons together, then release. \u{e00b}: cancel.", "Tasten gemeinsam drücken, loslassen. \u{e00b}: Abbruch.", "Uno o più tasti insieme, poi rilascia. \u{e00b}: annulla.", "Uno o varios botones y suelta. \u{e00b}: cancelar."]), false),
            Line::Shortcut(k) => return (self.action_name(*k), Mods::name_of(c.shortcuts[*k]), self.refused.unwrap_or(if *k == QUICK_LOAD {
                pick(["Gardez ces boutons appuyés une seconde.", "Hold these buttons for one second.", "Diese Tasten eine Sekunde halten.", "Tieni premuti questi tasti per un secondo.", "Mantén estos botones un segundo."])
            } else { self.texts(&shortcut_line(*k), full_screen).2 }), false),
            Line::Buttons if self.entry_value.is_some() => (combination, pick(["Appuyez maintenant…", "Press now…", "Jetzt drücken…", "Premi ora…", "Pulsa ahora…"]).into(),
                pick(["Un ou plusieurs boutons ensemble, puis relâchez. \u{e00b} : annuler.", "One or more buttons together, then release. \u{e00b}: cancel.", "Tasten gemeinsam drücken, loslassen. \u{e00b}: Abbruch.", "Uno o più tasti insieme, poi rilascia. \u{e00b}: annulla.", "Uno o varios botones y suelta. \u{e00b}: cancelar."]), false),
            Line::Buttons => (combination, c.mods.buttons_name(),
                self.refused.unwrap_or(pick(["Active ou coupe l'accélération. \u{e001} : choisir d'autres boutons.", "Turns speed-up on or off. \u{e001}: pick other buttons.", "Tempo an/aus. \u{e001}: andere Tasten wählen.", "Attiva o ferma l'accelerazione. \u{e001}: altri tasti.", "Activa o quita la aceleración. \u{e001}: otros botones."])), false),
            Line::SavesFolder => (pick(["Dossier des sauvegardes", "Save folder", "Ordner für Spielstände", "Cartella dei salvataggi", "Carpeta de partidas"]), import_saves::folder_shown(),
                import_saves::about_folder(), false),
            Line::ImportSave => (pick(["Importer une sauvegarde", "Import a save", "Spielstand importieren", "Importa un salvataggio", "Importar una partida"]), "\u{25b8}".into(),
                import_saves::about(), false),
            Line::Captures => (captures::title(), format!("{}  \u{25b8}", captures::summary()), captures::about(), false),
            Line::Help(t, r) => (*t, r.to_string(), "", false),
        };
        (name_value.into(), value, help, change)
    }

    /// The value as the line shows it: with its arrows, or the question that waits for a second press.
    fn shown_value(&self, line_value: &Line, here_value: bool, value: String, change: bool) -> String {
        if here_value && self.confirm {
            let question = if matches!(line_value, Line::State(_)) { actions()[self.action] } else { pick(["Sûr", "Sure", "Sicher", "Sicuro", "Seguro"]) };
            format!("{question} ? {} : {}", ui_text::CROSS, pick(["oui", "yes", "ja", "sì", "sí"]))
        } else if here_value && change { format!("\u{2039}  {value}  \u{203a}") } else { value }
    }

    /// Bottom line: the buttons of the menu, and what they do.
    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let mut hints = self.pad_hints();
        // Without a pad: the keys, instead of the buttons of the pad.
        if self.device == menu_help::Device::Keyboard {
            hints.retain(|h| h.0 != SHOULDERS);
            for h in &mut hints { h.0 = match h.0 { ui_text::CROSS => "X", ui_text::CIRCLE => "C", /* Same key, by layout. */ ui_text::SQUARE => "Z/W", b => b }; }
        }
        hints
    }

    fn pad_hints(&self) -> Vec<(&'static str, &'static str)> {
        let ok = pick(["valider", "confirm", "OK", "ok", "OK"]);
        let tab = pick(["onglet", "tab", "Reiter", "scheda", "pestaña"]);
        if let Some(v) = &self.captures {
            let back = (ui_text::CIRCLE, pick(["retour", "back", "zurück", "indietro", "atrás"]));
            return if v.in_place() { vec![(ui_text::UP_DOWN, pick(["choisir", "select", "wählen", "scegli", "elegir"])), (PLACES_KEYS, pick(["autre lieu", "other place", "anderer Ort", "altro luogo", "otro lugar"])), back] }
                else { vec![(ui_text::UP_DOWN, pick(["choisir", "select", "wählen", "scegli", "elegir"])), (ui_text::CROSS, pick(["voir", "see", "ansehen", "vedi", "ver"])), back] };
        }
        let back = pick(["retour", "back", "zurück", "indietro", "atrás"]);
        match self.shortcuts {
            Some(ShortcutPage::List) => return vec![(ui_text::CROSS, pick(["choisir", "choose", "wählen", "scegli", "elegir"])), (ui_text::SQUARE, pick(["supprimer", "remove", "löschen", "elimina", "quitar"])), (ui_text::CIRCLE, back)],
            Some(ShortcutPage::Choose) => return vec![(ui_text::UP_DOWN, pick(["choisir", "select", "wählen", "scegli", "elegir"])), (ui_text::CROSS, ok), (ui_text::CIRCLE, back)],
            None => {}
        }
        if self.page.is_some() {
            return vec![(ui_text::UP_DOWN, pick(["autre page", "other page", "andere Seite", "altra pagina", "otra página"])), (ui_text::CIRCLE, pick(["retour", "back", "zurück", "indietro", "atrás"])), (SHOULDERS, tab)];
        }
        match self.here_value {
            None => vec![(ui_text::UP_DOWN, tab), (ui_text::CROSS, pick(["entrer", "enter", "öffnen", "entra", "entrar"])), (ui_text::CIRCLE, pick(["fermer", "close", "schließen", "chiudi", "cerrar"]))],
            Some(_) => vec![(ui_text::UP_DOWN, pick(["choisir", "select", "wählen", "scegli", "elegir"])), (ui_text::CROSS, ok), (ui_text::CIRCLE, pick(["retour", "back", "zurück", "indietro", "atrás"])), (SHOULDERS, tab)],
        }
    }

    /// Yes or no settings are drawn as switches.
    fn switch(&self, line_value: &Line, full_screen: bool) -> Option<bool> {
        let c = choice();
        Some(match line_value {
            Line::Outlines => c.smooth, Line::Pack => c.hd, Line::Shadows => c.shadows_value, Line::FullScreen => full_screen, Line::Vsync => c.vsync,
            Line::ShadowsOnCharacters => c.shadow.on_characters, Line::ShadowsCharacters => c.shadow.of_characters, Line::ShadowsScenery => c.shadow.of_scenery,
            Line::FontScope(i) => c.font_scope[*i], Line::Sensor => c.mods.sensor, Line::DetailedModels => c.mods.detailed, Line::ApAll => c.mods.ap_all, Line::Cheat(k) => c.mods.cheats[*k], Line::Updates => c.updates, Line::MenuHint => c.menu_hint, Line::Skip => c.mods.skip_value,
            _ => return None,
        })
    }

    /// Menu picture, transparent around the frame; it covers the 4:3 screen.
    pub fn image(&mut self, full_screen: bool) -> Image {
        if let Some(seen) = self.news { return news::image(seen, self.device == menu_help::Device::Keyboard); }
        const WHITE: [u8; 4] = [240, 244, 250, 255];
        const PALE: [u8; 4] = [150, 170, 204, 255];
        const CHOSEN: [u8; 4] = [40, 76, 142, 255];
        const ACCENT: [u8; 4] = [122, 184, 255, 255];
        let mut b = vec![0u8; L * H * 4];
        let text_value = |b: &mut [u8], x: usize, y: usize, t: &str, c: [u8; 4], body_value: f32, bold: bool| { font::trace_text(b, L, H, x as f32, y as f32, t, c, body_value, bold); };
        let wide_value = |t: &str, body_value: f32| font::text_width(t, body_value, false) as usize;
        let [x0, y0, l, h] = FRAME;
        // Frame: a darker column for the tabs, and a thin light border.
        font::fill_rounded(&mut b, L, H, x0, y0, l, h, 20.0, [13, 20, 38, 255]);
        font::fill_rounded(&mut b, L, H, x0, y0, COLUMN, h, 20.0, [9, 14, 28, 255]);
        font::fill_rect(&mut b, L, H, x0 + COLUMN - 20, y0, 20, h, [9, 14, 28, 255]);
        font::rounded_frame(&mut b, L, H, x0 + 1, y0 + 1, l - 2, h - 2, 20.0, 2.0, [70, 98, 150, 255]);
        text_value(&mut b, x0 + 26, y0 + 54, "OpenFayth", WHITE, 28.0, true);
        for (i, (tab, name_value)) in self.tabs().iter().enumerate() {
            // Under the last tab that is always there: the installed version, then the update if there is one.
            let y = TOP + i * TAB_STEP + if *tab == Tab::Update { VERSION_ROW } else { 0 };
            if *tab == Tab::Help { text_value(&mut b, x0 + 62, y + TAB_STEP + 22, &installed(), PALE, HINT, false); }
            let here = i == self.tab_value;
            if here {
                font::fill_rounded(&mut b, L, H, x0 + 12, y, COLUMN - 24, TAB_STEP - 6, 10.0, if self.here_value.is_none() { CHOSEN } else { [27, 40, 72, 255] });
                font::fill_rounded(&mut b, L, H, x0 + 12, y + 10, 5, TAB_STEP - 26, 2.0, ACCENT);
            }
            icon(&mut b, *tab, x0 + 28, y + 11, if here { ACCENT } else { PALE });
            text_value(&mut b, x0 + 62, y + 30, name_value, if here { WHITE } else { PALE }, 22.0, here);
        }
        let (left_value, right_value) = (x0 + COLUMN + 20, x0 + l - 24);
        let shortcuts_title = pick(["Raccourcis", "Shortcuts", "Tastenkürzel", "Scorciatoie", "Atajos"]);
        let page = self.page.and_then(|k| menu_help::topics(self.device).into_iter().nth(k));
        text_value(&mut b, left_value + 12, y0 + 54, self.captures.as_ref().map(|v| v.title()).unwrap_or(page.as_ref().map_or(match self.shortcuts { Some(ShortcutPage::List) => shortcuts_title, Some(ShortcutPage::Choose) => pick(["Quelle action ?", "Which action?", "Welche Aktion?", "Quale azione?", "¿Qué acción?"]), None => self.tabs()[self.tab_value].1 }, |p| p.name)), WHITE, 28.0, true);
        font::fill_rect(&mut b, L, H, left_value + 12, y0 + 72, right_value - left_value - 24, 1, [48, 66, 104, 255]);
        if let Some(p) = &page {
            for (x, y, t, heading) in lay_out(p, right_value - left_value - 24) {
                let (c, size) = if heading { (ACCENT, HEADING) } else { ([214, 226, 244, 255], HELP) };
                text_value(&mut b, left_value + 12 + x, y, &t, c, size, heading);
            }
        }
        let full_width = right_value - left_value - 24;
        if let Some(v) = &self.captures {
            const DONE: [u8; 4] = [104, 214, 152, 255];
            for (rank, (i, row)) in v.rows().iter().enumerate().skip(v.first).take(VISIBLE).enumerate() {
                let (y, chosen) = (TOP + rank * STEP, i == v.line);
                if chosen { font::fill_rounded(&mut b, L, H, left_value, y, right_value - left_value, STEP - 6, 10.0, CHOSEN); }
                // A mark on the place where the player is.
                if row.here { font::fill_rounded(&mut b, L, H, left_value + 2, y + 10, 5, STEP - 26, 2.0, ACCENT); }
                text_value(&mut b, left_value + 16, y + 30, &row.name, WHITE, 23.0, row.here);
                text_value(&mut b, right_value - 12 - wide_value(&row.value, 23.0), y + 30, &row.value, if row.done { DONE } else if chosen { WHITE } else { PALE }, 23.0, false);
            }
            for (k, line) in wrap(&v.help(), full_width).iter().take(2).enumerate() { text_value(&mut b, left_value + 12, HELP_TOP + 26 * k, line, [186, 204, 232, 255], HELP, false); }
        }
        let lines_value = if page.is_some() || self.captures.is_some() { Vec::new() } else { self.lines_value() };
        for (rank, (i, line_value)) in lines_value.iter().enumerate().skip(self.first_data).take(VISIBLE).enumerate() {
            let y = TOP + rank * STEP;
            let here_value = self.here_value == Some(i);
            let (name_value, value, _, change) = self.texts(line_value, full_screen);
            if here_value && !matches!(line_value, Line::Help(..)) { font::fill_rounded(&mut b, L, H, left_value, y, right_value - left_value, STEP - 6, 10.0, CHOSEN); }
            let switch = self.switch(line_value, full_screen);
            let value = if switch.is_some() { String::new() } else { self.shown_value(line_value, here_value, value, change) };
            if let Some(on) = switch {
                let (x, y) = (right_value - 12 - 52, y + 9);
                font::fill_rounded(&mut b, L, H, x, y, 52, 26, 13.0, if on { [72, 178, 120, 255] } else { [58, 70, 98, 255] });
                font::fill_rounded(&mut b, L, H, x + if on { 29 } else { 3 }, y + 3, 20, 20, 10.0, if on || here_value { WHITE } else { PALE });
            }
            let inset = self.inset(line_value);
            let place = (right_value - left_value - 48 - inset).saturating_sub(if switch.is_some() { 52 } else { wide_value(&value, 23.0) });
            let mut name_value = name_value;
            while wide_value(&name_value, 23.0) > place && name_value.chars().count() > 4 { name_value = format!("{}…", name_value.trim_end_matches('…').chars().take(name_value.chars().count() - 2).collect::<String>()); }
            if inset > 0 { font::fill_rounded(&mut b, L, H, left_value + 16, y + 4, 3, STEP - 14, 1.0, ACCENT); }
            text_value(&mut b, left_value + 12 + inset, y + 30, &name_value, WHITE, 23.0, false);
            let end_value = right_value - 12 - wide_value(&value, 23.0);
            if let Line::Volume(k) = line_value {
                let (gauge, full_value) = (right_value - 360, 200 * choice().volumes[*k] as usize / 100);
                font::fill_rounded(&mut b, L, H, gauge, y + 17, 200, 8, 4.0, [60, 76, 110, 255]);
                if full_value >= 8 { font::fill_rounded(&mut b, L, H, gauge, y + 17, full_value, 8, 4.0, [150, 196, 255, 255]); }
            }
            text_value(&mut b, end_value, y + 30, &value, if here_value { WHITE } else { PALE }, 23.0, false);
        }
        // List longer than the space: scroll bar, in the right margin.
        let (n, first) = self.captures.as_ref().map_or((lines_value.len(), self.first_data), |v| (v.rows().len(), v.first));
        if n > VISIBLE {
            let rail = VISIBLE * STEP - 8;
            let cursor = (rail * VISIBLE / n).max(40);
            let y = TOP + (rail - cursor) * first.min(n - VISIBLE) / (n - VISIBLE);
            font::fill_rounded(&mut b, L, H, right_value + 6, TOP, 8, rail, 4.0, [32, 46, 78, 255]);
            font::fill_rounded(&mut b, L, H, right_value + 6, y, 8, cursor, 4.0, [118, 152, 208, 255]);
        }
        if page.is_none() { font::fill_rect(&mut b, L, H, left_value + 12, HELP_TOP - 34, right_value - left_value - 24, 1, [48, 66, 104, 255]); }
        let chosen_value = self.here_value.and_then(|i| lines_value.get(i)).cloned();
        if let Some(l) = &chosen_value { let (.., help, _) = self.texts(l, full_screen); 
            for (k, line) in wrap(help, right_value - left_value - 24).iter().enumerate() { text_value(&mut b, left_value + 12, HELP_TOP + 26 * k, line, [186, 204, 232, 255], HELP, false); }
        }
        // Preview of the chosen state, at the bottom of the column.
        let view_value = match &chosen_value { Some(Line::ChargeFast) => self.states.first().map(|e| save_states::Source::State(e.k)), Some(Line::State(k)) => Some(save_states::Source::State(*k)), Some(Line::Pcsx2(p)) => Some(save_states::Source::Pcsx2(p.clone())), _ => None };
        if let (Some(view_value), Some(l)) = (view_value, chosen_value.clone()) {
            if self.preview.as_ref().map(|a| &a.0) != Some(&l) { self.preview = Some((l, save_states::thumbnail(&view_value))); }
            if let Some(v) = self.preview.as_ref().and_then(|a| a.1.as_ref()) {
                let (x, y) = (x0 + (COLUMN - v.l) / 2, TOP + self.tabs().len() * TAB_STEP + VERSION_ROW + 4);
                for j in 0..v.h { for i in 0..v.l {
                    let (o, s) = (4 * ((y + j) * L + x + i), 3 * (j * v.l + i));
                    b[o..o + 3].copy_from_slice(&v.rgb[s..s + 3]);
                } }
                font::rounded_frame(&mut b, L, H, x - 1, y - 1, v.l + 2, v.h + 2, 2.0, 1.0, PALE);
            }
        }
        // Example of the chosen font: the game, stopped, only redraws its text when the menu closes.
        let n = choice().font_value as usize;
        if chosen_value == Some(Line::FontValue) && n > 0 && lines_value.len() + 2 <= VISIBLE {
            // Below the last line of the tab.
            sharp_font::example(n, sample(), SAMPLE_PIXELS, [left_value as f32 + 12.0, (TOP + lines_value.len() * STEP + 36) as f32], |x, y, v| {
                if x < L && y < H { let o = 4 * (y * L + x); for (k, t) in [240u32, 244, 250].into_iter().enumerate() { b[o + k] = ((b[o + k] as u32 * (255 - v as u32) + t * v as u32) / 255) as u8; } }
            });
        }
        let mut x = left_value + 12;
        for (button, what) in self.hints() {
            let w = wide_value(button, HINT);
            text_value(&mut b, x, y0 + h - 25, button, WHITE, HINT, false);
            text_value(&mut b, x + w + 8, y0 + h - 25, what, PALE, HINT, false);
            x += w + 8 + wide_value(what, HINT) + 22;
        }
        Image { width_value: L as u32, height_value: H as u32, rgba: b, key_value: Default::default(), name_value: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffx_assets::language_pack::Language;

    /// The player picks an action, then its buttons; the same buttons cannot serve twice; Square removes.
    #[test]
    fn shortcuts_by_hand() {
        use ps2_rt::frontend::{BTN_L3, BTN_R3};
        let _only = save_states::TRIAL_FOLDER.lock();
        std::env::set_var("FFX_SETTINGS", "/dev/null");
        ui_text::FORCED.set(Some(Language::English));
        let before = choice();
        rule(Choice { shortcuts: [0; SHORTCUTS.len()], fsr: false, mods: Mods::NONE, ..before });
        let mut m = Menu::new_value(true, 0, false);
        let press = |m: &mut Menu, b: u16| { m.button_value(b); m.button_value(0) };
        let go = |m: &mut Menu, l: &Line| { while m.here_value.and_then(|i| m.lines_value().get(i).cloned()).as_ref() != Some(l) { m.button_value(BTN_BOTTOM); m.button_value(0); } };
        let add = |m: &mut Menu, name: &str, buttons: u16| {
            let k = SHORTCUTS.iter().position(|n| *n == name).unwrap();
            go(m, &Line::AddShortcut);
            m.button_value(BTN_CROSS); m.button_value(0);
            assert_eq!(m.shortcuts, Some(ShortcutPage::Choose));
            go(m, &Line::Action(k));
            m.button_value(BTN_CROSS); m.button_value(0);
            assert_eq!(m.lines_value()[m.here_value.unwrap()], Line::Shortcut(k));
            m.button_value(buttons); m.button_value(0);
            k
        };
        go(&mut m, &Line::Shortcuts);
        press(&mut m, BTN_CROSS);
        assert_eq!(m.lines_value(), [Line::AddShortcut]);
        let fsr = add(&mut m, "fsr", BTN_L1 | BTN_R3);
        let voices = add(&mut m, "voices", BTN_L3);
        assert_eq!((choice().shortcuts[fsr], choice().shortcuts[voices]), (BTN_L1 | BTN_R3, BTN_L3));
        // R3 alone is inside L1 + R3: refused, and the player is told by what.
        let taken = add(&mut m, "gil", BTN_R3);
        assert!(choice().shortcuts[taken] == 0 && m.refused.unwrap().contains("FSR"), "{:?}", m.refused);
        assert_eq!(m.lines_value(), [Line::Shortcut(fsr), Line::Shortcut(voices), Line::AddShortcut]);
        // The buttons do what the line of the menu does.
        let (next, shown) = m.shortcut(fsr, false);
        assert!(next == NextValue::NothingValue && choice().fsr && shown.unwrap().starts_with("FSR : "));
        // Encounters: none, then those of the game, without the values in between.
        let encounters = SHORTCUTS.iter().position(|n| *n == "encounters").unwrap();
        assert_eq!([0, 1].map(|_| { m.shortcut(encounters, false); choice().mods.encounters }), [0, 100]);
        go(&mut m, &Line::Shortcut(voices));
        press(&mut m, BTN_SQUARE);
        assert_eq!((choice().shortcuts[voices], m.lines_value().len()), (0, 2));
        // Back: the tab, on its line.
        press(&mut m, BTN_ROUND);
        assert_eq!((m.shortcuts, m.lines_value()[m.here_value.unwrap()].clone()), (None, Line::Shortcuts));
        // Each action is a setting, or one of the three that do something else.
        for k in 0..SHORTCUTS.len() { assert!(k < 3 || m.change(&shortcut_line(k), &mut choice(), true), "{}", SHORTCUTS[k]); }
        rule(before);
    }

    /// Every tab name, line, value, help sentence, hint and the font sample fit, in the five languages, with letters that
    /// the menu font has.
    #[test]
    fn every_text_fits() {
        std::env::set_var("FFX_SETTINGS", "/dev/null");
        let d = std::env::temp_dir().join(format!("ffx_fit_{}", std::process::id()));
        let _only = save_states::TRIAL_FOLDER.lock();
        std::env::set_var("FFX_STATES", &d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(save_states::file_value(123), b"x").unwrap();
        // The longest ages: "59 min ago" and "400 days ago".
        for (k, seconds) in [(124, 59 * 60), (125, 400 * 86400)] {
            std::fs::write(save_states::file_value(k), b"x").unwrap();
            let file = std::fs::File::options().write(true).open(save_states::file_value(k)).unwrap();
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(seconds)).unwrap();
        }
        let font = fontdue::Font::from_bytes(&include_bytes!("launcher/fonts/DejaVuSans.ttf")[..], fontdue::FontSettings::default()).unwrap();
        let (left_value, right_value) = (FRAME[0] + COLUMN + 20, FRAME[0] + FRAME[2] - 20);
        let mut bad = std::collections::BTreeSet::new();
        for lang in Language::ALL {
            crate::ui_text::FORCED.set(Some(lang));
            let mut check = |what: &str, t: &str, body_value: f32, bold: bool, room: usize| {
                let w = font::text_width(t, body_value, bold).ceil() as usize;
                if w > room { bad.insert(format!("{lang:?} {what}: {w} > {room}: {t}")); }
                for c in t.chars() { if font::button(c).is_none() && font.lookup_glyph_index(c) == 0 { bad.insert(format!("{lang:?} no glyph {c:?}")); } }
            };
            use self_update::{Failure, State};
            for update in [State::Downloading(100), State::Ready, State::Failed(Failure::Download), State::Failed(Failure::Damaged), State::Failed(Failure::Folder), State::Idle] {
                self_update::pretend(update);
                let mut m = Menu::new_value(true, 0, false);
                m.tab_value = m.tabs().len() - 1;
                assert_eq!((m.tabs().len(), &m.lines_value()[0]), (8, &Line::Update));
                m.here_value = Some(0);
                for confirm in [false, true] {
                    m.confirm = confirm;
                    let (name_value, value, help, arrows) = m.texts(&Line::Update, false);
                    let value = m.shown_value(&Line::Update, true, value, arrows);
                    check("name", &name_value, 23.0, false, (right_value - left_value - 48).saturating_sub(font::text_width(&value, 23.0, false) as usize));
                    for (k, line) in wrap(help, right_value - left_value - 24).iter().enumerate() { check("help", line, HELP, false, if k < 2 { right_value - left_value - 24 } else { 0 }); }
                }
            }
            // Pages of the shortcuts: every action, with the longest buttons, with an answer awaited or refused.
            {
                let mut m = Menu::new_value(true, 0, false);
                m.here_value = Some(0);
                let room = right_value - left_value - 24;
                for page in [ShortcutPage::List, ShortcutPage::Choose] {
                    m.shortcuts = Some(page);
                    let all = m.hints();
                    let w: usize = all.iter().map(|(a, t)| font::text_width(a, HINT, false) as usize + font::text_width(t, HINT, false) as usize + 8).sum::<usize>() + 22 * (all.len() - 1);
                    check("hints of the shortcuts", "", HINT, false, 0); assert!(w <= room, "{lang:?} hints of the shortcuts {w} > {room}");
                }
                let mut measure = |what: &str, t: &str, room: usize| {
                    check(what, t, if what == "help" { HELP } else { 23.0 }, false, room);
                };
                for l in (0..SHORTCUTS.len()).flat_map(|k| [Line::Shortcut(k), Line::Action(k)]).chain([Line::Shortcuts, Line::AddShortcut]) {
                    for asked in [false, true] {
                        if let Line::Shortcut(k) = l { (m.entry_for, m.entry_value) = (Some(k), asked.then_some((false, 0))); }
                        let (name, value, help, _) = m.texts(&l, false);
                        let value = if matches!(l, Line::Shortcut(_)) && !asked { Mods::name_of(ps2_rt::frontend::BTN_L1 | ps2_rt::frontend::BTN_R1 | BTN_SQUARE) } else { value };
                        measure("name", &name, right_value - left_value - 48 - font::text_width(&value, 23.0, false) as usize);
                        for (k, line) in wrap(help, room).iter().enumerate() { measure("help", line, if k < 2 { room } else { 0 }); }
                    }
                }
            }
            for (window, title) in [(true, false), (false, false), (true, true)] {
                let hints = |m: &Menu, check: &mut dyn FnMut(&str, &str, f32, bool, usize)| {
                    let all = m.hints();
                    let w: usize = all.iter().map(|(a, t)| font::text_width(a, HINT, false) as usize + font::text_width(t, HINT, false) as usize + 8).sum::<usize>() + 22 * (all.len() - 1);
                    let room = right_value - left_value - 24;
                    for (a, t) in &all { check("hint", &format!("{a}{t}"), HINT, false, if w > room { 0 } else { room }); }
                };
                let mut m = Menu::new_value(window, 0, title);
                for tab in 0..m.tabs().len() {
                    (m.tab_value, m.first_data, m.here_value) = (tab, 0, None);
                    check("tab", m.tabs()[tab].1, 22.0, true, COLUMN - 62 - 16);
                    check("version", &installed(), HINT, false, COLUMN - 62 - 16);
                    check("title", m.tabs()[tab].1, 28.0, true, right_value - left_value - 24);
                    hints(&m, &mut check);
                    if m.tabs()[tab].0 == Tab::Mods {
                        let mut v = captures::View::new(&choice(), VISIBLE);
                        for place in 0..=captures::PLACES {
                            let line = |m: &Menu, v: &captures::View, check: &mut dyn FnMut(&str, &str, f32, bool, usize)| {
                                let row = &v.rows()[v.line];
                                check("place", &row.name, 23.0, true, right_value - left_value - 60 - font::text_width(&row.value, 23.0, false) as usize);
                                check("title", v.title(), 28.0, true, right_value - left_value - 24);
                                // The names are those of the disc, unknown here: only the sentences without a list are measured.
                                if !v.help().contains(", ") { for (k, l) in wrap(&v.help(), right_value - left_value - 24).iter().enumerate() { check("help", l, HELP, false, if k < 2 { right_value - left_value - 24 } else { 0 }); } }
                                let _ = m;
                            };
                            line(&m, &v, &mut check);
                            v.press(BTN_CROSS);
                            assert!(v.in_place() && !v.rows().is_empty());
                            for _ in 0..v.rows().len() { line(&m, &v, &mut check); v.press(BTN_BOTTOM); }
                            m.captures = Some(v);
                            hints(&m, &mut check);
                            v = m.captures.take().unwrap();
                            v.press(BTN_ROUND);
                            assert_eq!(v.line, place);
                            m.captures = Some(v);
                            hints(&m, &mut check);
                            v = m.captures.take().unwrap();
                            v.press(BTN_BOTTOM);
                        }
                    }
                    if m.tabs()[tab].0 == Tab::Help {
                        use menu_help::Device::*;
                        for (k, p) in [Keyboard, Pad, Handheld, Android].into_iter().flat_map(|d| menu_help::topics(d).into_iter().enumerate()).collect::<Vec<_>>().iter() {
                            let k = *k;
                            m.page = Some(k);
                            hints(&m, &mut check);
                            check("page", p.name, 28.0, true, right_value - left_value - 24);
                            for (x, y, t, heading) in lay_out(p, right_value - left_value - 24) {
                                check("page text", &t, if heading { HEADING } else { HELP }, heading, if y > PAGE_BOTTOM { 0 } else if heading && p.buttons { 164 } else { right_value - left_value - 24 - x });
                            }
                        }
                        m.page = None;
                    }
                    // Every family open, one after the other: their lines and all the others are measured.
                    let families: Vec<Group> = m.closed_lines().into_iter().filter_map(|l| match l { Line::Family(g) => Some(g), _ => None }).collect();
                    for family in std::iter::once(None).chain(families.into_iter().map(Some)) {
                    m.open = family;
                    let mut i = 0;
                    while i < m.lines_value().len() {
                        m.here_value = Some(i);
                        hints(&m, &mut check);
                        // As many steps to the right as the longest list of values has.
                        for _ in 0..10 {
                            let line_value = m.lines_value()[i].clone();
                            let mut change = false;
                            for (entry_value, confirm, action) in [(false, false, 0), (false, false, 1), (false, false, 2), (false, true, 0), (false, true, 1), (false, true, 2), (true, false, 0)] {
                                let asks = matches!(line_value, Line::Quit | Line::Restart | Line::ChargeFast | Line::State(_) | Line::Pcsx2(_));
                                if confirm && !asks || action > 0 && !matches!(line_value, Line::State(_)) || entry_value && line_value != Line::Buttons { continue; }
                                (m.confirm, m.action, m.entry_value) = (confirm, action, entry_value.then_some((false, 0)));
                                let (name_value, value, help, arrows) = m.texts(&line_value, false);
                                change = arrows;
                                let value = m.shown_value(&line_value, true, value, arrows);
                                for (k, line) in wrap(help, right_value - left_value - 24).iter().enumerate() { check("help", line, HELP, false, if k < 2 { right_value - left_value - 24 } else { 0 }); }
                                if let Line::Volume(_) = line_value {
                                    check("volume name", &name_value, 23.0, false, right_value - 360 - left_value - 20);
                                    check("volume value", &value, 23.0, false, 360 - 200 - 20);
                                } else if !matches!(line_value, Line::Pcsx2(_)) {
                                    let taken = font::text_width(&value, 23.0, false) as usize;
                                    check("name", &name_value, 23.0, false, (right_value - left_value - 48 - m.inset(&line_value)).saturating_sub(taken));
                                }
                            }
                            (m.confirm, m.action, m.entry_value) = (false, 0, None);
                            if !change || matches!(line_value, Line::State(_) | Line::FullScreen) { break; }
                            m.button_value(BTN_RIGHT);
                            m.button_value(0);
                        }
                        i += 1;
                    }
                    }
                }
            }
            check("sample", sample(), SAMPLE_PIXELS, false, right_value - left_value - 24);
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(bad.is_empty(), "\n{}", bad.into_iter().collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn traversal() {
        std::env::set_var("FFX_SETTINGS", "/dev/null");
        let d = std::env::temp_dir().join(format!("ffx_etats_{}", std::process::id()));
        let _only = save_states::TRIAL_FOLDER.lock();
        std::env::set_var("FFX_STATES", &d);
        crate::ui_text::FORCED.set(Some(Language::English));
        std::fs::create_dir_all(&d).unwrap();
        for k in 1..=12 { std::fs::write(save_states::file_value(k), b"x").unwrap(); }
        let mut m = Menu::new_value(true, BTN_SELECT, false);
        let mut press = |m: &mut Menu, b: u16| { let s = m.button_value(b); m.button_value(0); s };
        assert_eq!(m.button_value(BTN_SELECT), NextValue::NothingValue); // still held since opening
        m.button_value(0);
        // Quit asks for two presses; moving cancels the request.
        press(&mut m, BTN_TOP);
        assert_eq!(press(&mut m, BTN_CROSS), NextValue::Redraw);
        press(&mut m, BTN_TOP); press(&mut m, BTN_BOTTOM);
        assert_eq!(press(&mut m, BTN_CROSS), NextValue::Redraw);
        assert_eq!(press(&mut m, BTN_CROSS), NextValue::QuitValue);
        // Every line of every tab draws and responds without panic.
        for _ in 0..7 {
            press(&mut m, BTN_R1);
            for _ in 0..m.lines_value().len() { press(&mut m, BTN_RIGHT); press(&mut m, BTN_LEFT); m.here_value.get_or_insert(0); m.image(false); press(&mut m, BTN_BOTTOM); }
        }
        // A sigil is given only at the second press, and never asked for twice.
        while m.tabs()[m.tab_value].0 != Tab::Mods { press(&mut m, BTN_R1); }
        mods::SIGILS_TO_GIVE.store(0, Relaxed);
        mods::SIGILS_OWNED.store(0, Relaxed);
        m.unfold(Group::Sigils);
        m.here_value = m.lines_value().iter().position(|l| *l == Line::Sigil(3));
        press(&mut m, BTN_CROSS); m.image(false);
        assert!(m.confirm && mods::SIGILS_TO_GIVE.load(Relaxed) == 0);
        press(&mut m, BTN_ROUND);
        assert!(!m.confirm && mods::SIGILS_TO_GIVE.load(Relaxed) == 0);
        press(&mut m, BTN_CROSS); press(&mut m, BTN_CROSS);
        assert_eq!(mods::SIGILS_TO_GIVE.load(Relaxed), 1 << 3);
        press(&mut m, BTN_CROSS);
        assert!(!m.confirm);
        m.fold();
        // Speed combination: the Cross that opens the entry does not count, nor do the arrows; START cancels.
        while m.tabs()[m.tab_value].0 != Tab::Mods { press(&mut m, BTN_R1); }
        // The difficulty family opens on its line, and Circle closes it from any of its lines.
        m.here_value = Some(1);
        press(&mut m, BTN_CROSS);
        assert_eq!((m.lines_value().len(), m.here_value), (12, Some(1)));
        press(&mut m, BTN_BOTTOM); press(&mut m, BTN_BOTTOM); m.image(false);
        press(&mut m, BTN_ROUND);
        assert_eq!((m.lines_value().len(), m.here_value), (6, Some(1)));
        m.unfold(Group::Tempo);
        m.here_value = m.lines_value().iter().position(|l| matches!(l, Line::Buttons));
        for (b, expected) in [(BTN_START, "\u{e003} \u{e008}"), (BTN_TOP, "\u{e003} \u{e008}"), (BTN_L1 | BTN_ROUND, "\u{e002} \u{e005}")] {
            if m.entry_value.is_none() { press(&mut m, BTN_CROSS); }
            m.image(false); press(&mut m, b);
            assert_eq!(choice().mods.buttons_name(), expected);
        }
        assert!(m.entry_value.is_none());
        // Saves: no limit; delete asks for two presses, and Circle cancels.
        while m.tabs()[m.tab_value].0 != Tab::States { press(&mut m, BTN_R1); }
        m.here_value = Some(0);
        while m.here_value != Some(12) { press(&mut m, BTN_BOTTOM); }
        let Line::State(k) = m.lines_value()[12] else { panic!() };
        press(&mut m, BTN_LEFT);
        press(&mut m, BTN_CROSS); press(&mut m, BTN_ROUND);
        assert!(save_states::file_value(k).exists());
        press(&mut m, BTN_CROSS); m.image(false);
        assert_eq!(press(&mut m, BTN_CROSS), NextValue::Redraw);
        assert!(!save_states::file_value(k).exists());
        assert_eq!((m.lines_value().len(), m.here_value, m.action), (12, Some(11), 0));
        m.image(false);
        std::fs::remove_dir_all(&d).unwrap();
        // Circle: lines, then tabs, then close.
        assert_eq!(press(&mut m, BTN_ROUND), NextValue::Redraw);
        assert_eq!(press(&mut m, BTN_ROUND), NextValue::Close);
        assert_eq!(Menu::new_value(true, 0, false).button_value(BTN_SELECT), NextValue::Close);
        // Title screen: the first line loads the latest save, without a question.
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(save_states::file_value(3), b"x").unwrap();
        assert_eq!(Menu::new_value(true, 0, true).button_value(BTN_CROSS), NextValue::Charge(save_states::file_value(3)));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(Menu::new_value(true, 0, true).button_value(BTN_CROSS), NextValue::NothingValue);
    }
}
