//! Words drawn inside the interface sheets (PAUSE, BRAVO, menu titles...), redrawn with the font chosen by the player.
//! Each sheet is recognised by the hash of its bytes: an unknown sheet stays untouched.
//! Over artwork a word keeps its original drawing, unless its `Kind` says how to redraw what lies under it.
use crate::{button_style::{self, Place, Style}, map::Image, sharp_font::{self, SMOOTHNESS}};
use std::{collections::HashMap, sync::{Arc, Mutex}};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language { French, English, German, Italian, Spanish }
/// One word: `id` is shared by all languages, `rect` is (x, y, width, height) in game texels around this word only.
/// `tight`: the word touches a neighbour on a transparent background, the rectangle border is not checked.
pub struct Word { pub id: &'static str, pub rect: [usize; 4], pub text: &'static str, pub italic: bool, pub tight: bool, pub kind: Kind }
/// What lies under the word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Transparent or flat background.
    Plain,
    /// Damage digit: same as `Plain` but keeps the full size of the original.
    Digit,
    /// Banner or pill: each row of the background goes from the left edge of `rect` to its right edge.
    Banner,
    /// Battle popup over a ringed halo (`rect` of the halo); halo and word are both redrawn.
    Ring([usize; 4]),
    /// Guard popup: word over a shield, both redrawn.
    Shield,
    /// White ">>>" of a banner (`rect` of the banner), drawn as shapes; `text` is not used.
    Chevrons,
    /// White left arrow of a banner, same.
    Arrow,
}
/// `file`: number of the sheet on the disc (same on every PAL disc).
pub struct Sheet { pub file: u16, pub hash: u64, pub size: [usize; 2], pub words: &'static [Word] }
const fn w(id: &'static str, rect: [usize; 4], text: &'static str, italic: bool) -> Word { Word { id, rect, text, italic, tight: false, kind: Kind::Plain } }
const fn t(id: &'static str, rect: [usize; 4], text: &'static str, italic: bool) -> Word { Word { id, rect, text, italic, tight: true, kind: Kind::Plain } }
const fn art(id: &'static str, rect: [usize; 4], text: &'static str, kind: Kind) -> Word { Word { id, rect, text, italic: false, tight: false, kind } }
const CHEVRONS: Word = art("chevrons", [30, 98, 32, 11], ">>>", Kind::Chevrons);
const ARROW: Word = art("arrow", [116, 97, 24, 12], "<", Kind::Arrow);
const MISS: Kind = Kind::Ring([55, 96, 83, 15]);
const KILL: Kind = Kind::Ring([0, 112, 164, 16]);
const fn digit(id: &'static str, n: usize) -> Word { Word { id, rect: [112 + n % 5 * 12, 64 + n / 5 * 16, 12, 16], text: id, italic: false, tight: true, kind: Kind::Digit } }
/// Damage digits of the battle sheet 416 (`TOAdpBtlDamageNumRGBA`), the same in every language.
static DIGITS: [Word; 10] = [digit("0", 0), digit("1", 1), digit("2", 2), digit("3", 3), digit("4", 4), digit("5", 5), digit("6", 6), digit("7", 7), digit("8", 8), digit("9", 9)];
/// "NEW" pill of the icon sheet 420, the same in every language.
static PILLS: [Word; 1] = [art("new", [176, 39, 38, 12], "NEW", Kind::Banner)];

pub static SHEETS: [(Language, &[Sheet]); 5] = [
    (Language::French, &[
        Sheet { file: 416, hash: 0x2af9c8dd7d870baf, size: [256, 256], words: &[
            t("pause", [70, 0, 84, 23], "PAUSE", false),
            t("great", [0, 23, 172, 24], "BRAVO !", false),
            t("immunities", [0, 48, 104, 14], "GARDE", false),
            w("magic", [0, 63, 105, 15], "Magie", false),
            w("strength", [0, 79, 105, 15], "Force", false),
            w("info", [114, 49, 52, 15], "Infos", false),
            w("switch", [0, 144, 76, 17], "Relève", false),
            t("commands", [86, 148, 78, 12], "Commandes", false),
            t("scan_data", [23, 161, 77, 14], "Infos scan", false),
            art("sub", [29, 98, 33, 11], "SUB", Kind::Banner),
            art("top", [114, 98, 33, 11], "TOP", Kind::Banner),
            art("turbo_banner", [23, 112, 100, 12], "OVERDRIVE!", Kind::Banner),
            art("tips", [31, 128, 76, 12], "ASTUCES", Kind::Banner)] },
        Sheet { file: 417, hash: 0x1a7392b39556e0c8, size: [256, 256], words: &[
            w("hp", [95, 0, 23, 13], "HP", false),
            w("mp", [127, 0, 23, 13], "MP", false),
            w("next", [158, 0, 72, 13], "suivant", false),
            w("ap", [94, 14, 24, 15], "PC", false),
            w("gil", [119, 14, 40, 15], "GILS", false),
            w("mode", [159, 14, 36, 15], "type", false),
            w("sphere_level", [205, 15, 43, 15], "Niv.E", false),
            w("location", [138, 112, 52, 14], "Lieu", false),
            w("overdrive", [0, 221, 82, 15], "OVERDRIVE", false),
            w("time", [95, 246, 49, 10], "TEMPS", false),
            t("help", [166, 238, 72, 9], "AIDE", false),
            t("file", [166, 247, 72, 9], "FICHIER", false)] },
        Sheet { file: 420, hash: 0xd194e344e942efed, size: [256, 128], words: &[
            t("mp_popup", [0, 96, 40, 12], "MP", false),
            art("miss", [70, 98, 53, 11], "RATÉ", MISS),
            art("overkill", [34, 113, 100, 13], "OVERKILL", KILL),
            art("guard", [168, 106, 58, 13], "GARDE", Kind::Shield)] },
        Sheet { file: 421, hash: 0xde0d7eaaa453f978, size: [512, 128], words: &[
            w("overdrive_modes", [0, 0, 170, 14], "Types d'Overdrive", true),
            w("auto_abilities", [0, 14, 170, 14], "Compétences Automatiques", true),
            w("skills", [0, 28, 170, 14], "Spéciaux", true),
            w("special", [0, 42, 170, 14], "Techniques", true),
            w("black_magic", [0, 56, 170, 14], "Magie Noire", true),
            w("white_magic", [0, 70, 170, 14], "Magie Blanche", true),
            w("equipment", [0, 84, 170, 14], "Equipement", true),
            w("abilities", [0, 98, 170, 14], "Compétences", true),
            w("items_needed", [0, 112, 170, 14], "Objets Nécessaires", true),
            w("stock", [170, 0, 170, 14], "Possessions", true),
            w("ap_earned", [170, 14, 170, 14], "Points de Compétences", true),
            w("items", [170, 28, 170, 14], "Objets", true),
            w("gil_title", [170, 42, 170, 14], "Gils", true),
            w("keep", [170, 56, 170, 14], "Garder", true),
            w("discard", [170, 70, 170, 14], "Jeter", true),
            w("ability_to_learn", [170, 84, 170, 14], "Compétences", true),
            w("item_cost", [170, 98, 170, 14], "Objets Nécessaires", true),
            w("attribute_to_raise", [170, 112, 170, 14], "Caractéristiques", true),
            w("abilities_equipped", [340, 0, 172, 14], "Equipement Actuel", true),
            w("abilities_count", [340, 14, 172, 14], "Compétences", true),
            w("total", [340, 28, 172, 14], "Total", true)] },
    ]),
    (Language::English, &[
        Sheet { file: 416, hash: 0xe529c65a2f1225e5, size: [256, 256], words: &[
            t("pause", [70, 0, 84, 23], "PAUSE", false),
            t("great", [0, 23, 172, 24], "GREAT", false),
            t("immunities", [0, 48, 104, 14], "Immunities:", false),
            w("magic", [0, 63, 105, 15], "Magic:", false),
            w("strength", [0, 79, 105, 15], "Strength:", false),
            w("info", [114, 49, 52, 15], "Info", false),
            w("switch", [0, 144, 76, 17], "Switch", false),
            t("commands", [86, 148, 78, 12], "Commands", false),
            t("scan_data", [23, 161, 77, 14], "Scan data", false),
            art("sub", [29, 98, 33, 11], "SUB", Kind::Banner),
            art("top", [110, 98, 40, 11], "MAIN", Kind::Banner),
            art("turbo_banner", [22, 112, 95, 12], "OVERDRIVE", Kind::Banner),
            art("tips", [14, 128, 144, 12], "TRIGGER COMMAND", Kind::Banner)] },
        Sheet { file: 417, hash: 0x71fbe8c573bf343b, size: [256, 256], words: &[
            w("hp", [95, 0, 23, 13], "HP", false),
            w("mp", [127, 0, 23, 13], "MP", false),
            w("next", [158, 0, 72, 13], "Next", false),
            w("ap", [94, 14, 24, 15], "AP", false),
            w("gil", [119, 14, 40, 15], "Gil", false),
            w("mode", [159, 14, 36, 15], "Mode", false),
            w("sphere_level", [205, 15, 43, 15], "S.LVL", false),
            w("location", [136, 113, 64, 13], "Location", false),
            w("overdrive", [0, 221, 82, 15], "OVERDRIVE", false),
            w("time", [95, 246, 49, 10], "TIME", false),
            t("help", [166, 238, 72, 9], "HELP", false),
            t("file", [166, 247, 72, 9], "FILE", false)] },
        Sheet { file: 420, hash: 0x1b13f9f51bbcb306, size: [256, 128], words: &[
            t("mp_popup", [0, 96, 40, 12], "MP", false),
            art("miss", [69, 98, 48, 11], "MISS", MISS),
            art("overkill", [34, 113, 100, 13], "OVERKILL", KILL),
            art("guard", [164, 106, 68, 13], "IMMUNE", Kind::Shield)] },
        Sheet { file: 421, hash: 0x2a274b8041f9f9a8, size: [512, 128], words: &[
            w("overdrive_modes", [0, 0, 170, 14], "Overdrive Modes", true),
            w("auto_abilities", [0, 14, 170, 14], "Auto-Abilities", true),
            w("skills", [0, 28, 170, 14], "Skills", true),
            w("special", [0, 42, 170, 14], "Special", true),
            w("black_magic", [0, 56, 170, 14], "Black Magic", true),
            w("white_magic", [0, 70, 170, 14], "White Magic", true),
            w("equipment", [0, 84, 170, 14], "Equipment", true),
            w("abilities", [0, 98, 170, 14], "Abilities", true),
            w("items_needed", [0, 112, 170, 14], "Items Needed", true),
            w("stock", [170, 0, 170, 14], "Stock", true),
            w("ap_earned", [170, 14, 170, 14], "AP Earned", true),
            w("items", [170, 28, 170, 14], "Items", true),
            w("gil_title", [170, 42, 170, 14], "Gil", true),
            w("keep", [170, 56, 170, 14], "Keep", true),
            w("discard", [170, 70, 170, 14], "Discard", true),
            w("ability_to_learn", [170, 84, 170, 14], "Ability to Learn", true),
            w("item_cost", [170, 98, 170, 14], "Item Cost", true),
            w("attribute_to_raise", [170, 112, 170, 14], "Attribute to Raise", true),
            w("abilities_equipped", [340, 0, 172, 14], "Abilities Equipped", true),
            w("abilities_count", [340, 14, 172, 14], "Abilities", true),
            w("total", [340, 28, 172, 14], "Total", true)] },
    ]),
    (Language::German, &[
        Sheet { file: 416, hash: 0xe9f231c39c117dd0, size: [256, 256], words: &[
            t("pause", [70, 0, 84, 23], "PAUSE", false),
            t("great", [0, 23, 172, 24], "SUPER", false),
            t("immunities", [0, 48, 104, 14], "IMMUN", false),
            w("magic", [0, 63, 105, 15], "Magie", false),
            w("strength", [0, 79, 105, 15], "Angriff", false),
            w("info", [114, 49, 52, 15], "Info", false),
            w("switch", [0, 144, 76, 17], "Wechseln", false),
            t("commands", [86, 148, 78, 12], "Befehl", false),
            t("scan_data", [23, 161, 77, 14], "Analyse", false),
            CHEVRONS,
            ARROW,
            art("turbo_banner", [29, 112, 86, 12], "EKSTASE!!", Kind::Banner),
            art("tips", [37, 128, 64, 12], "EXTRAS", Kind::Banner)] },
        Sheet { file: 417, hash: 0xcfb28eb2a346c9b4, size: [256, 256], words: &[
            w("hp", [95, 0, 23, 13], "HP", false),
            w("mp", [127, 0, 23, 13], "MP", false),
            w("next", [158, 0, 72, 13], "NOCH", false),
            w("ap", [94, 14, 24, 15], "AP", false),
            w("gil", [119, 14, 40, 15], "GIL", false),
            w("mode", [159, 14, 36, 15], "TYP", false),
            w("sphere_level", [205, 15, 43, 15], "S.LV", false),
            w("location", [137, 114, 119, 13], "AUFENTHALTSORT", false),
            w("overdrive", [0, 221, 82, 15], "EKSTASE", false),
            w("time", [95, 246, 49, 10], "ZEIT", false),
            t("help", [166, 238, 72, 9], "HILFE", false),
            t("file", [166, 247, 72, 9], "DATEI", false)] },
        Sheet { file: 420, hash: 0x14c5d5ccd94960fd, size: [256, 128], words: &[
            t("mp_popup", [0, 96, 40, 12], "MP", false),
            art("miss", [60, 98, 71, 11], "DANEBEN", MISS),
            art("overkill", [17, 113, 127, 13], "VERNICHTEND", KILL),
            art("guard", [168, 106, 60, 13], "IMMUN", Kind::Shield)] },
        Sheet { file: 421, hash: 0x58515cc5686ef001, size: [512, 128], words: &[
            w("overdrive_modes", [0, 0, 170, 14], "Ekstase-Typ", true),
            w("auto_abilities", [0, 14, 170, 14], "Auto-Ability", true),
            w("skills", [0, 28, 170, 14], "Techs", true),
            w("special", [0, 42, 170, 14], "Spezial", true),
            w("black_magic", [0, 56, 170, 14], "Schwarzmagie", true),
            w("white_magic", [0, 70, 170, 14], "Weißmagie", true),
            w("equipment", [0, 84, 170, 14], "Ausrüstung", true),
            w("abilities", [0, 98, 170, 14], "Abilitys", true),
            w("items_needed", [0, 112, 170, 14], "Benötigte Items", true),
            w("stock", [170, 0, 170, 14], "In Besitz", true),
            w("ap_earned", [170, 14, 170, 14], "Erhaltene AP", true),
            w("items", [170, 28, 170, 14], "Items", true),
            w("gil_title", [170, 42, 170, 14], "Gil", true),
            w("keep", [170, 56, 170, 14], "Behalten", true),
            w("discard", [170, 70, 170, 14], "Entsorgen", true),
            w("ability_to_learn", [170, 84, 170, 14], "Abilitys beibringen", true),
            w("item_cost", [170, 98, 170, 14], "Benötigte Items", true),
            w("attribute_to_raise", [170, 112, 170, 14], "Parameter hochzüchten", true),
            w("abilities_equipped", [340, 0, 172, 14], "Gekoppelte Abilitys", true),
            w("abilities_count", [340, 14, 172, 14], "Ability", true),
            w("total", [340, 28, 172, 14], "Gesamt", true)] },
    ]),
    (Language::Italian, &[
        Sheet { file: 416, hash: 0x34bd68a809eaa75f, size: [256, 256], words: &[
            t("pause", [70, 0, 84, 23], "Pausa", false),
            t("great", [0, 23, 172, 24], "OTTIMO", false),
            t("immunities", [0, 48, 104, 14], "GUARDIA CONTRO", false),
            w("magic", [0, 63, 105, 15], "POT magica", false),
            w("strength", [0, 79, 105, 15], "POT fisica", false),
            w("info", [114, 49, 52, 15], "Info", false),
            w("switch", [0, 144, 76, 17], "Cambio", false),
            t("commands", [86, 148, 78, 12], "Comandi", false),
            t("scan_data", [23, 161, 77, 14], "Scheda", false),
            CHEVRONS,
            ARROW,
            art("turbo_banner", [39, 112, 60, 12], "Turbo!", Kind::Banner),
            art("tips", [43, 128, 50, 12], "Extra", Kind::Banner)] },
        Sheet { file: 417, hash: 0x323d2fc1dd4ae253, size: [256, 256], words: &[
            w("hp", [95, 0, 23, 13], "HP", false),
            w("mp", [127, 0, 23, 13], "MP", false),
            w("next", [158, 0, 72, 13], "Per Lv up", false),
            w("ap", [94, 14, 24, 15], "AP", false),
            w("gil", [119, 14, 40, 15], "Guil", false),
            w("mode", [159, 14, 36, 15], "Tipo", false),
            w("sphere_level", [205, 15, 43, 15], "Lv S.", false),
            w("location", [138, 113, 86, 13], "Posizione", false),
            w("overdrive", [0, 221, 82, 15], "TURBO", false),
            w("time", [95, 246, 49, 10], "TEMPO", false),
            t("help", [166, 238, 72, 9], "Aiuto", false),
            t("file", [166, 247, 72, 9], "BLOCCO", false)] },
        Sheet { file: 420, hash: 0x9366b6e79f7f5188, size: [256, 128], words: &[
            t("mp_popup", [0, 96, 40, 12], "MP", false),
            art("miss", [70, 98, 47, 11], "Fallo", MISS),
            art("overkill", [32, 113, 98, 13], "Ultracidio", KILL),
            art("guard", [164, 106, 68, 13], "Guardia", Kind::Shield)] },
        Sheet { file: 421, hash: 0xfd695ebd7f73f7a3, size: [512, 128], words: &[
            w("overdrive_modes", [0, 0, 170, 14], "Tipi di Turbo", true),
            w("auto_abilities", [0, 14, 170, 14], "Autoabilità", true),
            w("skills", [0, 28, 170, 14], "Tecniche", true),
            w("special", [0, 42, 170, 14], "Qualità", true),
            w("black_magic", [0, 56, 170, 14], "Magie Nere", true),
            w("white_magic", [0, 70, 170, 14], "Magie Bianche", true),
            w("equipment", [0, 84, 170, 14], "Equipaggiamento", true),
            w("abilities", [0, 98, 170, 14], "Abilità", true),
            w("items_needed", [0, 112, 170, 14], "Oggetti necessari", true),
            w("stock", [170, 0, 170, 14], "Quantità posseduta", true),
            w("ap_earned", [170, 14, 170, 14], "AP ottenuti", true),
            w("items", [170, 28, 170, 14], "Oggetti", true),
            w("gil_title", [170, 42, 170, 14], "Guil", true),
            w("keep", [170, 56, 170, 14], "Inventario", true),
            w("discard", [170, 70, 170, 14], "Cestino", true),
            w("ability_to_learn", [170, 84, 170, 14], "Abilità", true),
            w("item_cost", [170, 98, 170, 14], "Oggetti richiesti", true),
            w("attribute_to_raise", [170, 112, 170, 14], "Parametri", true),
            w("abilities_equipped", [340, 0, 172, 14], "Abilità equipaggiate", true),
            w("abilities_count", [340, 14, 172, 14], "Abilità", true),
            w("total", [340, 28, 172, 14], "Totale", true)] },
    ]),
    (Language::Spanish, &[
        Sheet { file: 416, hash: 0x5d6ae1ad213ca702, size: [256, 256], words: &[
            t("pause", [70, 0, 84, 23], "Pausa", false),
            t("great", [0, 23, 172, 24], "BIEN", false),
            t("immunities", [0, 48, 104, 14], "Inmune a", false),
            w("magic", [0, 63, 105, 15], "Poder mágico", false),
            w("strength", [0, 79, 105, 15], "Fuerza", false),
            w("info", [114, 49, 52, 15], "Info", false),
            w("switch", [0, 144, 76, 17], "Relevo", false),
            t("commands", [86, 148, 78, 12], "Comandos", false),
            t("scan_data", [23, 161, 77, 14], "Datos", false),
            art("sub", [29, 98, 33, 11], "SUB", Kind::Banner),
            ARROW,
            art("turbo_banner", [32, 112, 68, 13], "¡Turbo!", Kind::Banner),
            art("tips", [21, 128, 117, 12], "Comando extra", Kind::Banner)] },
        Sheet { file: 417, hash: 0x43f698bbc4e56bfd, size: [256, 256], words: &[
            w("hp", [95, 0, 23, 13], "VIT", false),
            w("mp", [127, 0, 23, 13], "PM", false),
            w("next", [158, 0, 72, 13], "Faltan", false),
            w("ap", [94, 14, 24, 15], "PH", false),
            w("gil", [119, 14, 40, 15], "guiles", false),
            w("mode", [159, 14, 36, 15], "Tipo", false),
            w("sphere_level", [205, 15, 43, 15], "UD", false),
            w("location", [138, 112, 58, 14], "Lugar", false),
            w("overdrive", [0, 221, 82, 15], "TURBO", false),
            w("time", [95, 246, 49, 10], "TIEMPO", false),
            t("help", [166, 238, 72, 9], "AYUDA", false),
            t("file", [166, 247, 72, 9], "ARCHIVO", false)] },
        Sheet { file: 420, hash: 0x1500ea46e10d0f5d, size: [256, 128], words: &[
            t("mp_popup", [0, 96, 40, 12], "PM", false),
            art("miss", [70, 98, 47, 11], "Fallo", MISS),
            art("overkill", [31, 113, 105, 13], "Exterminio", KILL),
            art("guard", [164, 106, 68, 13], "Guardia", Kind::Shield)] },
        Sheet { file: 421, hash: 0x9bda029599ffdb34, size: [512, 128], words: &[
            w("overdrive_modes", [0, 0, 170, 14], "Tipos de Turbo", true),
            w("auto_abilities", [0, 14, 170, 14], "Habilidades de apoyo", true),
            w("skills", [0, 28, 170, 14], "Técnicas", true),
            w("special", [0, 42, 170, 14], "Especiales", true),
            w("black_magic", [0, 56, 170, 14], "Magia negra", true),
            w("white_magic", [0, 70, 170, 14], "Magia blanca", true),
            w("equipment", [0, 84, 170, 14], "Equipo", true),
            w("abilities", [0, 98, 170, 14], "Habilidades", true),
            w("items_needed", [0, 112, 170, 14], "Objetos necesarios", true),
            w("stock", [170, 0, 170, 14], "Tienes:", true),
            w("ap_earned", [170, 14, 170, 14], "PH obtenidos", true),
            w("items", [170, 28, 170, 14], "Objetos", true),
            w("gil_title", [170, 42, 170, 14], "Botín", true),
            w("keep", [170, 56, 170, 14], "Conservar", true),
            w("discard", [170, 70, 170, 14], "Desechar", true),
            w("ability_to_learn", [170, 84, 170, 14], "Habilidades", true),
            w("item_cost", [170, 98, 170, 14], "Objetos necesarios", true),
            w("attribute_to_raise", [170, 112, 170, 14], "Parámetros", true),
            w("abilities_equipped", [340, 0, 172, 14], "Habilidades en uso", true),
            w("abilities_count", [340, 14, 172, 14], "Habilidades", true),
            w("total", [340, 28, 172, 14], "Cuenta", true)] },
    ]),
];

/// Sheets 416 and 417 as stored on the English disc (same layout as the English table entries).
const DISC_HASHES: [(u64, u64); 2] = [(0x6ba6393d32f435cb, 0xe529c65a2f1225e5), (0xd26ef2c54e37be35, 0x71fbe8c573bf343b)];
/// FNV-1a of all the sheet bytes (identical on disc and in RAM).
pub fn hash(pixels: &[u8]) -> u64 { pixels.iter().fold(0xcbf2_9ce4_8422_2325, |h, &o| (h ^ o as u64).wrapping_mul(0x100_0000_01b3)) }

pub fn find(pixels: &[u8]) -> Option<&'static Sheet> {
    let h = hash(pixels);
    let h = DISC_HASHES.iter().find(|a| a.0 == h).map_or(h, |a| a.1);
    SHEETS.iter().flat_map(|l| l.1.iter()).find(|s| s.hash == h)
}

fn luma(c: [u8; 4]) -> f32 { 0.3 * c[0] as f32 + 0.59 * c[1] as f32 + 0.11 * c[2] as f32 }

/// What is measured on the original word.
struct Sample { background: [u8; 4], bounds: [usize; 4], shades: Vec<[u8; 4]>, shadow: Option<[u8; 4]> }

/// `None`: background not flat (artwork) or word invisible with this palette.
fn sample(rgba: &dyn Fn(usize, usize) -> [u8; 4], [x0, y0, l, h]: [usize; 4], height: usize, tight: bool) -> Option<Sample> {
    let same = |a: [u8; 4], b: [u8; 4]| (a[3] == 0 && b[3] == 0) || a == b;
    // Rectangle border, ignoring sides lying on the sheet edge (letters cut at the bottom).
    let mut border = Vec::new();
    for x in x0..x0 + l { for y in [y0, y0 + h - 1] { if y > 0 && y + 1 < height { border.push(rgba(x, y)); } } }
    for y in y0..y0 + h { for x in [x0, x0 + l - 1] { if x > 0 { border.push(rgba(x, y)); } } }
    let share = |c: [u8; 4]| border.iter().filter(|&&v| same(v, c)).count();
    let background = if tight { [0; 4] } else { *border.iter().max_by_key(|&&c| share(c))? };
    // A few texels of a neighbouring word may touch the border; artwork covers much of it.
    if !tight && share(background) * 100 < border.len() * 80 { return None; }
    let mut bounds = [usize::MAX, usize::MAX, 0, 0];
    let mut ink = Vec::new();
    for y in y0..y0 + h {
        for x in x0..x0 + l {
            let c = rgba(x, y);
            if same(c, background) { continue; }
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + 1), bounds[3].max(y + 1)];
            ink.push((y, c));
        }
    }
    let alpha = ink.iter().map(|e| e.1[3]).max()?;
    if alpha == 0 { return None; }
    let strength = |c: [u8; 4]| luma(c) * c[3] as f32 / alpha as f32;
    let peak = ink.iter().map(|e| strength(e.1)).fold(1.0f32, f32::max);
    // Face colour row by row (vertical gradient).
    let average = |v: &mut dyn Iterator<Item = [u8; 4]>| {
        let (s, n) = v.fold(([0u32; 3], 0u32), |(s, n), c| (std::array::from_fn(|k| s[k] + c[k] as u32), n + 1));
        (n > 0).then(|| [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8, alpha])
    };
    let rows: Vec<Option<[u8; 4]>> = (bounds[1]..bounds[3]).map(|y| average(&mut ink.iter().filter(|e| e.0 == y && strength(e.1) >= 0.7 * peak).map(|e| e.1))).collect();
    let face = average(&mut ink.iter().filter(|e| strength(e.1) >= 0.7 * peak).map(|e| e.1))?;
    let shades = (0..rows.len()).map(|i| (0..rows.len()).find_map(|d| rows.get(i + d).copied().flatten().or_else(|| i.checked_sub(d).and_then(|j| rows[j]))).unwrap_or(face)).collect();
    // Outline: texels much darker than the face, and opaque enough.
    let dark = || ink.iter().map(|e| e.1).filter(|c| c[3] as u32 * 2 >= alpha as u32 && luma(*c) < 0.45 * luma(face));
    let shadow = if dark().count() * 8 > ink.len() { average(&mut dark()) } else { None };
    Some(Sample { background, bounds, shades, shadow })
}

