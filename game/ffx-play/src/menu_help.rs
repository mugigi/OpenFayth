//! Pages of the *Help* tab of the menu: short, one idea per paragraph.
use crate::ui_text::{self, pick};

pub struct Topic {
    pub name: &'static str,
    /// Shown under the list, before the page is opened.
    pub about: &'static str,
    /// Heading, then text. On the page of the buttons: button, then what it does.
    pub items: Vec<(&'static str, &'static str)>,
    pub buttons: bool,
}

/// What the player holds: the pages only speak of the buttons and files that exist there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Device { /** Computer without a pad. */ Keyboard, /** Computer with a pad. */ Pad, /** Linux handheld. */ Handheld, Android }

impl Device {
    /// `window`: on a computer.
    pub fn here(window: bool) -> Device {
        if cfg!(target_os = "android") { Device::Android } else if !window { Device::Handheld }
        else if crate::engine::KEYBOARD_ONLY.load(std::sync::atomic::Ordering::Relaxed) { Device::Keyboard } else { Device::Pad }
    }
}

pub fn topics(d: Device) -> Vec<Topic> { vec![buttons(d), mods(), picture(), saves(), languages(d), trouble(d), project()] }

fn page(name: [&'static str; 5], about: [&'static str; 5], items: &[([&'static str; 5], [&'static str; 5])]) -> Topic {
    Topic { name: pick(name), about: pick(about), items: items.iter().map(|&(h, t)| (pick(h), pick(t))).collect(), buttons: false }
}

fn buttons(d: Device) -> Topic {
    let open = pick(["Ouvrir ce menu", "Open this menu", "Dieses Menü öffnen", "Apri questo menu", "Abrir este menú"]);
    let logos = pick(["Passer les logos", "Skip the logos", "Logos überspringen", "Salta i loghi", "Saltar los logotipos"]);
    let mut items = match d {
        // The letters are the same ones on the QWERTY, AZERTY and QWERTZ keyboards.
        Device::Keyboard => vec![
            (pick(["Flèches", "Arrows", "Pfeile", "Frecce", "Flechas"]), pick(["Se déplacer, choisir", "Move, choose", "Bewegen, wählen", "Muoversi, scegliere", "Moverse, elegir"])),
            ("X", pick(["Valider, parler", "Confirm, talk", "Bestätigen, sprechen", "Confermare, parlare", "Confirmar, hablar"])),
            ("C", pick(["Annuler, retour", "Cancel, back", "Abbrechen, zurück", "Annullare, indietro", "Cancelar, volver"])),
            ("V", pick(["Menu du jeu", "Game menu", "Spielmenü", "Menu del gioco", "Menú del juego"])),
            (pick(["Entrée", "Enter", "Enter", "Invio", "Intro"]), pick(["Pause, passer les logos", "Pause, skip the logos", "Pause, Logos überspringen", "Pausa, salta i loghi", "Pausa, saltar los logotipos"])),
            ("F2", open)],
        _ => vec![(ui_text::SELECT, pick(["Garder appuyé : ce menu, partout", "Hold it: this menu, anywhere", "Halten: dieses Menü, überall", "Tieni premuto: questo menu, ovunque", "Mantén: este menú, en todas partes"])),
            (ui_text::SELECT, pick(["Appui court : l'aide du jeu en combat", "Short press: the game's help in battle", "Kurz: die Hilfe des Spiels im Kampf", "Breve: l'aiuto del gioco in battaglia", "Breve: la ayuda del juego en combate"])),
            (ui_text::START, logos)],
    };
    match d {
        Device::Keyboard | Device::Pad => items.extend([
            ("F6", pick(["Nouvelle sauvegarde rapide", "New quick save", "Neuer Schnellspeicherstand", "Nuovo salvataggio rapido", "Nuevo guardado rápido"])),
            ("F11", pick(["Plein écran", "Full screen", "Vollbild", "Schermo intero", "Pantalla completa"])),
            ("F5", pick(["État daté, à envoyer en cas de bug", "Dated state, to send with a bug report", "Datierter Stand für Fehlerberichte", "Stato datato da inviare per i bug", "Estado con fecha para informar errores"])),
            (pick(["Échap", "Esc", "Esc", "Esc", "Esc"]), pick(["Quitter le jeu", "Quit the game", "Spiel beenden", "Esci dal gioco", "Salir del juego"]))]),
        Device::Handheld | Device::Android => {}
    }
    Topic { name: pick(["Les touches", "Buttons", "Tasten", "I tasti", "Los botones"]), items, buttons: true,
        about: pick(["Ouvrir le menu, sauvegarder, quitter.", "Open the menu, save, quit.", "Menü öffnen, speichern, beenden.", "Aprire il menu, salvare, uscire.", "Abrir el menú, guardar, salir."]) }
}

