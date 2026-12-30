# OpenFayth

Play **Final Fantasy X** (PlayStation 2, European version) as a real program on **Windows, Linux, Linux handhelds and Android**. No emulator.

**You need your own disc.** Nothing from the game is included here: OpenFayth builds the game on *your* computer, from *your* disc image.

## Play in 4 steps

1. **Download OpenFayth Setup** from the [releases page](../../releases): the `windows` file or the `linux` file.
   *(Windows shows a warning because the program is not signed: click* More info*, then* Run anyway*.)*
2. **Open it and choose your disc image** (`.iso`).
3. **Choose where you want to play**: Windows, Linux, Linux handheld or Android.
4. **Click "Create my game"** and take a break: 20 to 40 minutes, more on a slow computer. Then click **Play**.

That's all. There is nothing else to install.

**To play again**, open the `OpenFayth` folder next to the setup program:

| You play on | What to do |
|---|---|
| **Windows** | double-click `OpenFayth.exe` |
| **Linux** | double-click `OpenFayth` |
| **Android** | copy `OpenFayth.apk` and your disc image to the phone, open the APK, choose the disc image, then **Play** |
| **Linux handheld** (ARM) | copy the folder to the memory card, start `launch.sh` |

## In the game

- Plug in a controller, or use the keyboard: arrows to move, **X** to confirm, **C** to cancel, **Enter** for Start.
- **Hold Select** (or press **F2**) to open the **settings**, anywhere, even in the middle of a battle: picture size, 16:9, smoother motion, language, fonts, speed-up,
  skipping cutscenes, save states...
- **HD characters, straight from your disc**: *Mods > Detailed models* gives Tidus, Yuna, Auron, Kimahri, Wakka, Lulu and Rikku the detailed
  models of the cutscenes everywhere, in exploration and in battle. Nothing to download, off by default.
- **Easier or harder**: *Mods* also has the strength and the HP of the enemies, and multipliers for the damage dealt and the party's defense.
  All off by default.
- **Less grind**: *Mods > Cheats* has more gil and AP, an invincible party, unlimited MP, overdrives always ready, and shortcuts for the lightning bolts,
  the butterflies, the chocobo race and Wakka's blitzball prizes. All off by default.
- **Captured monsters**: *Mods > Captured monsters* shows, place by place, how many of each you have, and what the Monster Arena still needs.
- Save with the game's own save spheres. Save states are handy, but may stop working in a later version.

## Common questions

**Which disc works?** The European version (PAL), in any language: English, French, German, Italian or Spanish. The American, Japanese,
International and HD Remaster versions do not work as the main disc.

**Can I have the Japanese voices, or another language?** Yes: it is the optional step in OpenFayth Setup. Add your Japanese disc image for the
voices, and your other European discs for the languages. You can do it later too: choose the same folder again.

**Creating the game stops at the end with an error.** With versions before 1.2.4, a long folder name was enough on Windows: take the latest version. If it still
fails, open an [issue](../../issues) with the file `setup-log.txt`.

**Can I continue a save from another version?** Yes: menu of the game, *Interface > Import a save*. It reads PCSX2, ARMSX2 and NetherSX2 memory cards
(`.ps2`), single saves (`.psu`, `.psv`), Steam and Switch saves (`ffx_000`...), PS3 and PS Vita saves once decrypted, and the progress inside a PCSX2 save
state (`.p2s`): you then start from the last save sphere or the beginning of the scene. The save is added to the game's memory card, your file is not changed. Final Fantasy X only, not X-2.
On a Linux handheld, copy the files into a folder named `import` next to the game first; on Android, use the button on the application's first page.

**The game asks for the disc image.** You moved it. Show the game where it is: it remembers the place. You can also copy it into the game's folder and name it
`game.iso`.

**The game does not start on Windows.** Update your graphics driver: the game needs Vulkan.

**Does it use the internet?** Only to see whether a newer version exists: at the start, it reads the number of the latest release on
GitHub. Nothing about you or the game is sent, and nothing is installed by itself. On Windows, Linux, handhelds and Android, when the new version
allows it, the menu (on Android, the first screen) offers *Update to …*: it downloads the program from GitHub only when you say yes, and the previous one is put back if
the new one does not start. In the game, *Interface > Check for updates* turns it off
(on Android, *Settings* in the app).

**Is it finished?** No, it is a beta. Most of the game runs, but nobody has checked it from beginning to end yet. Save often.

**Something is wrong. How can I help?** Open an [issue](../../issues) and say where you were in the game. A log helps: tick the logs box in
OpenFayth Setup, or write `keep_logs=1` in `openfayth.ini`. Logs are off by default and nothing is ever sent by itself.

**Can someone give me the game?** No. Never share or ask for disc images, or for a game built with OpenFayth.

---

# Technical section

*You do not need anything below to play.*

### Maintainers wanted

The author built this in two months of intense work and is now taking a rest. **The project is looking for people to
carry it on**: fork it, open pull requests, or open an issue to offer to maintain it. Start with [TODO.md](TODO.md) (what is
left, by priority), [docs/architecture.md](docs/architecture.md) (how it fits together) and
[CONTRIBUTING.md](CONTRIBUTING.md) (the rules, first of all: nothing from the game). Answers to issues may be slow.

### How it works

The game's program is translated once from your disc into Rust (static recompilation) and compiled; the program that runs it comes already compiled. Everything you see is
drawn by a new Vulkan / OpenGL ES engine that reads the models, textures and maps from the disc image: the console's graphics chip is
not imitated.

- [docs/technical.md](docs/technical.md): building with your own tools, command lines, variables, every option in detail
- [docs/architecture.md](docs/architecture.md): how the code is organised
- [TODO.md](TODO.md): what is left to do, by priority

### State

- The game starts, and exploration, battles, menus, cutscenes and films run with the native engine. The authors compare
  it scene by scene with an emulator, but **the game has not been verified from beginning to end**. Expect graphical
  differences, missing effects and possibly crashes. Save often.
- **Discs**: the five European (PAL) discs can be the base, `SCES_504.90` (English) to `SCES_504.94`: the generator
  produces the same code from each. Every other version, including the International / HD Remaster releases, is refused.
- Parts of the runtime (threads, input/output processor interface, some sound calls) still reproduce the console's
  behaviour.
- The settings menu follows the language of the game (English, French, German, Italian or Spanish).

| Platform | Graphics | State |
|---|---|---|
| Windows x86-64 | Vulkan | played by the authors (cross-compiled from Linux) |
| Linux x86-64 | Vulkan, OpenGL ES | used for development, mostly with a software graphics driver |
| Linux handheld (ARM64) | OpenGL ES | played by the authors at the game's normal speed |
| Android (ARM64) | OpenGL ES, Vulkan | experimental, tried by the authors on one phone, with both OpenGL ES and Vulkan |
| anything else | | not tested |

### Licence

GPL-3.0-or-later, see [LICENSE](LICENSE). Work by others is listed in [CREDITS.md](CREDITS.md). The licence covers this repository, not
the game: the code generated from your disc is derived from a copyrighted work. Keep it, and any program built from it, to yourself.

OpenFayth is a fan project. It is not affiliated with, endorsed by or sponsored by Square Enix or Sony. *Final Fantasy* is a trademark of Square
Enix.
