//! Optional helpers (the "Mods" tab of the menu), all switched off at the start. They change the rules, not the picture.
use crate::engine_hooks::original;
use crate::regs::*;
use ps2_rt::Ctx;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU8, Ordering::Relaxed};

/// Frequency of random battles, in percent; 0 = none. Story battles do not depend on it.
pub static ENCOUNTERS: AtomicU16 = AtomicU16::new(100);
/// Sheet of the targeted enemy, without the weapon that gives it.
pub static SENSOR: AtomicBool = AtomicBool::new(false);
/// The party members who stayed out of the battle also receive the AP.
pub static AP_FOR_ALL: AtomicBool = AtomicBool::new(false);
/// Multipliers, in percent: damage dealt by the party, resistance of the party, AP earned, strength and toughness of the enemies.
pub static DAMAGE: AtomicU16 = AtomicU16::new(100);
pub static DEFENSE: AtomicU16 = AtomicU16::new(100);
pub static AP: AtomicU16 = AtomicU16::new(100);
pub static ENEMIES: AtomicU16 = AtomicU16::new(100);
pub static ENEMY_HP: AtomicU16 = AtomicU16::new(100);
/// Gil won in battle, in percent.
pub static GIL: AtomicU16 = AtomicU16::new(100);
/// The cheats that are only on or off, in the order of `Cheat`.
pub static CHEATS: [AtomicBool; 9] = [const { AtomicBool::new(false) }; 9];
/// Sigils of the celestial weapons, in the order of `SIGILS`, one bit each: those that the party has, those to give.
pub static SIGILS_OWNED: AtomicU8 = AtomicU8::new(0);
pub static SIGILS_TO_GIVE: AtomicU8 = AtomicU8::new(0);
/// How many of each monster the Monster Arena has received, for the menu.
pub static CAPTURES: [AtomicU8; 139] = [const { AtomicU8::new(0) }; 139];
/// First four letters of the game's name for the current map: its area.
pub static ZONE: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cheat { /** The party loses no HP in battle. */ Invincible, /** Spells use up no MP. */ Magic, /** Overdrive gauges always full. */ Overdrive, /** Enemies always leave their rare item. */ RareItems,
    /** Thunder Plains: one bolt avoided is worth two hundred in a row. */ Lightning, /** Macalania: the time of the butterfly hunt stands still. */ Butterflies, /** Calm Lands: one balloon is enough to win the race in zero seconds. */ Race,
    /** Luca: Wakka's prizes are offered at once, and the first three places win them. */ Blitzball,
    /** Al Bhed is shown as if every primer had been found. */ AlBhed }

pub const TO_CONV_ALBHED_WORD: u32 = 0x0020_21f8;
pub const MS_BATTLE_ENCOUNT_EXE: u32 = 0x001a_e658;
pub const MS_MENU_CHECK_LOOK: u32 = 0x001d_c100;
pub const MS_BTL_GET_TERM: u32 = 0x001d_c888;
pub const MS_CALC_DAMAGE_COMMAND: u32 = 0x001c_2ed8;

/// `MsBattleEncountExe(terrain, group, distance)`: the draw depends only on the distance travelled.
pub fn encounter(c: &mut Ctx) {
    match ENCOUNTERS.load(Relaxed) {
        100 => {}
        p => c.set_f(12, c.f(12) * p as f32 / 100.0),
    }
    original(c, MS_BATTLE_ENCOUNT_EXE);
}

/// `TOConvAlbhedWord(letter, result)`: a letter of an Al Bhed sentence, translated if its primer has been found. The primers
/// themselves stay as they are: they are still to be found, and nothing goes into the save.
pub fn al_bhed_letter(c: &mut Ctx) {
    const PRIMERS: usize = 0x0031_d1e0;
    if !CHEATS[Cheat::AlBhed as usize].load(Relaxed) { return original(c, TO_CONV_ALBHED_WORD); }
    let found: [u8; 4] = c.ram[PRIMERS..PRIMERS + 4].try_into().unwrap();
    write(&mut c.ram, PRIMERS, &0x03ff_ffffu32.to_le_bytes());
    original(c, TO_CONV_ALBHED_WORD);
    write(&mut c.ram, PRIMERS, &found);
}

