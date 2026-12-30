//! *Interface > Import a save*: puts in the game's memory card the saves of other versions of the game (PCSX2 and its Android
//! relatives, Steam, PS3, PS Vita, Switch). See `p2s_import::saves` for what is read.
use crate::{disc_choice, ui_text::pick};
use p2s_import::saves::{self, Refusal};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where the player leaves the files on a system without a file window; also looked at first elsewhere.
const FOLDER: &str = "import";
static LAST: Mutex<Option<&'static str>> = Mutex::new(None);

/// For the menu: what the last import did, else what can be imported.
pub fn about() -> &'static str { LAST.lock().unwrap().unwrap_or("PCSX2, ARMSX2, NetherSX2, Steam, PS3, PS Vita, Switch.") }

fn card() -> PathBuf { std::env::var_os("FFX_MC_DIR").map_or_else(|| "memcard0".into(), PathBuf::from) }

/// `SCES-50491`: the game looks for the saves of its own disc only.
fn code() -> Option<String> {
    let disc = PathBuf::from(std::env::var_os("FFX_ISO")?);
    Some(ffx_assets::language_pack::disc_language(&disc)?.program().replace('_', "-").replace('.', ""))
}

/// (saves added, saves already there, why the last refused file was refused).
fn import(files: &[PathBuf], card: &Path, code: &str) -> (usize, usize, Option<String>) {
    let (mut added, mut known, mut problem) = (0, 0, None);
    for f in files {
        match saves::read(f) {
            Ok(list) => for save in list {
                match saves::write(card, code, save) {
                    Ok(true) => added += 1,
                    Ok(false) => known += 1,
                    Err(e) => { eprintln!("IMPORT {}: {e}", card.display()); problem = Some(pick(["Écriture impossible dans le dossier du jeu.", "The game folder cannot be written.", "Der Spielordner ist schreibgeschützt.", "Impossibile scrivere nella cartella del gioco.", "No se puede escribir en la carpeta del juego."]).to_string()) }
                }
            },
            Err(why) => {
                eprintln!("IMPORT {}: {why:?}", f.display());
                problem = Some(match why {
                    Refusal::Compressed => pick(["Fichier compressé : importe une carte .ps2 ou un fichier .psu.", "Compressed file: import a .ps2 card or a .psu file.", "Komprimierte Datei: Nimm eine .ps2-Karte oder eine .psu-Datei.", "File compresso: importa una scheda .ps2 o un file .psu.", "Archivo comprimido: importa una tarjeta .ps2 o un archivo .psu."]),
                    _ => pick(["Aucune sauvegarde de Final Fantasy X, ou fichier encore chiffré.", "No Final Fantasy X save in it, or still encrypted.", "Kein Spielstand von Final Fantasy X, oder noch verschlüsselt.", "Nessun salvataggio di Final Fantasy X, o ancora cifrato.", "Sin partidas de Final Fantasy X, o aún cifrado."]),
                }.to_string());
            }
        }
    }
    (added, known, problem)
}

fn files_left() -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(FOLDER).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.is_file()).collect();
    files.sort();
    files
}

fn done((added, known, problem): (usize, usize, Option<String>)) {
    let text = match (added, known, problem) {
        (0, 0, Some(why)) => why,
        (0, _, _) => pick(["Cette sauvegarde est déjà dans le jeu.", "This save is already in the game.", "Dieser Spielstand ist schon im Spiel.", "Questo salvataggio è già nel gioco.", "Esta partida ya está en el juego."]).into(),
        (n, _, _) => pick(["Ajoutées : {n}. Écran titre, « Charger une partie ».", "Added: {n}. Title screen, \"Load Game\".", "Hinzugefügt: {n}. Titelbild, Spiel laden.", "Aggiunti: {n}. Schermata del titolo, carica partita.", "Añadidas: {n}. Pantalla de título, cargar partida."]).replace("{n}", &n.to_string()),
    };
    // At the start, no menu is open to say it.
    if cfg!(target_os = "android") { crate::save_states::announce(text.clone()); }
    *LAST.lock().unwrap() = Some(text.leak());
}

/// The line of the menu. The files left in the folder first, else the file window of the system.
pub fn run() {
    let Some(code) = code() else { return };
    let left = files_left();
    if !left.is_empty() { return done(import(&left, &card(), &code)); }
    if !disc_choice::has_window() {
        let _ = std::fs::create_dir_all(FOLDER);
        *LAST.lock().unwrap() = Some(pick(["Copie tes fichiers dans le dossier « import » du jeu, puis reviens ici.", "Copy your files into the \"import\" folder of the game, then come back here.", "Kopiere deine Dateien in den Ordner „import“ des Spiels und komm zurück.", "Copia i file nella cartella «import» del gioco, poi torna qui.", "Copia tus archivos en la carpeta «import» del juego y vuelve aquí."]).into());
        return;
    }
    let title = pick(["Sauvegarde à importer (.ps2, .psu, .p2s, ffx_000...)", "Save to import (.ps2, .psu, .p2s, ffx_000...)", "Spielstand importieren (.ps2, .psu, .p2s, ffx_000...)", "Salvataggio da importare (.ps2, .psu, .p2s, ffx_000...)", "Partida a importar (.ps2, .psu, .p2s, ffx_000...)"]);
    if let Some(file) = disc_choice::any_file(title) { done(import(&[file], &card(), &code)); }
}

/// Android: the files chosen on the home screen of the application were copied into the folder. They are only copies.
pub fn at_start() {
    if !cfg!(target_os = "android") { return; }
    let (left, Some(code)) = (files_left(), code()) else { return };
    if left.is_empty() { return; }
    done(import(&left, &card(), &code));
    for f in left { let _ = std::fs::remove_file(f); }
}