fn mods() -> Topic {
    page(["Les mods", "Mods", "Mods", "Le mod", "Los mods"],
        ["Plus facile, plus dur, plus rapide, plus beau.", "Easier, harder, faster, prettier.", "Leichter, schwerer, schneller, schöner.", "Più facile, più difficile, più veloce, più bello.", "Más fácil, más difícil, más rápido, más bonito."],
        &[(["Trop dur ? Trop facile ?", "Too hard? Too easy?", "Zu schwer? Zu leicht?", "Troppo difficile? Troppo facile?", "¿Muy difícil? ¿Muy fácil?"],
            ["Difficulté règle les ennemis, tes dégâts et le nombre de combats.", "Difficulty sets the enemies, your damage and how often you fight.", "Schwierigkeit regelt Gegner, deinen Schaden und die Zahl der Kämpfe.", "Difficoltà regola i nemici, i tuoi danni e il numero di scontri.", "Dificultad ajusta los enemigos, tu daño y el número de combates."]),
          (["Une corvée ?", "Tired of the grind?", "Keine Lust auf Mühe?", "Troppa fatica?", "¿Demasiado esfuerzo?"],
            ["Triche allège les éclairs, les papillons et la course de chocobos.", "Cheats ease the lightning bolts, the butterflies and the chocobo race.", "Cheats erleichtern Blitze, Falter und das Chocobo-Rennen.", "Trucchi semplifica fulmini, farfalle e corsa dei Chocobo.", "Trucos facilita los rayos, las mariposas y la carrera de chocobos."]),
          (["Pressé ?", "In a hurry?", "Keine Zeit?", "Hai fretta?", "¿Tienes prisa?"],
            ["Vitesse accélère le jeu avec les boutons de ton choix. Tu peux aussi passer les cinématiques.", "Speed makes the game faster, with the buttons you choose. You can skip the cutscenes too.", "Tempo beschleunigt das Spiel mit Tasten deiner Wahl. Szenen lassen sich auch überspringen.", "Velocità accelera il gioco con i tasti che scegli. Puoi anche saltare le scene.", "Velocidad acelera el juego con los botones que elijas. También puedes saltar las escenas."]),
          (["Des héros plus beaux", "Better-looking heroes", "Schönere Helden", "Eroi più belli", "Héroes más bonitos"],
            ["Modèles détaillés garde partout les visages des gros plans.", "Detailed models keep the close-up faces everywhere.", "Detaillierte Modelle zeigen überall die Gesichter der Nahaufnahmen.", "Modelli dettagliati mantiene ovunque i volti dei primi piani.", "Modelos detallados mantiene en todas partes las caras de los primeros planos."]),
          (["Et le jeu d'origine ?", "And the original game?", "Und das Original?", "E il gioco originale?", "¿Y el juego original?"],
            ["Au départ, tous les mods sont coupés. Tu actives seulement ce qui te plaît.", "All mods are off at first. Switch on only what you like.", "Anfangs sind alle Mods aus. Schalte nur ein, was dir gefällt.", "All'inizio le mod sono tutte spente. Attivi solo ciò che ti piace.", "Al principio todos los mods están apagados. Activa solo lo que te guste."])])
}