/// `MsMenuCheckLook()`: -1 if an ally able to act has the ability. Undecipherable enemies stay so.
pub fn sensor(c: &mut Ctx) {
    if SENSOR.load(Relaxed) { return_value_value(c, u32::MAX) } else { original(c, MS_MENU_CHECK_LOOK) }
}

/// `MsBtlGetTerm()`: end of the battle; removes the AP of those who did not act, are dead or petrified.
pub fn battle_end(c: &mut Ctx) {
    // Battle rewards: present (18 bytes), active (+0x24), AP earned (+0x80, one word each).
    const GAINS: usize = 0x0031_fbf0;
    // Party: 0x94 bytes per character; bit 4 of +0x2c = has joined the group.
    const TEAM: usize = 0x0031_ea9c;
    let all_value = AP_FOR_ALL.load(Relaxed);
    let group: Vec<usize> = (0..7).filter(|i| all_value && c.ram[TEAM + 0x94 * i + 0x2c] & 0x10 != 0).collect();
    for i in &group { c.ram[GAINS + 0x24 + i] = 1; }
    original(c, MS_BTL_GET_TERM);
    // Visible on the rewards screen, so distributed by it.
    for i in group { if c.lw((GAINS + 0x80 + 4 * i) as u32) != 0 { c.ram[GAINS + i] = 1; } }
    // Before it is paid out: the rewards screen shows what the player really gets.
    const GIL_WON: usize = GAINS + 0xcc;
    let gil = c.lw(GIL_WON as u32) as i32 as i64;
    if gil > 0 { write(&mut c.ram, GIL_WON, &((gil * GIL.load(Relaxed) as i64 / 100).min(999_999_999) as u32).to_le_bytes()); }
    let percent = AP.load(Relaxed) as i64;
    if percent != 100 {
        for i in 0..18 {
            // +0x38: total before the battle, +0x80: total after it.
            let (before, after) = (c.lw((GAINS + 0x38 + 4 * i) as u32) as i32 as i64, c.lw((GAINS + 0x80 + 4 * i) as u32) as i32 as i64);
            if after > before {
                let total = (before + (after - before) * percent / 100).min(999_999_999) as u32;
                c.ram[GAINS + 0x80 + 4 * i..][..4].copy_from_slice(&total.to_le_bytes());
            }
        }
    }
}

/// `MsCalcDamageCommand(source, target, command, formula, power, flags, gauge, ...)`: raw damage, before the elements, the
/// protections and the 9999 limit. Only what one side inflicts to the HP of the other changes, never the healing.
pub fn damage(c: &mut Ctx) {
    // BtlChr +0x0c: number of the fighter.
    let number = |c: &Ctx, a: usize| c.ram.get((c.u32(a) as usize & 0x1ff_ffff) + 0x0c).copied().unwrap_or(0);
    let (source, target) = (number(c, A0), number(c, A1));
    let (formula, gauge) = (c.u32(A3), c.u32(A0 + 6));
    original(c, MS_CALC_DAMAGE_COMMAND);
    let value = c.u32(V0) as i32;
    if gauge != 1 || value <= 0 || !scaled(formula) { return; }
    let percent = [DAMAGE.load(Relaxed), DEFENSE.load(Relaxed), ENEMIES.load(Relaxed), ENEMY_HP.load(Relaxed)];
    c.set32(V0, scale(value, monster(source), monster(target), percent) as u32);
}

/// `MsGetRamChrMonster`: the enemies are the fighters 20 to 27; the party and its aeons come before.
fn monster(number: u8) -> bool { (20..28).contains(&number) }

/// Shares of the HP (Demi...) keep their meaning.
fn scaled(formula: u32) -> bool { !matches!(formula, 5 | 8) }

fn scale(value: i32, from_monster: bool, to_monster: bool, [damage, defense, strength, hp]: [u16; 4]) -> i32 {
    let (up, down) = match (from_monster, to_monster) {
        (false, true) => (damage, hp),
        (true, false) => (strength, defense),
        _ => return value,
    };
    (value as i64 * up as i64 / down.max(1) as i64).clamp(1, 9_999_999) as i32
}

