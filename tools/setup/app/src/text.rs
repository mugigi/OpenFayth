//! Every sentence shown to the player, in the five languages.

use crate::make::{Failure, Stage, Target};

/// Language of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ui {
    En,
    Fr,
    De,
    It,
    Es,
}

impl Ui {
    pub fn from_locale(locale: &str) -> Ui {
        match locale.get(..2).unwrap_or("").to_ascii_lowercase().as_str() {
            "fr" => Ui::Fr,
            "de" => Ui::De,
            "it" => Ui::It,
            "es" => Ui::Es,
            _ => Ui::En,
        }
    }

    /// `OPENFAYTH_LANG` if set, else the system's language.
    pub fn system() -> Ui {
        let locale = std::env::var("OPENFAYTH_LANG").ok().or_else(sys_locale::get_locale);
        Ui::from_locale(locale.as_deref().unwrap_or("en"))
    }

    fn pick(self, all: [&'static str; 5]) -> &'static str {
        all[self as usize]
    }
}

macro_rules! sentences {
    ($($name:ident: $en:expr, $fr:expr, $de:expr, $it:expr, $es:expr;)*) => {
        impl Ui {
            $(pub fn $name(self) -> &'static str { self.pick([$en, $fr, $de, $it, $es]) })*
        }
    };
}

sentences! {
    update_available:
        "Update available, click to download:",
        "Mise à jour disponible, cliquez pour la télécharger :",
        "Update verfügbar, zum Herunterladen klicken:",
        "Aggiornamento disponibile, clicca per scaricarlo:",
        "Actualización disponible, haz clic para descargarla:";
    subtitle:
        "Builds the game on your computer from your own Final Fantasy X disc image. Nothing else to install.",
        "Crée le jeu sur votre ordinateur à partir de votre image disque de Final Fantasy X. Rien d'autre à installer.",
        "Erstellt das Spiel auf Ihrem Computer aus Ihrem eigenen Final-Fantasy-X-Abbild. Nichts weiter zu installieren.",
        "Crea il gioco sul tuo computer dalla tua immagine disco di Final Fantasy X. Nient'altro da installare.",
        "Crea el juego en tu ordenador a partir de tu imagen de disco de Final Fantasy X. No hay que instalar nada más.";
    disc_title:
        "1. Your disc image", "1. Votre image disque", "1. Ihr Disc-Abbild", "1. La tua immagine disco",
        "1. Tu imagen de disco";
    choose:
        "Choose a disc image", "Choisir une image de disque", "Disc-Abbild auswählen",
        "Scegli un'immagine disco", "Elegir una imagen de disco";
    drop_hint:
        "or drop it on this window (.iso, European version)",
        "ou déposez-la sur cette fenêtre (.iso, version européenne)",
        "oder auf dieses Fenster ziehen (.iso, europäische Version)",
        "oppure trascinala su questa finestra (.iso, versione europea)",
        "o arrástrala a esta ventana (.iso, versión europea)";
    checking_image:
        "Checking the disc image…", "Vérification de l'image…", "Disc-Abbild wird geprüft…",
        "Controllo dell'immagine…", "Comprobando la imagen…";
    disc_refused:
        "This disc image cannot be used. You need a European Final Fantasy X disc image (.iso).",
        "Cette image disque ne peut pas être utilisée. Il faut une image (.iso) de Final Fantasy X, version européenne.",
        "Dieses Abbild kann nicht verwendet werden. Sie brauchen ein europäisches Final-Fantasy-X-Abbild (.iso).",
        "Questa immagine non può essere usata. Serve un'immagine (.iso) europea di Final Fantasy X.",
        "Esta imagen no se puede usar. Necesitas una imagen (.iso) europea de Final Fantasy X.";
    where_title:
        "2. Where do you want to play?", "2. Où voulez-vous jouer ?", "2. Wo möchten Sie spielen?",
        "2. Dove vuoi giocare?", "2. ¿Dónde quieres jugar?";
    handheld:
        "Linux handhelds (ARM)", "Consoles portables Linux (ARM)", "Linux-Handhelds (ARM)",
        "Console portatili Linux (ARM)", "Consolas portátiles Linux (ARM)";
    this_computer:
        "this computer", "cet ordinateur", "dieser Computer", "questo computer", "este ordenador";
    copy_disc:
        "Copy the disc image too", "Copier aussi l'image disque", "Das Disc-Abbild mitkopieren",
        "Copia anche l'immagine disco", "Copiar también la imagen de disco";
    split_disc:
        "In parts of 2000 MB (for FAT32 memory cards)", "En morceaux de 2000 Mo (cartes mémoire en FAT32)",
        "In Teilen zu 2000 MB (für FAT32-Speicherkarten)", "In parti da 2000 MB (per schede FAT32)",
        "En partes de 2000 MB (para tarjetas FAT32)";
    extras_title:
        "3. Optional: voices and languages", "3. Facultatif : voix et langues", "3. Optional: Stimmen und Sprachen",
        "3. Facoltativo: voci e lingue", "3. Opcional: voces e idiomas";
    extras_hint:
        "From your other disc images. In the game, you then choose them in the menu, Audio.",
        "À partir de vos autres images disque. Dans le jeu, le choix se fait ensuite dans le menu, Audio.",
        "Aus Ihren anderen Disc-Abbildern. Im Spiel wählen Sie sie dann im Menü unter Audio.",
        "Dalle tue altre immagini disco. Nel gioco si scelgono poi nel menu, Audio.",
        "A partir de tus otras imágenes de disco. En el juego se eligen después en el menú, Audio.";
    voices:
        "Japanese voices", "Voix japonaises", "Japanische Stimmen", "Voci giapponesi", "Voces japonesas";
    choose_voices:
        "Choose the Japanese disc image", "Choisir l'image du disque japonais", "Japanisches Disc-Abbild auswählen",
        "Scegli l'immagine del disco giapponese", "Elegir la imagen del disco japonés";
    text_languages:
        "Text languages", "Langues des textes", "Textsprachen", "Lingue dei testi", "Idiomas de los textos";
    add_language:
        "+  Add a language", "+  Ajouter une langue", "+  Sprache hinzufügen", "+  Aggiungi una lingua", "+  Añadir un idioma";
    from_your_disc:
        "from your disc", "de votre disque", "von Ihrer Disc", "dal tuo disco", "de tu disco";
    same_language:
        "This is the language of your game disc: it is already included.",
        "C'est la langue de votre disque de jeu : elle est déjà incluse.",
        "Das ist die Sprache Ihrer Spieldisc: Sie ist schon enthalten.",
        "È la lingua del tuo disco di gioco: è già inclusa.",
        "Es el idioma de tu disco del juego: ya está incluido.";
    only_extras:
        "Only add these to the game already in this folder", "Ajouter seulement ceci au jeu déjà présent dans ce dossier",
        "Nur dies zum Spiel in diesem Ordner hinzufügen", "Aggiungi solo questi al gioco già in questa cartella",
        "Añadir solo esto al juego que ya está en esta carpeta";
    phone_extras:
        "On the phone, copy these files too and add them in the application, Settings.",
        "Copiez aussi ces fichiers sur le téléphone, puis ajoutez-les dans l'application, Settings.",
        "Kopieren Sie auch diese Dateien auf das Telefon und fügen Sie sie in der App unter Settings hinzu.",
        "Copia anche questi file sul telefono e aggiungili nell'applicazione, Settings.",
        "Copia también estos archivos al teléfono y añádelos en la aplicación, Settings.";
    logs_title:
        "4. Optional: help the project", "4. Facultatif : aider le projet", "4. Optional: dem Projekt helfen",
        "4. Facoltativo: aiutare il progetto", "4. Opcional: ayudar al proyecto";
    keep_logs:
        "Keep a log of each run", "Garder un journal de chaque partie", "Von jedem Start ein Protokoll behalten",
        "Conserva un registro di ogni partita", "Guardar un registro de cada partida";
    logs_hint:
        "This is a beta version: a log helps to fix problems. It stays on your device, nothing is sent; you choose whether to share it.",
        "C'est une version bêta : un journal aide à corriger les problèmes. Il reste sur votre appareil, rien n'est envoyé ; vous choisissez de le partager ou non.",
        "Dies ist eine Betaversion: Ein Protokoll hilft, Fehler zu beheben. Es bleibt auf Ihrem Gerät, nichts wird gesendet; Sie entscheiden, ob Sie es teilen.",
        "È una versione beta: un registro aiuta a correggere i problemi. Resta sul tuo dispositivo, non viene inviato nulla; scegli tu se condividerlo.",
        "Es una versión beta: un registro ayuda a corregir problemas. Se queda en tu dispositivo, no se envía nada; tú decides si lo compartes.";
    output:
        "Folder of the game", "Dossier du jeu", "Spielordner", "Cartella del gioco", "Carpeta del juego";
    change:
        "Change…", "Modifier…", "Ändern…", "Cambia…", "Cambiar…";
    create:
        "Create my game", "Créer mon jeu", "Mein Spiel erstellen", "Crea il mio gioco", "Crear mi juego";
    cancel:
        "Cancel", "Annuler", "Abbrechen", "Annulla", "Cancelar";
    cancelling:
        "Cancelling…", "Annulation…", "Wird abgebrochen…", "Annullamento…", "Cancelando…";
    cancelled:
        "Cancelled.", "Annulé.", "Abgebrochen.", "Annullato.", "Cancelado.";
    ready:
        "Your game is ready", "Votre jeu est prêt", "Ihr Spiel ist fertig", "Il tuo gioco è pronto",
        "Tu juego está listo";
    play:
        "Play", "Jouer", "Spielen", "Gioca", "Jugar";
    open_folder:
        "Open folder", "Ouvrir le dossier", "Ordner öffnen", "Apri cartella", "Abrir carpeta";
    try_again:
        "Try again", "Réessayer", "Erneut versuchen", "Riprova", "Reintentar";
    delete_temporary:
        "Delete temporary files", "Supprimer les fichiers temporaires", "Temporäre Dateien löschen",
        "Elimina i file temporanei", "Borrar los archivos temporales";
    full_log:
        "Full log:", "Journal complet :", "Vollständiges Protokoll:", "Registro completo:", "Registro completo:";
}

impl Ui {
    /// The sentences about disc images, shared with the disc converter.
    pub fn discs(self) -> openfayth_disc_converter::text::Ui {
        use openfayth_disc_converter::text::Ui as Discs;
        [Discs::En, Discs::Fr, Discs::De, Discs::It, Discs::Es][self as usize]
    }

    pub fn target(self, target: Target) -> &'static str {
        match target {
            Target::Windows => "Windows",
            Target::Linux => "Linux",
            Target::Handheld => self.handheld(),
            Target::Android => "Android (APK)",
            Target::Mac => "macOS (Apple silicon)",
        }
    }

    /// `language`: in English, as the generator gives it.
    pub fn language(self, language: &str) -> &'static str {
        let names = match language {
            "English" => ["English", "anglais", "Englisch", "inglese", "inglés"],
            "French" => ["French", "français", "Französisch", "francese", "francés"],
            "German" => ["German", "allemand", "Deutsch", "tedesco", "alemán"],
            "Italian" => ["Italian", "italien", "Italienisch", "italiano", "italiano"],
            "Spanish" => ["Spanish", "espagnol", "Spanisch", "spagnolo", "español"],
            _ => ["unknown", "inconnue", "unbekannt", "sconosciuta", "desconocido"],
        };
        self.pick(names)
    }

    pub fn disc_ok(self, language: &str) -> String {
        let name = self.language(language);
        match self {
            Ui::En => format!("Disc recognised: {name}."),
            Ui::Fr => format!("Disque reconnu : {name}."),
            Ui::De => format!("Disc erkannt: {name}."),
            Ui::It => format!("Disco riconosciuto: {name}."),
            Ui::Es => format!("Disco reconocido: {name}."),
        }
    }

    pub fn stage(self, stage: Stage) -> String {
        match stage {
            Stage::Extras(..) => self.pick(["Adding voices and languages", "Ajout des voix et des langues", "Stimmen und Sprachen werden hinzugefügt", "Aggiunta di voci e lingue", "Añadiendo voces e idiomas"]).into(),
            Stage::Unpacking(_) => self.pick(["Unpacking", "Décompression", "Entpacken", "Estrazione", "Descomprimiendo"]).into(),
            Stage::Translating(_) => {
                self.pick(["Translating the game", "Traduction du jeu", "Spiel wird übersetzt", "Traduzione del gioco", "Traduciendo el juego"]).into()
            }
            Stage::Compiling(n, total) => match self {
                Ui::En => format!("Compiling: {n} of {total} parts"),
                Ui::Fr => format!("Compilation : {n} parties sur {total}"),
                Ui::De => format!("Kompilieren: {n} von {total} Teilen"),
                Ui::It => format!("Compilazione: {n} parti su {total}"),
                Ui::Es => format!("Compilando: {n} de {total} partes"),
            },
            Stage::Updating(_) => self.pick([
                "Updating the program, a few seconds",
                "Mise à jour du programme, quelques secondes",
                "Programm wird aktualisiert, einige Sekunden",
                "Aggiornamento del programma, pochi secondi",
                "Actualizando el programa, unos segundos",
            ]).into(),
            Stage::Finishing => self.pick(["Finishing", "Finalisation", "Abschluss", "Operazioni finali", "Terminando"]).into(),
        }
    }

    pub fn long_wait(self) -> &'static str {
        self.pick([
            "This takes a while, often 20 minutes or more. Some parts are much longer than others.",
            "C'est long, souvent 20 minutes ou plus. Certaines parties prennent bien plus de temps que d'autres.",
            "Das dauert, oft 20 Minuten oder länger. Manche Teile brauchen viel länger als andere.",
            "Ci vuole tempo, spesso 20 minuti o più. Alcune parti richiedono molto più tempo di altre.",
            "Tarda, a menudo 20 minutos o más. Algunas partes necesitan mucho más tiempo que otras.",
        ])
    }