/// Coverage (face, outline) of a word, at the fine size of the original box.
struct Mask { face: Vec<u8>, outline: Vec<u8> }

fn dilate(src: &[u8], l: usize, h: usize, radius: f32) -> Vec<u8> {
    let mut out = src.to_vec();
    for (dx, dy) in sharp_font::outline_value(radius) {
        let (dx, dy) = (dx.round() as isize, dy.round() as isize);
        for y in 0..h {
            for x in 0..l {
                let (u, v) = (x as isize - dx, y as isize - dy);
                if u >= 0 && v >= 0 && (u as usize) < l && (v as usize) < h { out[y * l + x] = out[y * l + x].max(src[v as usize * l + u as usize]); }
            }
        }
    }
    out
}

/// Font that draws `word`: the chosen one, or an embedded one if the player's lacks a letter of it.
fn letters(number: usize, word: &Word) -> &'static fontdue::Font {
    let font = if word.kind == Kind::Digit { sharp_font::digits_value(number) } else { sharp_font::font_value(number) };
    if word.text.chars().all(|c| c == ' ' || font.lookup_glyph_index(c) != 0) { font } else { sharp_font::font_value(1) }
}

fn mask(font: &fontdue::Font, word: &Word, [l, h]: [usize; 2], shadow: bool) -> Mask {
    let digit = word.kind == Kind::Digit;
    // The whole word is drawn large, then averaged down into the box.
    const BODY: f32 = 160.0;
    let slant = if word.italic { 0.2 } else { 0.0 };
    let (mut pen, mut points) = (0.0f32, Vec::new());
    for c in word.text.chars() {
        let (m, t) = font.rasterize(c, BODY);
        for (i, &v) in t.iter().enumerate().filter(|(_, v)| **v > 0) {
            let y = m.ymin as f32 + (m.height - 1 - i / m.width) as f32;
            points.push((pen + m.xmin as f32 + (i % m.width) as f32 + slant * y, -y, v));
        }
        pen += m.advance_width;
    }
    let mut face = vec![0u8; l * h];
    let mut outline = Vec::new();
    if points.is_empty() { return Mask { face, outline }; }
    let b = points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0 + 1.0), b[3].max(p.1 + 1.0)]);
    // Weight of the font itself (barely thickened), and room for a thin outline.
    let weight = if digit { 1.0 } else if word.kind == Kind::Banner { 1.5 } else { (h as f32 * 0.012).min(1.0) };
    let margin = (weight + if shadow { SMOOTHNESS as f32 * 0.4 } else { 0.0 }).ceil();
    // Slightly smaller than the original, on the same baseline.
    let full = (h as f32 - 2.0 * margin).max(1.0);
    let height = if digit || word.kind == Kind::Banner { full } else { full * 0.9 };
    let sy = height / (b[3] - b[1]);
    // Never wider than the original; only moderately stretched if it was wider.
    let sx = ((l as f32 - 2.0 * margin).max(1.0) / (b[2] - b[0])).min(sy * 1.2);
    // Italic titles start where the original starts; the others are centred.
    let x0 = if word.italic { margin } else { (l as f32 - (b[2] - b[0]) * sx) / 2.0 };
    let top = margin + full - height;
    let mut sum = vec![0.0f32; l * h];
    for (x, y, v) in points {
        let (u0, v0) = (x0 + (x - b[0]) * sx, top + (y - b[1]) * sy);
        let (u1, v1) = (u0 + sx, v0 + sy);
        for py in v0 as usize..(v1.ceil() as usize).min(h) {
            let dy = v1.min(py as f32 + 1.0) - v0.max(py as f32);
            for px in u0 as usize..(u1.ceil() as usize).min(l) {
                sum[py * l + px] += dy * (u1.min(px as f32 + 1.0) - u0.max(px as f32)) * v as f32;
            }
        }
    }
    for (f, s) in face.iter_mut().zip(sum) { *f = s.min(255.0) as u8; }
    let face = dilate(&face, l, h, weight);
    if shadow { outline = dilate(&face, l, h, SMOOTHNESS as f32 * if digit { 1.0 } else { 0.5 }); }
    Mask { face, outline }
}