// ------------------------------------------------------------------ cheats: only memory changes, once per picture

fn word(ram: &[u8], a: usize) -> usize { ram.get(a..a + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize) }
fn write(ram: &mut [u8], a: usize, v: &[u8]) { if let Some(place) = ram.get_mut(a..a + v.len()) { place.copy_from_slice(v); } }

/// One number of an event script: place of the instruction (from the start of the code), its original bytes around it,
/// place of the number (two bytes) among them, value with the cheat. The scripts have the same code on every European disc.
struct Patch { event: u16, cheat: Cheat, at: usize, before: &'static [u8], number: usize, value: u16 }

/// "take 1 off the tenths": 0 instead.
const fn clock(at: usize) -> Patch { Patch { event: 241, cheat: Cheat::Butterflies, at, before: &[0x9f, 0x32, 0, 0xae, 1, 0, 0x15], number: 4, value: 0 } }
/// "take 3 seconds off per balloon": 60 instead.
const fn balloons(at: usize) -> Patch { Patch { event: 223, cheat: Cheat::Race, at, before: &[0x9f, 0x87, 0, 0xae, 3, 0, 0x16, 0x15], number: 4, value: 60 } }
/// "add 3 seconds per bird": 0 instead.
const fn birds(at: usize) -> Patch { Patch { event: 223, cheat: Cheat::Race, at, before: &[0x9f, 0x89, 0, 0xae, 3, 0, 0x16, 0x14], number: 4, value: 0 } }

/// A number of the script that draws the prizes of the league and of the tournament.
const fn prizes(at: usize, before: &'static [u8], value: u16) -> Patch { Patch { event: 347, cheat: Cheat::Blitzball, at, before, number: 4, value } }

const PATCHES: [Patch; 13] = [clock(0x7983), clock(0x79f9), balloons(134_258), balloons(138_727), balloons(143_196), balloons(147_665),
    birds(134_266), birds(138_735), birds(143_204), birds(147_673),
    // "more than 249 battles fought by Wakka", "more than 449": more than 0. Then "one chance in two": always.
    prizes(52_350, &[0xb5, 0xab, 0x01, 0xae, 0xf9, 0, 0x0a], 0), prizes(58_809, &[0xb5, 0xab, 0x01, 0xae, 0xc1, 0x01, 0x0a], 0), prizes(52_375, &[0xb0, 0x70, 0x01, 0xae, 2, 0, 0xb5, 0xa6, 0, 0xae, 0, 0], 1)];

/// To call at the end of each picture.
pub fn cheats(ram: &mut [u8]) {
    apply_cheats(ram, &|k| CHEATS[k as usize].load(Relaxed));
    sigils(ram);
    const RECEIVED: usize = 0x0031_d6dc;
    if let Some(received) = ram.get(RECEIVED..RECEIVED + CAPTURES.len()) { for (place, n) in CAPTURES.iter().zip(received) { place.store(*n, Relaxed); } }
    // The script opens with the place of the map's name.
    let script = word(ram, SCRIPT) & 0x1ff_ffff;
    if script != 0 { ZONE.store(word(ram, script + word(ram, script + 12)) as u32, Relaxed); }
}

/// Numbers of the sigils among the key items: Sun, Moon, Saturn, Jupiter, Mercury, Mars, Venus.
const SIGILS: [usize; 7] = [36, 38, 40, 43, 45, 47, 49];

/// Gives the sigils asked for in the menu, as the game does: one bit per key item, kept in the save.
fn sigils(ram: &mut [u8]) {
    const KEY_ITEMS: usize = 0x0031_d95c;
    let give = SIGILS_TO_GIVE.swap(0, Relaxed);
    let mut owned = 0;
    for (k, n) in SIGILS.into_iter().enumerate() {
        let Some(items) = ram.get_mut(KEY_ITEMS + n / 8) else { return };
        if give >> k & 1 != 0 { *items |= 1 << (n % 8); }
        owned |= (*items >> (n % 8) & 1) << k;
    }
    SIGILS_OWNED.store(owned, Relaxed);
}

/// Script of the current map.
const SCRIPT: usize = 0x0058_d498;

fn apply_cheats(ram: &mut [u8], on: &dyn Fn(Cheat) -> bool) {
    const EVENT: usize = 0x0031_94d0;
    // Switches left in the game by its developers.
    for (a, cheat) in [(0x0031_7319, Cheat::Invincible), (0x0031_7321, Cheat::Magic), (0x0031_7331, Cheat::RareItems)] { write(ram, a, &[on(cheat) as u8]); }
    fighters(ram, on);
    let event = (word(ram, EVENT) & 0xffff) as u16;
    if matches!(event, 140 | 162 | 263) && on(Cheat::Lightning) { lightning(ram); }
    if on(Cheat::Blitzball) { blitzball(ram); }
    let script = word(ram, SCRIPT) & 0x1ff_ffff;
    if script == 0 { return; }
    let code = script + word(ram, script + 0x30);
    for p in PATCHES.iter().filter(|p| p.event == event) {
        let Some(found) = ram.get_mut(code + p.at..code + p.at + p.before.len()) else { continue };
        // The script being loaded, or another one: nothing is touched.
        let (number, new) = (p.number..p.number + 2, p.value.to_le_bytes());
        let known = found[number.clone()] == p.before[number.clone()] || found[number.clone()] == new;
        if !known || found.iter().zip(p.before).enumerate().any(|(i, (a, b))| a != b && !number.contains(&i)) { continue; }
        let value = if on(p.cheat) { new } else { [p.before[p.number], p.before[p.number + 1]] };
        found[number].copy_from_slice(&value);
    }
}

/// Gauges of the party and of its aeons, in battle.
fn fighters(ram: &mut [u8], on: &dyn Fn(Cheat) -> bool) {
    const BATTLE: usize = 0x0031_7300;
    const FIGHTERS: usize = 0x0066_2570;
    const SIZE: usize = 0xc50;
    let base = word(ram, FIGHTERS) & 0x1ff_ffff;
    if ram.get(BATTLE).is_none_or(|&b| b == 0) || base == 0 { return; }
    for f in (0..18).map(|i| base + SIZE * i) {
        if on(Cheat::Overdrive) { if let Some(&full) = ram.get(f + 0x27d) { write(ram, f + 0x27c, &[full]); } }
        if on(Cheat::Magic) { let full = (word(ram, f + 0x258) as u32).to_le_bytes(); write(ram, f + 0x294, &full); }
    }
}

/// The game marks each reward (5, 10, 20, 50, 100, 150 then 200 bolts in a row) as earned, then puts it in a chest by the inn.
fn lightning(ram: &mut [u8]) {
    const VARIABLES: usize = 0x0031_96bc;
    let short = |ram: &[u8], a: usize| ram.get(VARIABLES + a..VARIABLES + a + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    // Bolts avoided since the start of the game.
    if short(ram, 0x212) == 0 { return; }
    let longest = short(ram, 0x214).max(200);
    write(ram, VARIABLES + 0x214, &longest.to_le_bytes());
    for (a, bits) in [(0x208, 0x3f), (0x207, 2)] { if let Some(v) = ram.get_mut(VARIABLES + a) { *v |= bits; } }
}

/// The prizes that the game draws one after the other for Wakka (Attack Reels, Status Reels, Aurochs Reels, then the Jupiter
/// Sigil) are first prizes: the second and third places give the same one.
fn blitzball(ram: &mut [u8]) {
    const VARIABLES: usize = 0x0031_96bc;
    // 1, 3, 5, 7: one of them is offered; even: won, or none yet.
    if !matches!(word(ram, VARIABLES + 0x24c), 1 | 3 | 5 | 7) { return; }
    // League, then tournament: the prizes of the three places.
    for prizes in [VARIABLES + 0x1810, VARIABLES + 0x1816] {
        let Some(first) = ram.get(prizes..prizes + 2).map(|b| [b[0], b[1]]) else { return };
        if matches!(u16::from_le_bytes(first), 24 | 287..=289) { write(ram, prizes + 2, &first); write(ram, prizes + 4, &first); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_numbers_change_and_come_back() {
        let mut ram = vec![0u8; 0x0200_0000];
        let (script, code) = (0x0100_0000usize, 0x40usize);
        write(&mut ram, 0x0058_d498, &(script as u32).to_le_bytes());
        write(&mut ram, script + 0x30, &(code as u32).to_le_bytes());
        for event in [241u16, 223, 347] {
            write(&mut ram, 0x0031_94d0, &event.to_le_bytes());
            for p in PATCHES.iter().filter(|p| p.event == event) { write(&mut ram, script + code + p.at, p.before); }
            let original = ram.clone();
            apply_cheats(&mut ram, &|k| matches!(k, Cheat::Butterflies | Cheat::Race | Cheat::Blitzball));
            for p in PATCHES.iter().filter(|p| p.event == event) { assert_eq!(ram[script + code + p.at + p.number..][..2], p.value.to_le_bytes()); }
            assert_eq!(ram.iter().zip(&original).filter(|(a, b)| a != b).count(), if event == 347 { 4 } else { PATCHES.iter().filter(|p| p.event == event).count() });
            apply_cheats(&mut ram, &|_| false);
            assert!(ram == original);
        }
    }

    #[test]
    fn sigils_one_at_a_time() {
        let mut ram = vec![0u8; 0x0080_0000];
        SIGILS_TO_GIVE.store(1 << 3, Relaxed);
        sigils(&mut ram);
        assert_eq!(SIGILS_OWNED.load(Relaxed), 1 << 3);
        // Jupiter: key item 43, and nothing else.
        assert_eq!(ram.iter().map(|b| b.count_ones()).sum::<u32>(), 1);
        assert_eq!(ram[0x0031_d95c + 5], 1 << 3);
        let before = ram.clone();
        sigils(&mut ram);
        assert!(ram == before);
    }

    #[test]
    fn one_bolt_is_enough() {
        let mut ram = vec![0u8; 0x0080_0000];
        write(&mut ram, 0x0031_94d0, &162u16.to_le_bytes());
        let on = |k| k == Cheat::Lightning;
        apply_cheats(&mut ram, &on);
        assert_eq!(ram[0x0031_96bc + 0x208], 0);
        ram[0x0031_96bc + 0x212] = 1;
        apply_cheats(&mut ram, &on);
        assert_eq!((ram[0x0031_96bc + 0x208], ram[0x0031_96bc + 0x207], ram[0x0031_96bc + 0x214]), (0x3f, 2, 200));
    }

    #[test]
    fn prizes_of_wakka() {
        let mut ram = vec![0u8; 0x0080_0000];
        let on = |k| k == Cheat::Blitzball;
        write(&mut ram, 0x0031_96bc + 0x1816, &[287u16, 5, 6].map(u16::to_le_bytes).concat());
        write(&mut ram, 0x0031_96bc + 0x1810, &[7u16, 8, 9].map(u16::to_le_bytes).concat());
        let before = ram.clone();
        apply_cheats(&mut ram, &on);
        assert!(ram == before, "nothing is offered yet");
        ram[0x0031_96bc + 0x24c] = 1;
        apply_cheats(&mut ram, &on);
        assert_eq!(ram[0x0031_96bc + 0x1810..][..12], [7u16, 8, 9, 287, 287, 287].map(u16::to_le_bytes).concat());
    }

    #[test]
    fn multipliers() {
        // Party on enemy, enemy on party, then two fighters of the same side.
        assert_eq!(scale(100, false, true, [300, 200, 150, 600]), 50);
        assert_eq!(scale(100, true, false, [300, 200, 150, 600]), 75);
        assert_eq!(scale(100, true, true, [300, 200, 150, 600]), 100);
        assert_eq!(scale(100, false, false, [300, 200, 150, 600]), 100);
        assert_eq!(scale(1, true, false, [100, 1000, 100, 100]), 1);
        assert!(scaled(1) && !scaled(8) && monster(20) && !monster(17));
    }
}
