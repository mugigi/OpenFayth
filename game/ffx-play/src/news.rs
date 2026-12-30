//! What a new version brings: a short panel, once, the first time that the updated game starts.
use crate::{launcher::font, ui_text::{self, pick}, update::VERSION};
use ffx_engine::map::Image;

/// 1.3.3 -> 10303.
pub const CURRENT: u32 = number(VERSION);

const fn number(version: &str) -> u32 {
    let (b, mut parts, mut k, mut i) = (version.as_bytes(), [0u32; 3], 0, 0);
    while i < b.len() { if b[i] == b'.' { k += 1 } else { parts[k] = parts[k] * 10 + (b[i] - b'0') as u32 } i += 1; }
    parts[0] * 10000 + parts[1] * 100 + parts[2]
}

/// The versions, newest first, with their main changes: what matters to a player, one short sentence each.
fn versions(keyboard: bool) -> Vec<(&'static str, Vec<String>)> {
    let select = ui_text::SELECT;
    let mut v = vec![
        pick(["Triche : les récompenses de Wakka au blitzball sont plus faciles.", "Cheats: Wakka's blitzball rewards are easier to win.", "Cheats: Wakkas Blitzball-Preise sind leichter zu gewinnen.", "Trucchi: i premi di Wakka al blitzball sono più facili.", "Trucos: los premios de Wakka en blitzbol son más fáciles."]).to_string(),
        pick(["Mods : la liste des monstres capturés, lieu par lieu.", "Mods: the list of captured monsters, place by place.", "Mods: die Liste der gefangenen Monster, Ort für Ort.", "Mods: l'elenco dei mostri catturati, luogo per luogo.", "Mods: la lista de monstruos capturados, lugar por lugar."]).to_string(),
        pick(["Les Points de Compétences sont maintenant dans Triche.", "Ability Points are now under Cheats.", "Die Abilitypunkte stehen jetzt unter Cheats.", "I Punti Abilità sono ora in Trucchi.", "Los puntos de habilidad están ahora en Trucos."]).to_string(),
        pick(["Cartes NVIDIA : l'utilisation du GPU s'affiche avec les FPS.", "NVIDIA cards: the GPU usage is shown with the FPS.", "NVIDIA-Karten: Die GPU-Auslastung steht bei den FPS.", "Schede NVIDIA: l'uso della GPU appare con gli FPS.", "Tarjetas NVIDIA: el uso de la GPU aparece con los FPS."]).to_string()];
    if !keyboard {
        v.insert(0, pick(["Ce menu s'ouvre en gardant {s} appuyé, même en plein combat. START puis SELECT ne sert plus.", "Hold {s} to open this menu, even in the middle of a battle. START then SELECT is gone.",
            "Halte {s} gedrückt, um dieses Menü zu öffnen, sogar im Kampf. START und dann SELECT entfällt.", "Tieni premuto {s} per aprire questo menu, anche in battaglia. START e poi SELECT non serve più.",
            "Mantén {s} para abrir este menú, incluso en combate. START y luego SELECT ya no se usa."]).replace("{s}", select));
    }
    let smooth = pick(["Fluidité : elle ne se coupe plus au début des combats.", "Smoother motion no longer stops when a battle begins.", "Die flüssigere Bewegung setzt zu Beginn eines Kampfes nicht mehr aus.",
        "La fluidità non si interrompe più all'inizio delle battaglie.", "La fluidez ya no se corta al empezar un combate."]).to_string();
    let last = vec![
        pick(["Interface : importe tes sauvegardes de PCSX2, Steam, PS3, PS Vita ou Switch.", "Interface: import your saves from PCSX2, Steam, PS3, PS Vita or Switch.", "Anzeige: Importiere deine Spielstände von PCSX2, Steam, PS3, PS Vita oder Switch.", "Interfaccia: importa i tuoi salvataggi da PCSX2, Steam, PS3, PS Vita o Switch.", "Interfaz: importa tus partidas de PCSX2, Steam, PS3, PS Vita o Switch."]).to_string(),
        pick(["Beaucoup moins de mémoire utilisée pendant les longs combats.", "Much less memory used in long battles.", "Deutlich weniger Speicherverbrauch in langen Kämpfen.", "Molta meno memoria usata nelle battaglie lunghe.", "Mucha menos memoria usada en los combates largos."]).to_string(),
        pick(["Fluidité : le premier sort d'un combat ne la fait plus baisser.", "Smoother motion no longer drops at the first spell of a battle.", "Die flüssigere Bewegung bricht beim ersten Zauber eines Kampfes nicht mehr ein.", "La fluidità non cala più al primo incantesimo di una battaglia.", "La fluidez ya no baja con el primer hechizo de un combate."]).to_string()];
    let new = vec![
        pick(["Interface > Raccourcis : choisis une action, puis les boutons qui la déclenchent.", "Interface > Shortcuts: choose an action, then the buttons that start it.", "Anzeige > Tastenkürzel: Wähle eine Aktion, dann die Tasten dafür.", "Interfaccia > Scorciatoie: scegli un'azione, poi i pulsanti che la avviano.", "Interfaz > Atajos: elige una acción y los botones que la activan."]).to_string(),
        pick(["Ombres réalistes : bien plus légères.", "Realistic shadows: much lighter to run.", "Echte Schatten: viel weniger Rechenlast.", "Ombre realistiche: molto più leggere.", "Sombras realistas: mucho más ligeras."]).to_string(),
        pick(["Mods : les sceaux des armes ultimes un par un, et l'Al Bhed traduit (Triche).", "Mods: celestial weapon sigils one by one, and Al Bhed translated (Cheats).", "Mods: Siegel der Solaris-Waffen einzeln, und Al Bhed übersetzt (Cheats).", "Mod: i sigilli delle armi finali uno a uno e l'Al Bhed tradotto (Trucchi).", "Mods: los sellos de las armas finales uno a uno y el Al Bhed traducido (Trucos)."]).to_string(),
        pick(["Modèles détaillés : le bras d'Auron est réparé en combat.", "Detailed models: Auron's arm is fixed in battle.", "Detaillierte Modelle: Aurons Arm stimmt nun im Kampf.", "Modelli dettagliati: il braccio di Auron è corretto in battaglia.", "Modelos detallados: el brazo de Auron ya se ve bien en combate."]).to_string()];
    vec![("1.3.6", new), ("1.3.5", last), ("1.3.4", vec![smooth]), ("1.3.3", v)]
}