fn picture() -> Topic {
    page(["Une belle image", "A better picture", "Ein schöneres Bild", "Un'immagine migliore", "Una imagen mejor"],
        ["Les réglages qui comptent vraiment.", "The settings that really matter.", "Die Einstellungen, die wirklich zählen.", "Le impostazioni che contano davvero.", "Los ajustes que de verdad importan."],
        &[(["La résolution d'abord", "Resolution first", "Zuerst die Auflösung", "Prima la risoluzione", "Primero la resolución"],
            ["C'est ce qui change le plus l'image. Monte-la tant que le jeu reste fluide.", "It changes the picture the most. Raise it as long as the game stays smooth.", "Sie verändert das Bild am meisten. Erhöhe sie, solange das Spiel flüssig bleibt.", "È ciò che cambia di più l'immagine. Alzala finché il gioco resta fluido.", "Es lo que más cambia la imagen. Súbela mientras el juego vaya fluido."]),
          (["16/9", "16:9", "16:9", "16:9", "16:9"],
            ["Montre plus de décor sur les côtés. Les vidéos, elles, restent en 4/3 comme sur le disque.", "Shows more scenery on the sides. The videos stay in 4:3, as they are on the disc.", "Zeigt mehr Umgebung an den Seiten. Videos bleiben in 4:3, wie auf der Disc.", "Mostra più scenario ai lati. I video restano in 4:3, come sul disco.", "Muestra más escenario a los lados. Los vídeos siguen en 4:3, como en el disco."]),
          (["Des mouvements plus doux", "Smoother movement", "Weichere Bewegungen", "Movimenti più fluidi", "Movimientos más suaves"],
            ["Fluidité ajoute des images entre celles du jeu, sans changer sa vitesse.", "The frame rate setting adds pictures between the game's own, at the same game speed.", "Die Bildrate fügt Bilder zwischen denen des Spiels ein, ohne es zu beschleunigen.", "La fluidità aggiunge immagini tra quelle del gioco, senza cambiarne la velocità.", "La fluidez añade imágenes entre las del juego, sin cambiar su velocidad."]),
          (["Pour vérifier", "How to check", "Zum Prüfen", "Per controllare", "Para comprobarlo"],
            ["Affiche les FPS dans l'onglet Interface.", "Show the FPS, in the Interface tab.", "Lass dir im Reiter Anzeige die FPS zeigen.", "Mostra gli FPS nella scheda Interfaccia.", "Muestra los FPS en la pestaña Interfaz."])])
}