    pub fn elapsed(self, seconds: u64) -> String {
        let t = format!("{} min {:02} s", seconds / 60, seconds % 60);
        match self {
            Ui::En => format!("{t} elapsed"),
            Ui::Fr => format!("écoulé : {t}"),
            Ui::De => format!("vergangen: {t}"),
            Ui::It => format!("trascorso: {t}"),
            Ui::Es => format!("transcurrido: {t}"),
        }
    }

    pub fn space(self, need: u64, free: u64) -> String {
        let gb = |b: u64| format!("{:.1}", b as f64 / 1e9);
        let (need, free) = (gb(need), gb(free));
        match self {
            Ui::En => format!("Disk space needed: about {need} GB ({free} GB free)."),
            Ui::Fr => format!("Espace disque nécessaire : environ {need} Go ({free} Go libres)."),
            Ui::De => format!("Benötigter Speicherplatz: etwa {need} GB ({free} GB frei)."),
            Ui::It => format!("Spazio necessario: circa {need} GB ({free} GB liberi)."),
            Ui::Es => format!("Espacio necesario: unos {need} GB ({free} GB libres)."),
        }
    }

    pub fn failure(self, failure: &Failure) -> String {
        match failure {
            Failure::Cancelled => self.cancelled().into(),
            Failure::Extras(f) => self.discs().failure(f),
            Failure::NoSpace(need, free) => {
                let more = self.pick([
                    "Not enough disk space. Free some space or choose another folder.",
                    "Espace disque insuffisant. Libérez de la place ou choisissez un autre dossier.",
                    "Nicht genug Speicherplatz. Schaffen Sie Platz oder wählen Sie einen anderen Ordner.",
                    "Spazio insufficiente. Libera spazio o scegli un'altra cartella.",
                    "No hay espacio suficiente. Libera espacio o elige otra carpeta.",
                ]);
                format!("{more} {}", self.space(*need, *free))
            }
            Failure::NotWritable(detail) => format!(
                "{} ({detail})",
                self.pick([
                    "This folder cannot be written to: choose another one.",
                    "Impossible d'écrire dans ce dossier : choisissez-en un autre.",
                    "In diesen Ordner kann nicht geschrieben werden: wählen Sie einen anderen.",
                    "Impossibile scrivere in questa cartella: scegline un'altra.",
                    "No se puede escribir en esta carpeta: elige otra.",
                ])
            ),
            Failure::WorkNotEmpty(folder) => format!(
                "{} {}",
                self.pick([
                    "This folder holds files that are not ours. Choose another folder:",
                    "Ce dossier contient des fichiers qui ne sont pas les nôtres. Choisissez un autre dossier :",
                    "Dieser Ordner enthält fremde Dateien. Wählen Sie einen anderen:",
                    "Questa cartella contiene file non nostri. Scegline un'altra:",
                    "Esta carpeta contiene archivos ajenos. Elige otra:",
                ]),
                folder.display()
            ),
            Failure::NotPacked => self
                .pick([
                    "This program is incomplete: download it from the releases page.",
                    "Ce programme est incomplet : téléchargez-le depuis la page des versions publiées.",
                    "Dieses Programm ist unvollständig: Laden Sie es von der Release-Seite herunter.",
                    "Questo programma è incompleto: scaricalo dalla pagina delle versioni.",
                    "Este programa está incompleto: descárgalo desde la página de versiones.",
                ])
                .into(),
            Failure::Unpack(detail) => format!(
                "{} ({detail})",
                self.pick([
                    "Unpacking failed. Check the disk space, or download the program again.",
                    "La décompression a échoué. Vérifiez l'espace disque, ou retéléchargez le programme.",
                    "Das Entpacken ist fehlgeschlagen. Prüfen Sie den Speicherplatz oder laden Sie das Programm neu.",
                    "Estrazione non riuscita. Controlla lo spazio su disco o riscarica il programma.",
                    "No se ha podido descomprimir. Revisa el espacio o vuelve a descargar el programa.",
                ])
            ),
            Failure::Translate(detail) => format!(
                "{} ({detail})",
                self.pick([
                    "The game could not be translated from this disc image.",
                    "Le jeu n'a pas pu être traduit à partir de cette image disque.",
                    "Das Spiel konnte aus diesem Abbild nicht übersetzt werden.",
                    "Non è stato possibile tradurre il gioco da questa immagine.",
                    "No se ha podido traducir el juego desde esta imagen.",
                ])
            ),
            // Zig cannot start under Wine, which is how handhelds and phones run Windows programs.
            Failure::Compile(detail) if detail.contains("zig self exe path") => self.pick([
                "The game cannot be created here: this Windows program is running through Wine or a similar layer. Use a real Windows or Linux computer, choose Android there, then copy OpenFayth.apk and your disc image to your device.",
                "Le jeu ne peut pas être créé ici : ce programme Windows tourne à travers Wine ou un équivalent. Utilisez un vrai ordinateur Windows ou Linux, choisissez-y Android, puis copiez OpenFayth.apk et votre image disque sur votre appareil.",
                "Das Spiel kann hier nicht erstellt werden: Dieses Windows-Programm läuft über Wine oder Ähnliches. Verwenden Sie einen echten Windows- oder Linux-Computer, wählen Sie dort Android und kopieren Sie dann OpenFayth.apk und Ihr Abbild auf Ihr Gerät.",
                "Il gioco non può essere creato qui: questo programma Windows gira tramite Wine o simili. Usa un vero computer Windows o Linux, scegli lì Android, poi copia OpenFayth.apk e la tua immagine disco sul dispositivo.",
                "El juego no se puede crear aquí: este programa de Windows funciona a través de Wine o similar. Usa un ordenador Windows o Linux de verdad, elige allí Android y copia después OpenFayth.apk y tu imagen de disco a tu dispositivo.",
            ]).to_string(),
            Failure::Compile(detail) => format!(
                "{} ({detail})",
                self.pick([
                    "Compiling failed. Try again with a short folder such as C:\\OpenFayth and other programs closed; if it fails again, please report it with the file setup-log.txt.",
                    "La compilation a échoué. Réessayez dans un dossier court comme C:\\OpenFayth, les autres programmes fermés ; si l'échec persiste, signalez-le avec le fichier setup-log.txt.",
                    "Das Kompilieren ist fehlgeschlagen. Versuchen Sie es mit einem kurzen Ordner wie C:\\OpenFayth und ohne andere Programme erneut; hilft das nicht, melden Sie es bitte mit der Datei setup-log.txt.",
                    "Compilazione non riuscita. Riprova con una cartella breve come C:\\OpenFayth e gli altri programmi chiusi; se fallisce ancora, segnalalo con il file setup-log.txt.",
                    "La compilación ha fallado. Inténtalo de nuevo en una carpeta corta como C:\\OpenFayth y con los demás programas cerrados; si vuelve a fallar, avísanos con el archivo setup-log.txt.",
                ])
            ),
            Failure::Finish(detail) => format!(
                "{} ({detail})",
                self.pick([
                    "The game folder could not be completed. Close the game if it is running, then try again.",
                    "Le dossier du jeu n'a pas pu être terminé. Fermez le jeu s'il est ouvert, puis réessayez.",
                    "Der Spielordner konnte nicht fertiggestellt werden. Beenden Sie das Spiel und versuchen Sie es erneut.",
                    "Impossibile completare la cartella del gioco. Chiudi il gioco se è aperto e riprova.",
                    "No se ha podido completar la carpeta del juego. Cierra el juego si está abierto y reinténtalo.",
                ])
            ),
        }
    }
}