type Key = (usize, &'static str, bool, [usize; 2], bool, u8);
static MASKS: Mutex<Option<HashMap<Key, Arc<Mask>>>> = Mutex::new(None);

/// Upscale without new colours: each fine texel takes the colour that weighs most around it (quadratic B-spline), so
/// stair steps of flat shapes become smooth edges while gradients and artwork stay as they are.
fn smooth(texel: &dyn Fn(usize, usize) -> [u8; 4], l: usize, h: usize) -> Vec<u8> {
    let weights: [[f32; 3]; SMOOTHNESS] = std::array::from_fn(|i| {
        let d = (i as f32 + 0.5) / SMOOTHNESS as f32 - 0.5;
        [0.5 * (0.5 - d) * (0.5 - d), 0.75 - d * d, 0.5 * (0.5 + d) * (0.5 + d)]
    });
    let lf = l * SMOOTHNESS;
    let mut rgba = vec![0; lf * h * SMOOTHNESS * 4];
    let seen = |c: [u8; 4]| if c[3] == 0 { [0; 4] } else { c };
    for y in 0..h {
        for x in 0..l {
            let near: [[u8; 4]; 9] = std::array::from_fn(|n| texel((x + n % 3).saturating_sub(1).min(l - 1), (y + n / 3).saturating_sub(1).min(h - 1)));
            let flat = near.iter().all(|&c| seen(c) == seen(near[4]));
            for v in 0..SMOOTHNESS {
                for u in 0..SMOOTHNESS {
                    let mut best = (near[4], 0.0f32);
                    if !flat {
                        let weight = |c: [u8; 4]| (0..9).filter(|&n| seen(near[n]) == seen(c)).map(|n| weights[u][n % 3] * weights[v][n / 3]).sum::<f32>();
                        best.1 = weight(near[4]);
                        for c in near { let w = weight(c); if w > best.1 + 1e-4 { best = (c, w); } }
                    }
                    rgba[((y * SMOOTHNESS + v) * lf + x * SMOOTHNESS + u) * 4..][..4].copy_from_slice(&best.0);
                }
            }
        }
    }
    rgba
}

/// Letters found over artwork: their box, their colours row by row, and their outline.
fn sample_art(texel: &dyn Fn(usize, usize) -> [u8; 4], [x0, y0, l, h]: [usize; 4], banner: bool) -> Option<Sample> {
    let mut ink = Vec::new();
    for y in y0..y0 + h {
        let (a, b) = (texel(x0, y), texel(x0 + l - 1, y));
        for x in x0..x0 + l {
            let c = texel(x, y);
            let t = (x - x0) as f32 / (l - 1) as f32;
            let away: f32 = (0..3).map(|k| (c[k] as f32 - (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t)).abs()).sum();
            if c[3] > 0 && (!banner || away > 90.0) { ink.push((x, y, c)); }
        }
    }
    let alpha = ink.iter().map(|e| e.2[3]).max()?;
    let peak = ink.iter().map(|e| luma(e.2)).fold(1.0f32, f32::max);
    let bright = |c: [u8; 4]| luma(c) >= 0.7 * peak && c[3] as u32 * 2 >= alpha as u32;
    let average = |v: &mut dyn Iterator<Item = [u8; 4]>| {
        let (s, n) = v.fold(([0u32; 3], 0u32), |(s, n), c| (std::array::from_fn(|k| s[k] + c[k] as u32), n + 1));
        (n > 0).then(|| [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8, alpha])
    };
    let face = average(&mut ink.iter().filter(|e| bright(e.2)).map(|e| e.2))?;
    // A banner keeps the box really covered by its letters; popups give it in the table.
    let bounds = if banner {
        ink.iter().fold([usize::MAX, usize::MAX, 0, 0], |b, e| [b[0].min(e.0), b[1].min(e.1), b[2].max(e.0 + 1), b[3].max(e.1 + 1)])
    } else { [x0, y0, x0 + l, y0 + h] };
    let shades = (bounds[1]..bounds[3]).map(|y| average(&mut ink.iter().filter(|e| e.1 == y && bright(e.2)).map(|e| e.2)).unwrap_or(face)).collect();
    Some(Sample { background: [0; 4], bounds, shades, shadow: Some([0, 0, 0, alpha]) })
}

/// Paints `rect` (game texels) at the fine size: `colour(x, y)` of each fine texel centre, `None` keeps what is there.
fn paint(rgba: &mut [u8], width: usize, [x, y, l, h]: [usize; 4], colour: &dyn Fn(f32, f32) -> Option<[u8; 4]>) {
    for v in y * SMOOTHNESS..(y + h) * SMOOTHNESS {
        for u in x * SMOOTHNESS..(x + l) * SMOOTHNESS {
            if let Some(c) = colour((u as f32 + 0.5) / SMOOTHNESS as f32, (v as f32 + 0.5) / SMOOTHNESS as f32) {
                rgba[(v * width * SMOOTHNESS + u) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
}

/// Redraws what lies under a popup word.
fn popup(rgba: &mut [u8], width: usize, texel: &dyn Fn(usize, usize) -> [u8; 4], word: &Word) {
    let [x, y, l, h] = word.rect;
    match word.kind {
        Kind::Ring(halo) => {
            let [hx, hy, hl, hh] = halo;
            let (cx, cy, a, b) = (hx as f32 + hl as f32 / 2.0, hy as f32 + hh as f32 / 2.0, hl as f32 / 2.0, hh as f32 / 2.0);
            // Rings are read on the middle row left of the word; inside, the colour stays that of the last ring.
            let inner = ((cx - x as f32) / a).clamp(0.6, 0.95);
            let row = hy + hh / 2;
            let dark = (x..x + l).map(|u| texel(u, row)).filter(|c| c[3] > 0).min_by_key(|c| luma(*c) as u32).unwrap_or([0; 4]);
            let ring = |r: f32| if r < inner { dark } else { texel(((cx - r * a) as usize).clamp(hx, hx + hl - 1), row) };
            // Erases the old halo and word, including what sticks out of the ellipse.
            paint(rgba, width, word.rect, &|_, _| Some([0; 4]));
            paint(rgba, width, halo, &|u, v| {
                let r = ((u - cx) / a).hypot((v - cy) / b);
                Some(if r <= 1.0 { ring(r) } else { [0; 4] })
            });
        }
        _ => {
            // Shield: dark flat ellipse, triangle with a light rim, and a dash. Geometry shared by all languages.
            let base = (164..232).map(|u| texel(u, 111)).filter(|c| c[3] > 0).min_by_key(|c| luma(*c) as u32).unwrap_or([0; 4]);
            let rim = (98..101).flat_map(|v| (176..200).map(move |u| (u, v))).map(|(u, v)| texel(u, v)).max_by_key(|c| (c[3] > 0, luma(*c) as u32)).unwrap_or(base);
            let (fill, dash) = (texel(194, 99), texel(194, 102));
            let area = [163.min(x), 96, 70.max(x + l - 163), (y + h).max(119) - 96];
            paint(rgba, width, area, &|u, v| {
                // Distance inside the triangle (apex cut flat).
                let side = (u - 196.0).abs() - 3.5 - (v - 96.0) * 1.45;
                let inside = side <= 0.0 && (96.0..111.0).contains(&v);
                Some(if inside && (186.0..204.0).contains(&u) && (101.5..103.8).contains(&v) { dash }
                    else if inside && (side > -3.0 || v < 97.5) { rim }
                    else if inside { fill }
                    else if ((u - 197.0) / 35.0).hypot((v - 111.0) / 6.5) <= 1.0 { base }
                    else { [0; 4] })
            });
        }
    }
}

/// Fine sheet: smooth upscale, then the words are redrawn. `colors`: sheet palette (16 or 256).
pub fn image(sheet: &Sheet, pixels: &[u8], colors: &[[u8; 4]]) -> Image {
    let [l, h] = sheet.size;
    let number = sharp_font::choice().max(1);
    let index = |n: usize| if colors.len() == 16 { (pixels[n / 2] >> (4 * (n & 1)) & 15) as usize } else { pixels[n] as usize };
    let texel = |x: usize, y: usize| colors[index(y * l + x)];
    let lf = l * SMOOTHNESS;
    let mut rgba = smooth(&texel, l, h);
    let shared: &[Word] = match sheet.file { 416 => &DIGITS, 420 => &PILLS, _ => &[] };
    for word in sheet.words.iter().chain(shared) {
        if matches!(word.kind, Kind::Chevrons | Kind::Arrow) { banner_shape(&mut rgba, l, &texel, word); continue; }
        let found = match word.kind {
            Kind::Plain | Kind::Digit => sample(&texel, word.rect, h, word.tight),
            _ => sample_art(&texel, word.rect, word.kind == Kind::Banner),
        };
        let Some(r) = found else { continue };
        let [x0, y0, x1, y1] = r.bounds;
        let size = [(x1 - x0) * SMOOTHNESS, (y1 - y0) * SMOOTHNESS];
        let key = (number, word.text, word.italic, size, r.shadow.is_some(), match word.kind { Kind::Digit => 1, Kind::Banner => 2, _ => 0 });
        let drawing = MASKS.lock().unwrap().get_or_insert_default().entry(key).or_insert_with(|| Arc::new(mask(letters(number, word), word, size, r.shadow.is_some()))).clone();
        // What lies under the new letters.
        match word.kind {
            Kind::Plain | Kind::Digit => paint(&mut rgba, l, [x0, y0, x1 - x0, y1 - y0], &|_, v| {
                let mut c = r.background;
                // On a transparent background the hidden colour follows the face: no fringe when filtering.
                if c[3] == 0 { let t = r.shadow.unwrap_or(r.shades[v as usize - y0]); c = [t[0], t[1], t[2], 0]; }
                Some(c)
            }),
            Kind::Banner => {
                let [bx, _, bl, _] = word.rect;
                paint(&mut rgba, l, [x0, y0, x1 - x0, y1 - y0], &|u, v| {
                    let (a, b) = (texel(bx, v as usize), texel(bx + bl - 1, v as usize));
                    let t = ((u - bx as f32) / bl as f32).clamp(0.0, 1.0);
                    Some(std::array::from_fn(|k| (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t) as u8))
                });
            }
            Kind::Ring(_) | Kind::Shield => popup(&mut rgba, l, &texel, word),
            Kind::Chevrons | Kind::Arrow => {}
        }
        for y in y0 * SMOOTHNESS..y1 * SMOOTHNESS {
            for x in x0 * SMOOTHNESS..x1 * SMOOTHNESS {
                let i = (y - y0 * SMOOTHNESS) * size[0] + x - x0 * SMOOTHNESS;
                let face = r.shades[y / SMOOTHNESS - y0];
                let at = (y * lf + x) * 4;
                let mut c: [u8; 4] = rgba[at..at + 4].try_into().unwrap();
                if let Some(o) = r.shadow { c = blend(c, o, drawing.outline[i]); }
                c = blend(c, face, drawing.face[i]);
                rgba[at..at + 4].copy_from_slice(&c);
            }
        }
    }
    if sheet.file == 420 {
        match button_style::style() { Style::PlayStation => buttons(&mut rgba, l, &texel), style => pad_buttons(&mut rgba, l, &texel, style) }
    }
    Image { width_value: lf as u32, height_value: (h * SMOOTHNESS) as u32, rgba, key_value: Default::default(), name_value: None }
}

/// The icon sheet with its words as they are on the disc, and the buttons of another controller: for the original font.
pub fn image_buttons(pixels: &[u8], colors: &[[u8; 4]], [l, h]: [usize; 2]) -> Image {
    let index = |n: usize| if colors.len() == 16 { (pixels[n / 2] >> (4 * (n & 1)) & 15) as usize } else { pixels[n] as usize };
    let texel = |x: usize, y: usize| colors[index(y * l + x)];
    let lf = l * SMOOTHNESS;
    let mut rgba = Vec::with_capacity(lf * h * SMOOTHNESS * 4);
    for v in 0..h * SMOOTHNESS {
        for u in 0..lf { rgba.extend_from_slice(&texel(u / SMOOTHNESS, v / SMOOTHNESS)); }
    }
    pad_buttons(&mut rgba, l, &texel, button_style::style());
    Image { width_value: lf as u32, height_value: (h * SMOOTHNESS) as u32, rgba, key_value: Default::default(), name_value: None }
}

/// Font of the controller buttons: M PLUS Rounded.
const PAD_FONT: usize = 1;

/// Writes `text` with capitals `cap` texels high, its ink centred on `(cx, cy)`. Sharp edges: no outline, no blur.
fn label(rgba: &mut [u8], width: usize, (cx, cy): (f32, f32), cap: f32, squeeze: f32, text: &str, colour: [u8; 4]) {
    const BODY: f32 = 200.0;
    let font = sharp_font::font_value(PAD_FONT);
    let (mut pen, mut points) = (0.0f32, Vec::new());
    for (n, c) in text.chars().enumerate() {
        // ZL and ZR: a smaller second letter on the same baseline.
        let (m, t) = font.rasterize(c, if n == 1 && text.starts_with('Z') { BODY * 0.78 } else { BODY });
        for (i, &v) in t.iter().enumerate().filter(|(_, v)| **v > 0) {
            points.push((pen + m.xmin as f32 + (i % m.width) as f32, -(m.ymin as f32) - (m.height - i / m.width) as f32, v));
        }
        pen += m.advance_width;
    }
    if points.is_empty() { return; }
    let b = points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0 + 1.0), b[3].max(p.1 + 1.0)]);
    let scale = cap * SMOOTHNESS as f32 / (b[3] - b[1]);
    let across = scale * squeeze;
    let (x0, y0) = (cx * SMOOTHNESS as f32 - (b[2] - b[0]) * across / 2.0, cy * SMOOTHNESS as f32 - (b[3] - b[1]) * scale / 2.0);
    let (fine, height) = (width * SMOOTHNESS, rgba.len() / 4 / (width * SMOOTHNESS));
    let mut cover = std::collections::BTreeMap::<usize, f32>::new();
    // A second pass a third of a texel to the right makes the strokes a little bolder.
    for bold in [0.0, 0.33 * SMOOTHNESS as f32 * squeeze] {
        let mut pass = std::collections::BTreeMap::<usize, f32>::new();
        for &(x, y, v) in &points {
            let (u0, v0) = (x0 + bold - 0.165 * SMOOTHNESS as f32 * squeeze + (x - b[0]) * across, y0 + (y - b[1]) * scale);
            let (u1, v1) = (u0 + across, v0 + scale);
            for py in v0 as usize..(v1.ceil() as usize).min(height) {
                let dy = v1.min(py as f32 + 1.0) - v0.max(py as f32);
                for px in u0 as usize..(u1.ceil() as usize).min(fine) {
                    *pass.entry(py * fine + px).or_default() += dy * (u1.min(px as f32 + 1.0) - u0.max(px as f32)) * v as f32;
                }
            }
        }
        for (at, sum) in pass { let c = cover.entry(at).or_default(); *c = c.max(sum.min(255.0)); }
    }
    for (at, c) in cover {
        let under: [u8; 4] = rgba[at * 4..at * 4 + 4].try_into().unwrap();
        rgba[at * 4..at * 4 + 4].copy_from_slice(&blend(under, colour, c as u8));
    }
}

/// The battle sheet (English disc), whose shoulder prompts are two pieces side by side: a letter and a digit.
pub const PROMPT_SHEET: u64 = 0x6ba6393d32f435cb;
/// Width of a whole prompt on screen, in game pixels: the letter, the gap and the digit.
const PROMPT: f32 = 20.0;

/// Cell of the battle sheet which receives the whole label of L1, L2, R1, R2: the digit "1" or "2" is replaced by one of these
/// four cells (the two digits, and the two letters, which are no longer drawn).
pub fn prompt_cell(right: bool, second: bool) -> [usize; 2] {
    match (right, second) { (true, false) => [184, 224], (true, true) => [176, 224], (false, false) => [176, 240], (false, true) => [184, 240] }
}

/// Redraws those four cells with another controller's names. Each is 8 texels wide and stretched to `PROMPT` on screen.
pub fn prompts(image: &mut Image, pixels: &[u8], colors: &[[u8; 4]], [l, h]: [usize; 2]) {
    let style = button_style::style();
    let index = |n: usize| if colors.len() == 16 { (pixels[n / 2] >> (4 * (n & 1)) & 15) as usize } else { pixels[n] as usize };
    let texel = |x: usize, y: usize| colors[index(y * l + x)];
    // The original font leaves the sheet at its size: enlarged here, with the same look.
    if image.width_value as usize == l {
        let mut rgba = Vec::with_capacity(l * h * 4 * SMOOTHNESS * SMOOTHNESS);
        for v in 0..h * SMOOTHNESS { for u in 0..l * SMOOTHNESS { rgba.extend_from_slice(&texel(u / SMOOTHNESS, v / SMOOTHNESS)); } }
        (image.rgba, image.width_value, image.height_value) = (rgba, (l * SMOOTHNESS) as u32, (h * SMOOTHNESS) as u32);
    }
    // Colour of the plate (the most frequent) and of the writing (the brightest), read from the digit "2".
    let cell: Vec<[u8; 4]> = (224..240).flat_map(|y| (176..184).map(move |x| (x, y))).map(|(x, y)| texel(x, y)).collect();
    let plate = *cell.iter().max_by_key(|c| cell.iter().filter(|d| d == c).count()).unwrap();
    let ink = *cell.iter().max_by_key(|c| luma(**c) as u32 * c[3] as u32).unwrap();
    let [l1, l2, r1, r2] = style.shoulders();
    for (right, second, text) in [(false, false, l1), (false, true, l2), (true, false, r1), (true, true, r2)] {
        let [x, y] = prompt_cell(right, second);
        paint(&mut image.rgba, l, [x, y, 8, 16], &|_, _| Some(plate));
        // The plate behind is centred 6 texels down the cell for the first buttons, and clear of the arrow under the second.
        let cy = if second { 7.0 } else { 6.0 };
        label(&mut image.rgba, l, (x as f32 + 4.0, y as f32 + cy), 8.4, 8.0 / PROMPT, text, ink);
    }
}

/// Signed distance to a rectangle whose corners have their own radii: top left, top right, bottom right, bottom left.
fn plate((u, v): (f32, f32), [x, y, l, h]: [f32; 4], radii: [f32; 4]) -> f32 {
    let (du, dv) = (u - x - l / 2.0, v - y - h / 2.0);
    let r = radii[match (du > 0.0, dv > 0.0) { (false, false) => 0, (true, false) => 1, (true, true) => 2, (false, true) => 3 }];
    let (a, b) = (du.abs() - l / 2.0 + r, dv.abs() - h / 2.0 + r);
    a.max(b).min(0.0) + a.max(0.0).hypot(b.max(0.0)) - r
}

/// Face, shoulder and system buttons of another controller, over the cells of the PlayStation ones. The arrows stay.
fn pad_buttons(rgba: &mut [u8], width: usize, texel: &dyn Fn(usize, usize) -> [u8; 4], style: Style) {
    let (fill, rim) = style.plate();
    // The game dims a button through its palette: its opacity is kept.
    let opacity = |[x, y, l, h]: [usize; 4]| (y..y + h).flat_map(|v| (x..x + l).map(move |u| (u, v))).map(|(u, v)| texel(u, v)[3]).max().unwrap_or(0);
    let tone = |c: [u8; 3], a: u8| [c[0], c[1], c[2], a];
    for (place, cx) in [Place::Top, Place::Bottom, Place::Right, Place::Left].into_iter().zip([9usize, 33, 57, 81]) {
        let area = [cx - 9, 55, 19, 20];
        let a = opacity(area);
        paint(rgba, width, area, &|_, _| Some([0; 4]));
        if a == 0 { continue; }
        let x = cx as f32;
        shape(rgba, width, area, tone(rim, a), &|u, v| (u - x).hypot(v - 64.8) - 9.0);
        shape(rgba, width, area, tone(fill, a), &|u, v| (u - x).hypot(v - 64.8) - 8.0);
        if matches!(style, Style::SwitchWhite | Style::SwitchDark) {
            shape(rgba, width, area, tone(rim, a), &|u, v| ((u - x).hypot(v - 64.8) - 6.6).abs() - 0.35);
        }
        let cap = if matches!(style, Style::Xbox) { 8.6 } else { 7.6 };
        // By eye: A and B look low, and B left, when centred by their box. One fine texel puts them right.
        let (dx, dy) = match style.letter(place) { "A" => (0.0, -0.25), "B" => (0.25, -0.25), _ => (0.0, 0.0) };
        label(rgba, width, (x + dx, 64.8 + dy), cap, 1.0, style.letter(place), tone(style.ink(Some(place)), a));
    }
    // L1, L2, R1, R2: the triggers are taller, and the outer top corner is round.
    for (n, (x, text)) in [128usize, 152, 176, 200].into_iter().zip(style.shoulders()).enumerate() {
        let cell = [x, 56, 21, 16];
        let a = opacity(cell);
        paint(rgba, width, cell, &|_, _| Some([0; 4]));
        if a == 0 { continue; }
        let (trigger, left) = (n % 2 == 1, n < 2);
        let (y, h) = if trigger { (56.5, 15.0) } else { (58.0, 12.0) };
        let outer = if trigger { 8.0 } else { 7.0 };
        let radii = if left { [outer, 2.0, 1.0, 1.0] } else { [2.0, outer, 1.0, 1.0] };
        let body = [x as f32 + 0.5, y, 20.0, h];
        shape(rgba, width, cell, tone(rim, a), &|u, v| plate((u, v), body, radii));
        shape(rgba, width, cell, tone(fill, a), &|u, v| plate((u, v), body, radii) + 0.9);
        label(rgba, width, (x as f32 + 10.5, y + h / 2.0), 7.2, 1.0, text, tone(style.ink(None), a));
    }
    // Select, then Start.
    for (n, cell) in [[1usize, 80, 41, 16], [48, 80, 42, 16]].into_iter().enumerate() {
        let a = opacity(cell);
        paint(rgba, width, cell, &|_, _| Some([0; 4]));
        if a == 0 { continue; }
        let (x, y) = (cell[0] as f32 + cell[2] as f32 / 2.0, 88.0);
        shape(rgba, width, cell, tone(rim, a), &|u, v| (u - x).hypot(v - y) - 7.8);
        shape(rgba, width, cell, tone(fill, a), &|u, v| (u - x).hypot(v - y) - 6.9);
        let ink = tone(style.ink(None), a);
        let line = |u: f32, v: f32, from: (f32, f32), to: (f32, f32)| segment((u, v), (x + from.0, y + from.1), (x + to.0, y + to.1));
        match (style, n) {
            // Menu: three bars. View: two windows.
            (Style::Xbox, 1) => shape(rgba, width, cell, ink, &|u, v| [-2.6, 0.0, 2.6].into_iter().map(|d| line(u, v, (-3.2, d), (3.2, d))).fold(f32::MAX, f32::min) - 0.6),
            (Style::Xbox, _) => shape(rgba, width, cell, ink, &|u, v| {
                let window = |dx: f32, dy: f32| (plate((u, v), [x + dx, y + dy, 5.0, 4.4], [0.5; 4]) + 0.5).abs() - 0.5;
                window(-3.8, -3.4).min(window(-1.2, -1.0))
            }),
            (_, 0) => shape(rgba, width, cell, ink, &|u, v| line(u, v, (-3.4, 0.0), (3.4, 0.0)) - 1.0),
            _ => shape(rgba, width, cell, ink, &|u, v| line(u, v, (-3.4, 0.0), (3.4, 0.0)).min(line(u, v, (0.0, -3.4), (0.0, 3.4))) - 1.0),
        }
    }
}

/// Antialiased vector shape over the fine sheet: `distance` is in game texels, negative inside.
fn shape(rgba: &mut [u8], width: usize, [x, y, l, h]: [usize; 4], colour: [u8; 4], distance: &dyn Fn(f32, f32) -> f32) {
    for v in y * SMOOTHNESS..(y + h) * SMOOTHNESS {
        for u in x * SMOOTHNESS..(x + l) * SMOOTHNESS {
            let d = distance((u as f32 + 0.5) / SMOOTHNESS as f32, (v as f32 + 0.5) / SMOOTHNESS as f32);
            let cover = (0.5 - d * SMOOTHNESS as f32).clamp(0.0, 1.0);
            if cover > 0.0 {
                let at = (v * width * SMOOTHNESS + u) * 4;
                let under: [u8; 4] = rgba[at..at + 4].try_into().unwrap();
                rgba[at..at + 4].copy_from_slice(&blend(under, colour, (cover * 255.0) as u8));
            }
        }
    }
}

/// Distance to the segment `a`-`b`.
fn segment((x, y): (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
}

/// Signed distance to a closed polygon.
fn polygon(p: (f32, f32), points: &[(f32, f32)]) -> f32 {
    let (mut d, mut inside) = (f32::MAX, false);
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        d = d.min(segment(p, a, b));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) { inside = !inside; }
    }
    if inside { -d } else { d }
}

/// White arrows of the battle banners, over the banner redrawn row by row.
fn banner_shape(rgba: &mut [u8], width: usize, texel: &dyn Fn(usize, usize) -> [u8; 4], word: &Word) {
    let [bx, _, bl, _] = word.rect;
    let chevrons = word.kind == Kind::Chevrons;
    let area = if chevrons { [35, 99, 26, 9] } else { [118, 98, 18, 10] };
    // The brightest texel of the original arrow.
    let white = (area[1]..area[1] + area[3]).flat_map(|v| (area[0]..area[0] + area[2]).map(move |u| (u, v))).map(|(u, v)| texel(u, v))
        .max_by_key(|c| (c[3] > 0, luma(*c) as u32)).unwrap_or([0; 4]);
    let black = [0, 0, 0, white[3]];
    paint(rgba, width, area, &|u, v| {
        let (a, b) = (texel(bx, v as usize), texel(bx + bl - 1, v as usize));
        let t = ((u - bx as f32) / bl as f32).clamp(0.0, 1.0);
        Some(std::array::from_fn(|k| (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t) as u8))
    });
    let mut draw = |points: &[(f32, f32)], colour: [u8; 4]| {
        shape(rgba, width, area, black, &|u, v| polygon((u, v), points) - 0.9);
        shape(rgba, width, area, colour, &|u, v| polygon((u, v), points));
    };
    if chevrons {
        for x in [36.0, 44.0, 52.0] {
            draw(&[(x, 100.0), (x + 2.2, 100.0), (x + 5.2, 103.5), (x + 2.2, 107.0), (x, 107.0), (x + 2.8, 103.5)], white);
        }
    } else {
        let arrow = [(121.0, 102.3), (129.5, 98.6), (129.5, 100.6), (135.0, 100.6), (135.0, 104.0), (129.5, 104.0), (129.5, 106.4)];
        draw(&arrow, white);
        let shaft = texel(132, 102);
        shape(rgba, width, area, shaft, &|u, v| polygon((u, v), &[(129.6, 100.9), (134.7, 100.9), (134.7, 103.7), (129.6, 103.7)]));
    }
}

/// Lettering of the shoulder and system buttons, in a neutral technical font whatever the chosen one.
const BUTTON_FONT: usize = 4;
static LABELS: [([usize; 4], [usize; 4], Word); 6] = [
    ([128, 56, 21, 16], [132, 58, 14, 12], w("l1", [0; 4], "L1", false)), ([152, 56, 21, 16], [156, 58, 15, 12], w("l2", [0; 4], "L2", false)),
    ([176, 56, 21, 16], [180, 58, 14, 12], w("r1", [0; 4], "R1", false)), ([200, 56, 21, 16], [204, 58, 15, 12], w("r2", [0; 4], "R2", false)),
    ([1, 80, 41, 16], [4, 83, 36, 11], w("select", [0; 4], "SELECT", false)), ([48, 80, 42, 16], [53, 83, 33, 11], w("start", [0; 4], "START", false))];

/// Controller buttons of the icon sheet 420, same cells in every language; colours come from the palette in use.
fn buttons(rgba: &mut [u8], width: usize, texel: &dyn Fn(usize, usize) -> [u8; 4]) {
    let cells = |[x, y, l, h]: [usize; 4]| (y..y + h).flat_map(move |v| (x..x + l).map(move |u| (u, v)));
    let darkest = |r: [usize; 4]| cells(r).map(|(u, v)| texel(u, v)).filter(|c| c[3] > 0).min_by_key(|c| luma(*c) as u32).unwrap_or([0; 4]);
    let chroma = |c: [u8; 4]| if c[3] == 0 { 0 } else { c[..3].iter().max().unwrap() - c[..3].iter().min().unwrap() };
    // Face buttons: rim, disc, symbol.
    for (n, cx) in [9usize, 33, 57, 81].into_iter().enumerate() {
        let area = [cx - 9, 55, 19, 20];
        let colour = cells([cx - 6, 57, 13, 13]).map(|(u, v)| texel(u, v)).max_by_key(|&c| (chroma(c), c[3])).unwrap_or([0; 4]);
        let (rim, face) = (darkest(area), texel(cx - 7, 64));
        paint(rgba, width, area, &|_, _| Some([0; 4]));
        let x = cx as f32;
        shape(rgba, width, area, rim, &|u, v| (u - x).hypot(v - 64.8) - 9.0);
        shape(rgba, width, area, face, &|u, v| (u - x).hypot(v - 64.8) - 8.0);
        shape(rgba, width, area, colour, &|u, v| {
            let line = |a, b| segment((u, v), a, b);
            let d = match n {
                0 => polygon((u, v), &[(x, 58.2), (x + 5.2, 67.4), (x - 5.2, 67.4)]).abs(),
                1 => line((x - 4.2, 59.8), (x + 4.2, 68.2)).min(line((x + 4.2, 59.8), (x - 4.2, 68.2))),
                2 => ((u - x).hypot(v - 64.0) - 5.3).abs(),
                _ => polygon((u, v), &[(x - 4.5, 59.5), (x + 4.5, 59.5), (x + 4.5, 68.5), (x - 4.5, 68.5)]).abs(),
            };
            d - 0.65
        });
    }
    // Direction arrows: down, left, right (grey then blue arm), and up.
    for (x, y, direction) in [(97, 57, 0), (105, 57, 0), (97, 65, 1), (105, 65, 1), (97, 73, 2), (105, 73, 2), (113, 57, 3), (121, 57, 3)] {
        let (l, h) = if direction == 0 || direction == 3 { (5.0, 6.0) } else { (6.0, 4.0) };
        let (a, b) = (x as f32, y as f32);
        let points = match direction {
            0 => [(a, b), (a + l, b), (a + l, b + 3.5), (a + l / 2.0, b + h), (a, b + 3.5)],
            1 => [(a, b + h / 2.0), (a + 2.2, b), (a + l, b), (a + l, b + h), (a + 2.2, b + h)],
            2 => [(a + l, b + h / 2.0), (a + l - 2.2, b + h), (a, b + h), (a, b), (a + l - 2.2, b)],
            _ => [(a + l / 2.0, b), (a + l, b + 2.5), (a + l, b + h), (a, b + h), (a, b + 2.5)],
        };
        let area = [x - 1, y - 1, l as usize + 2, h as usize + 2];
        let (fill, rim) = (texel(x + l as usize / 2, y + h as usize / 2), darkest(area));
        paint(rgba, width, area, &|_, _| Some([0; 4]));
        shape(rgba, width, area, rim, &|u, v| polygon((u, v), &points) - 1.0);
        shape(rgba, width, area, fill, &|u, v| polygon((u, v), &points));
    }
    // Shoulder and system buttons: the plate stays, its lettering is redrawn.
    for (plate, letters, word) in &LABELS {
        let [x, y, l, h] = *letters;
        let back = darkest(*plate);
        let ink = cells(*letters).map(|(u, v)| texel(u, v)).max_by_key(|c| if c[3] == 0 { 0 } else { luma(*c) as u32 }).unwrap_or([0; 4]);
        paint(rgba, width, *letters, &|_, _| Some(back));
        let size = [l * SMOOTHNESS, h * SMOOTHNESS];
        let key = (BUTTON_FONT, word.text, false, size, false, 0);
        let drawing = MASKS.lock().unwrap().get_or_insert_default().entry(key).or_insert_with(|| Arc::new(mask(sharp_font::font_value(BUTTON_FONT), word, size, false))).clone();
        for v in 0..size[1] {
            for u in 0..size[0] {
                let at = ((y * SMOOTHNESS + v) * width * SMOOTHNESS + x * SMOOTHNESS + u) * 4;
                let under: [u8; 4] = rgba[at..at + 4].try_into().unwrap();
                rgba[at..at + 4].copy_from_slice(&blend(under, ink, drawing.face[v * size[0] + u]));
            }
        }
    }
}

/// Colour `top` (coverage 0..=255) over `under`, straight alpha.
fn blend(under: [u8; 4], top: [u8; 4], coverage: u8) -> [u8; 4] {
    let a = top[3] as u32 * coverage as u32 / 255;
    let full = top[3].max(1) as u32;
    // Full opacity of the game palette is that of `top`.
    let rest = under[3] as u32 * (full - a.min(full)) / full;
    let total = a + rest;
    if total == 0 { return under; }
    let k = |i: usize| ((top[i] as u32 * a + under[i] as u32 * rest) / total) as u8;
    [k(0), k(1), k(2), total.min(255) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_table() {
        for (language, sheets) in &SHEETS {
            // Same files and same word ids in every language.
            assert_eq!(sheets.len(), SHEETS[0].1.len());
            for (sheet, reference) in sheets.iter().zip(SHEETS[0].1) {
                assert_eq!(sheet.file, reference.file);
                // Banners vary: some languages show arrows where others write a word.
                let ids = |s: &Sheet| s.words.iter().filter(|w| !matches!(w.kind, Kind::Banner | Kind::Chevrons | Kind::Arrow)).map(|w| w.id).collect::<Vec<_>>();
                assert_eq!(ids(sheet), ids(reference), "{language:?} {}", sheet.file);
                let [width, height] = sheet.size;
                for word in sheet.words {
                    let [x, y, w, h] = word.rect;
                    assert!(!word.text.is_empty() && w > 2 && h > 2 && x + w <= width && y + h <= height, "{} {:?}", word.text, word.rect);
                    for n in 1..sharp_font::NAMES.len() { for c in word.text.chars() { assert!(sharp_font::font_value(n).lookup_glyph_index(c) != 0, "{} {c}", sharp_font::NAMES[n]); } }
                }
            }
        }
    }

    #[test]
    fn unknown_sheet_and_original_font() {
        assert!(find(&vec![0u8; 256 * 256]).is_none());
        // With the original font the table is never consulted.
        sharp_font::rule(0);
        assert!(!sharp_font::active() && !sharp_font::icons());
    }

    #[test]
    fn artwork_is_kept() {
        // Checkerboard background: nothing is sampled, the sheet is only upscaled.
        let board = |x: usize, y: usize| if (x + y) & 1 == 0 { [9, 9, 9, 128] } else { [200, 0, 0, 128] };
        assert!(sample(&board, [1, 1, 20, 10], 64, false).is_none());
    }
}