fn saves() -> Topic {
    page(["Sauvegarder", "Saving", "Speichern", "Salvare", "Guardar"],
        ["Partout, tout de suite, et sans rien perdre.", "Anywhere, at once, without losing anything.", "Überall, sofort und ohne Verluste.", "Ovunque, subito e senza perdere nulla.", "En cualquier lugar, al momento y sin perder nada."],
        &[(["Comme sur la console", "As on the console", "Wie auf der Konsole", "Come sulla console", "Como en la consola"],
            ["Les sphères de sauvegarde du jeu marchent normalement.", "The save spheres of the game work as usual.", "Die Speichersphäroiden des Spiels funktionieren wie gewohnt.", "Le sfere di salvataggio del gioco funzionano come sempre.", "Las esferas de guardado del juego funcionan como siempre."]),
          (["N'importe où", "Anywhere", "Überall", "Ovunque", "En cualquier lugar"],
            ["L'onglet Sauvegardes garde l'instant exact, même en plein combat.", "The Saves tab keeps the exact moment, even in the middle of a battle.", "Der Reiter Spielstände hält den genauen Moment fest, sogar mitten im Kampf.", "La scheda Salvataggi conserva l'istante esatto, anche in piena battaglia.", "La pestaña Guardado conserva el instante exacto, incluso en pleno combate."]),
          (["Reprendre", "Coming back", "Weiterspielen", "Riprendere", "Continuar"],
            ["Sur l'écran titre, Continuer ramène la plus récente en quelques secondes.", "On the title screen, Continue brings back the latest one in a few seconds.", "Im Titelbildschirm holt Fortsetzen den neuesten Stand in wenigen Sekunden zurück.", "Nella schermata del titolo, Continua riporta l'ultima in pochi secondi.", "En la pantalla de título, Continuar trae la más reciente en unos segundos."]),
          (["D'une autre version", "From another version", "Aus einer anderen Version", "Da un'altra versione", "De otra versión"],
            ["Interface, Importer une sauvegarde : PCSX2, Steam, PS3, PS Vita, Switch.", "Interface, Import a save: PCSX2, Steam, PS3, PS Vita, Switch.", "Anzeige, Spielstand importieren: PCSX2, Steam, PS3, PS Vita, Switch.", "Interfaccia, Importa un salvataggio: PCSX2, Steam, PS3, PS Vita, Switch.", "Interfaz, Importar una partida: PCSX2, Steam, PS3, PS Vita, Switch."]),
          (["Le bon réflexe", "A good habit", "Eine gute Gewohnheit", "Una buona abitudine", "Una buena costumbre"],
            ["Passe quand même par une sphère de temps en temps : deux sauvegardes valent mieux qu'une.", "Use a sphere now and then all the same: two saves are better than one.", "Nutze trotzdem ab und zu eine Sphäre: Zwei Spielstände sind besser als einer.", "Usa comunque una sfera ogni tanto: due salvataggi sono meglio di uno.", "Usa igualmente una esfera de vez en cuando: dos partidas valen más que una."])])
}

fn languages(d: Device) -> Topic {
    let mut t = page(["Langues et voix", "Languages and voices", "Sprachen und Stimmen", "Lingue e voci", "Idiomas y voces"],
        ["Changer les textes, écouter les voix japonaises.", "Change the texts, listen to the Japanese voices.", "Texte wechseln, japanische Stimmen hören.", "Cambiare i testi, ascoltare le voci giapponesi.", "Cambiar los textos, escuchar las voces japonesas."],
        &[(["Changer les textes", "Change the texts", "Texte wechseln", "Cambiare i testi", "Cambiar los textos"],
            ["Mets les fichiers language-*.bin dans le dossier du jeu, puis choisis dans Interface.", "Put the language-*.bin files in the game folder, then choose in Interface.", "Lege die Dateien language-*.bin in den Spielordner und wähle dann unter Anzeige.", "Metti i file language-*.bin nella cartella del gioco, poi scegli in Interfaccia.", "Pon los archivos language-*.bin en la carpeta del juego y elige en Interfaz."]),
          (["Les voix japonaises", "The Japanese voices", "Die japanischen Stimmen", "Le voci giapponesi", "Las voces japonesas"],
            ["Même principe avec leur fichier .bin, ou l'ISO japonaise. Le choix est dans Audio.", "The same with their .bin file, or the Japanese ISO. Choose them in Audio.", "Genauso mit ihrer .bin-Datei oder der japanischen ISO. Die Auswahl steht unter Audio.", "Lo stesso con il loro file .bin, o con la ISO giapponese. La scelta è in Audio.", "Lo mismo con su archivo .bin, o con la ISO japonesa. Se eligen en Audio."]),
          (["D'où viennent ces fichiers ?", "Where do these files come from?", "Woher kommen diese Dateien?", "Da dove vengono questi file?", "¿De dónde salen esos archivos?"],
            ["OpenFayth Setup les crée à partir de tes propres disques.", "OpenFayth Setup makes them from your own discs.", "OpenFayth Setup erstellt sie aus deinen eigenen Discs.", "OpenFayth Setup li crea dai tuoi dischi.", "OpenFayth Setup los crea a partir de tus propios discos."])]);
    if d == Device::Android {
        // The files are added in the application, not in a folder.
        t.items[0].1 = pick(["Dans l'appli, Settings > Add language or Japanese voice files, puis choisis dans Interface.", "In the app, Settings > Add language or Japanese voice files, then choose in Interface.", "In der App: Settings > Add language or Japanese voice files. Dann unter Anzeige wählen.", "Nell'app, Settings > Add language or Japanese voice files, poi scegli in Interfaccia.", "En la app, Settings > Add language or Japanese voice files, y luego elige en Interfaz."]);
        t.items[1].1 = pick(["Même bouton avec leur fichier .bin. Le choix est dans Audio.", "The same button, with their .bin file. Choose them in Audio.", "Derselbe Knopf, mit ihrer .bin-Datei. Die Auswahl steht unter Audio.", "Stesso pulsante, con il loro file .bin. La scelta è in Audio.", "El mismo botón, con su archivo .bin. Se eligen en Audio."]);
    }
    t
}