/// Whether a player who last saw the news of `seen` has something to read.
pub fn waiting(seen: u32) -> bool { seen < CURRENT && versions(false).iter().any(|v| number(v.0) > seen) }

const L: usize = 960;
const H: usize = 720;
const FRAME: [usize; 4] = [110, 90, 740, 540];
const BODY: f32 = 23.0;

fn wrap(t: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in t.split(' ') {
        let last = lines.last_mut().unwrap();
        let longer = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
        if last.is_empty() || font::text_width(&longer, BODY, false) as usize <= room { *last = longer } else { lines.push(word.into()) }
    }
    lines
}

/// Lines of the panel: baseline, text, first line of a paragraph. A player who skipped versions sees theirs too, as far as
/// there is room.
fn lines(seen: u32, keyboard: bool) -> Vec<(usize, String, bool)> {
    let (mut out, mut y) = (Vec::new(), FRAME[1] + 122);
    for (version, changes) in versions(keyboard).into_iter().filter(|v| number(v.0) > seen) {
        for t in changes {
            let t = if version == VERSION { t } else { format!("{version} : {t}") };
            let cut = wrap(&t, FRAME[2] - 110);
            if y + 30 * cut.len() > FRAME[1] + FRAME[3] - 70 { return out; }
            for (k, l) in cut.into_iter().enumerate() { out.push((y, l, k == 0)); y += 30; }
            y += 18;
        }
    }
    out
}

/// The panel, on the 4:3 screen of the menu.
pub fn image(seen: u32, keyboard: bool) -> Image {
    let mut b = vec![0u8; L * H * 4];
    let [x, y, l, h] = FRAME;
    font::fill_rounded(&mut b, L, H, x, y, l, h, 20.0, [13, 20, 38, 255]);
    font::rounded_frame(&mut b, L, H, x + 1, y + 1, l - 2, h - 2, 20.0, 2.0, [70, 98, 150, 255]);
    font::trace_text(&mut b, L, H, x as f32 + 36.0, y as f32 + 58.0, &title(), [240, 244, 250, 255], 28.0, true);
    font::fill_rect(&mut b, L, H, x + 36, y + 78, l - 72, 1, [48, 66, 104, 255]);
    for (y, text, first) in lines(seen, keyboard) {
        if first { font::fill_rounded(&mut b, L, H, x + 38, y - 12, 8, 8, 4.0, [122, 184, 255, 255]); }
        font::trace_text(&mut b, L, H, x as f32 + 62.0, y as f32, &text, [226, 234, 248, 255], BODY, false);
    }
    let button = if keyboard { "X" } else { ui_text::CROSS };
    let play = format!("{button}  {}", pick(["Jouer", "Play", "Spielen", "Gioca", "Jugar"]));
    let w = font::text_width(&play, BODY, true);
    font::trace_text(&mut b, L, H, (x + l - 36) as f32 - w, (y + h) as f32 - 28.0, &play, [122, 184, 255, 255], BODY, true);
    Image { width_value: L as u32, height_value: H as u32, rgba: b, key_value: Default::default(), name_value: None }
}

fn title() -> String { format!("{} {VERSION}", pick(["Nouveau dans OpenFayth", "New in OpenFayth", "Neu in OpenFayth", "Novità di OpenFayth", "Novedades de OpenFayth"])) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sentence_fits() {
        assert_eq!((number("1.3.3"), number("2.10.0")), (10303, 21000));
        assert_eq!(versions(false)[0].0, VERSION, "the news of this version are written");
        assert!(waiting(0) && waiting(CURRENT - 1) && !waiting(CURRENT));
        for lang in ffx_assets::language_pack::Language::ALL {
            ui_text::FORCED.set(Some(lang));
            for keyboard in [false, true] {
                let shown = lines(CURRENT - 1, keyboard);
                assert_eq!(shown.iter().filter(|l| l.2).count(), versions(keyboard)[0].1.len(), "{lang:?}");
                for (_, t, _) in shown { assert!(font::text_width(&t, BODY, false) as usize <= FRAME[2] - 110, "{lang:?} {t}"); }
            }
            assert!(font::text_width(&title(), 28.0, true) as usize <= FRAME[2] - 72);
        }
    }
}