fn trouble(d: Device) -> Topic {
    let mut t = page(["Un problème ?", "Something wrong?", "Ein Problem?", "Un problema?", "¿Algún problema?"],
        ["Jeu lent, bug, plantage : que faire ?", "Slow game, bug, crash: what to do?", "Langsam, Fehler, Absturz: was tun?", "Gioco lento, bug, blocco: che fare?", "Juego lento, error, cierre: ¿qué hacer?"],
        &[(["Le jeu est lent", "The game is slow", "Das Spiel ist langsam", "Il gioco è lento", "El juego va lento"],
            ["Baisse la résolution, puis coupe les ombres réalistes.", "Lower the resolution, then switch off the realistic shadows.", "Senke die Auflösung und schalte dann die realistischen Schatten aus.", "Abbassa la risoluzione, poi disattiva le ombre realistiche.", "Baja la resolución y luego quita las sombras realistas."]),
          (["Tu as trouvé un bug", "You found a bug", "Du hast einen Fehler gefunden", "Hai trovato un bug", "Has encontrado un error"],
            ["Dis-nous où tu étais et ce que tu faisais : github.com/mugigi/OpenFayth, page Issues.", "Tell us where you were and what you were doing: github.com/mugigi/OpenFayth, Issues page.", "Sag uns, wo du warst und was du getan hast: github.com/mugigi/OpenFayth, Seite Issues.", "Dicci dov'eri e cosa facevi: github.com/mugigi/OpenFayth, pagina Issues.", "Dinos dónde estabas y qué hacías: github.com/mugigi/OpenFayth, página Issues."])]);
    t.items.push((pick(["Le détail qui aide", "What helps the most", "Was am meisten hilft", "Ciò che aiuta di più", "Lo que más ayuda"]), match d {
        Device::Keyboard | Device::Pad => pick(["Écris keep_logs=1 dans openfayth.ini, rejoue la scène, puis joins le fichier log_….txt.", "Write keep_logs=1 in openfayth.ini, play the scene again, then attach the log_….txt file.", "Schreib keep_logs=1 in openfayth.ini, spiele die Szene erneut und hänge log_….txt an.", "Scrivi keep_logs=1 in openfayth.ini, rigioca la scena e allega il file log_….txt.", "Escribe keep_logs=1 en openfayth.ini, repite la escena y adjunta el archivo log_….txt."]),
        Device::Handheld => pick(["Écris KEEP_LOGS=1 dans launch.sh, rejoue la scène, puis joins le fichier log_….txt.", "Write KEEP_LOGS=1 in launch.sh, play the scene again, then attach the log_….txt file.", "Schreib KEEP_LOGS=1 in launch.sh, spiele die Szene erneut und hänge log_….txt an.", "Scrivi KEEP_LOGS=1 in launch.sh, rigioca la scena e allega il file log_….txt.", "Escribe KEEP_LOGS=1 en launch.sh, repite la escena y adjunta el archivo log_….txt."]),
        Device::Android => pick(["Dans l'appli, Settings : coche Keep a log, puis rejoue la scène.", "In the app, Settings: tick Keep a log, then play the scene again.", "In der App unter Settings: Keep a log ankreuzen, dann die Szene erneut spielen.", "Nell'app, Settings: spunta Keep a log, poi rigioca la scena.", "En la app, Settings: marca Keep a log y repite la escena."]),
    }));
    if matches!(d, Device::Keyboard | Device::Pad) {
        t.items.push((pick(["L'image du disque a bougé", "The disc image has moved", "Das Disc-Image wurde verschoben", "L'immagine del disco è stata spostata", "La imagen del disco ha cambiado de sitio"]),
            pick(["Le jeu te demande où elle est, puis il s'en souvient.", "The game asks you where it is, then remembers it.", "Das Spiel fragt dich, wo es liegt, und merkt es sich.", "Il gioco ti chiede dov'è, poi se lo ricorda.", "El juego te pregunta dónde está y luego lo recuerda."])));
    }
    t
}

fn project() -> Topic {
    page(["OpenFayth, c'est quoi ?", "What is OpenFayth?", "Was ist OpenFayth?", "Che cos'è OpenFayth?", "¿Qué es OpenFayth?"],
        ["Le projet en trente secondes.", "The project in thirty seconds.", "Das Projekt in dreißig Sekunden.", "Il progetto in trenta secondi.", "El proyecto en treinta segundos."],
        &[(["Ton disque, un nouveau moteur", "Your disc, a new engine", "Deine Disc, eine neue Engine", "Il tuo disco, un nuovo motore", "Tu disco, un motor nuevo"],
            ["Le jeu de ton disque est traduit pour ta machine, et un nouveau moteur dessine l'image.", "The game on your disc is translated for your machine, and a new engine draws the picture.", "Das Spiel deiner Disc wird für dein Gerät übersetzt, eine neue Engine zeichnet das Bild.", "Il gioco del tuo disco è tradotto per il tuo dispositivo e un nuovo motore disegna l'immagine.", "El juego de tu disco se traduce para tu máquina y un motor nuevo dibuja la imagen."]),
          (["Gratuit et ouvert", "Free and open", "Kostenlos und offen", "Gratuito e aperto", "Gratis y abierto"],
            ["Tout le code est public. Aucun lien avec Square Enix.", "All the code is public. Not related to Square Enix.", "Der ganze Code ist öffentlich. Keine Verbindung zu Square Enix.", "Tutto il codice è pubblico. Nessun legame con Square Enix.", "Todo el código es público. Sin relación con Square Enix."]),
          (["Encore en bêta", "Still a beta", "Noch eine Beta", "Ancora in beta", "Todavía en beta"],
            ["Personne ne l'a encore vérifié du début à la fin. Sauvegarde souvent !", "Nobody has checked it from beginning to end yet. Save often!", "Noch hat es niemand von Anfang bis Ende geprüft. Speichere oft!", "Nessuno l'ha ancora verificato dall'inizio alla fine. Salva spesso!", "Nadie lo ha comprobado aún de principio a fin. ¡Guarda a menudo!"]),
          (["Ta vie privée", "Your privacy", "Deine Privatsphäre", "La tua privacy", "Tu privacidad"],
            ["Le jeu demande seulement à GitHub s'il existe une nouvelle version. Rien d'autre.", "The game only asks GitHub whether a newer version exists. Nothing else.", "Das Spiel fragt GitHub nur, ob es eine neue Version gibt. Sonst nichts.", "Il gioco chiede solo a GitHub se esiste una nuova versione. Nient'altro.", "El juego solo pregunta a GitHub si hay una versión nueva. Nada más."]),
          (["En parler autour de toi", "Spreading the word", "Weitersagen", "Parlarne in giro", "Darlo a conocer"],
            ["Oui, avec plaisir ! Mais ne partage jamais ton ISO ni le jeu que tu as créé.", "Yes, please! But never share your ISO, nor the game that you built.", "Ja, gern! Aber teile nie deine ISO oder das Spiel, das du erstellt hast.", "Sì, volentieri! Ma non condividere mai la tua ISO né il gioco che hai creato.", "¡Sí, con gusto! Pero no compartas nunca tu ISO ni el juego que has creado."])])
}
