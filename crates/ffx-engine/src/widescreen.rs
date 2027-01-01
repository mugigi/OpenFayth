//! 16:9 interface: the game composes it for a 512-wide screen; here its blocks join the edges of the wide image,
//! with their original margin and without stretching the texts or frames.
use crate::interface::{ElementInterface, WHITE, SCREEN_LOGICAL};

/// What the screen shows behind the interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Framing {
    /// Interface left in the centre (painted backgrounds).
    #[default]
    Center,
    /// 3D scene: each block near an edge follows it.
    Game,
    /// Main menu: content in the centre, background and bars extended to the edges.
    Menu,
    /// Sphere grid: panels and top bar towards the edges, square names on the board.
    SphereGrid,
}

/// Movement of the four corners and of the cut of a quad: left, right.
pub type Gap = [f32; 2];

const WIDTH: f32 = SCREEN_LOGICAL[0];
/// A block less than this distance from an edge follows it.
const NEAR: f32 = 48.0;
/// Battle, bottom right: the names stand apart from their HP when no coloured band links them. Top of that area, widest gap.
const TEAM_TOP: f32 = 330.0;
const TEAM_GAP: f32 = 40.0;
/// The band of the character whose turn it is starts here; on the third line it touches the bottom rule of the commands.
const BAND_START: f32 = 200.0;
/// Narrowest piece of the band (its faded start); letters are smaller.
const BAND_WIDTH: f32 = 20.0;
const COMMANDS_END: f32 = 215.0;
/// The turn order is a long run of pieces right of this, drawn after the party's HP and before the command windows.
const ORDER_COLUMN: f32 = 420.0;
const ORDER_PIECES: usize = 12;
/// Quads closer than this: same block.
const JOINED: f32 = 6.0;
/// A small isolated element (cursor, damage digits) designates a point of the scene: it does not move.
const GRAND: f32 = 72.0;
/// Bottom of the battle help bar, and length from which a quad is a background and not a letter.
const TOP_BAR: f32 = 40.0;
const LONG: f32 = 60.0;
/// Sphere grid: width of a letter, of a bar background, and the part of one end of the bar that does not stretch.
const LETTER: f32 = 14.0;
const BAR_SPHERE_GRID: f32 = 440.0;
const TIP_SPHERE_GRID: f32 = 16.0;
/// Maximum width of the end cap of a menu bar.
const TIP: f32 = 16.0;

fn box_value(e: &ElementInterface) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for [x, y] in e.corners {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

/// The turn order, as a range of pieces in drawing order.
fn turn_order(boxes: &[[f32; 4]]) -> Option<std::ops::Range<usize>> {
    let mut start = 0;
    for run in boxes.chunk_by(|a, b| (a[0] >= ORDER_COLUMN) == (b[0] >= ORDER_COLUMN)) {
        if run.len() >= ORDER_PIECES && run[0][0] >= ORDER_COLUMN && run.iter().any(|b| b[3] > TOP_BAR && b[3] < TEAM_TOP) { return Some(start..start + run.len()); }
        start += run.len();
    }
    None
}

/// Offsets to apply to each quad; `margin`: width added on each side.
pub fn gaps_value(file: &[ElementInterface], framing: Framing, margin: f32) -> Vec<Gap> {
    let mut r = vec![[0.0; 2]; file.len()];
    if margin <= 0.0 || framing == Framing::Center { return r; }
    if file.iter().any(|e| e.fixed) {
        // A line being written changes width: it must neither move nor drag its neighbours.
        let free_value: Vec<usize> = (0..file.len()).filter(|&i| !file[i].fixed).collect();
        let rest: Vec<ElementInterface> = free_value.iter().map(|&i| file[i]).collect();
        for (i, e) in free_value.into_iter().zip(gaps_value(&rest, framing, margin)) { r[i] = e; }
        return r;
    }
    let boxes: Vec<[f32; 4]> = file.iter().map(box_value).collect();
    if framing == Framing::Menu {
        for (e, b) in r.iter_mut().zip(&boxes) {
            // Background in full-height slices: widened in one piece, the gradient stays continuous.
            if b[1] <= 1.0 && b[3] >= SCREEN_LOGICAL[1] - 1.0 {
                let k = 2.0 * margin / WIDTH;
                *e = [(b[0] - WIDTH / 2.0) * k, (b[2] - WIDTH / 2.0) * k];
                continue;
            }
            // End cap (narrow) or bar (long); the square glow of a cursor against the edge is neither one nor the other.
            let l = b[2] - b[0];
            let tip = |gap: f32| l >= LONG || (l <= TIP && gap.abs() <= 0.5);
            if b[0] <= 0.5 && tip(b[0]) { e[0] = -margin; }
            if b[2] >= WIDTH - 0.5 && tip(b[2] - WIDTH) { e[1] = margin; }
        }
        return r;
    }
    // Blocks: touching quads. The full-screen veils would link everything: apart.
    let veil = |b: &[f32; 4]| b[2] - b[0] >= WIDTH - 1.0 && b[3] - b[1] >= 200.0;
    let mut chef: Vec<usize> = (0..file.len()).collect();
    fn root_value(chef: &mut [usize], mut i: usize) -> usize {
        while chef[i] != i { chef[i] = chef[chef[i]]; i = chef[i]; }
        i
    }
    // Battle help bar, at the top: it touches the frame of the turn order but extends, itself, from edge to edge.
    let top_value = |b: &[f32; 4]| b[3] <= TOP_BAR;
    let (g, d) = boxes.iter().filter(|b| top_value(b)).fold((f32::MAX, f32::MIN), |(g, d), b| (g.min(b[0]), d.max(b[2])));
    let bar = g <= 1.0 && d >= WIDTH - 1.0;
    if bar {
        for (e, b) in r.iter_mut().zip(&boxes).filter(|(_, b)| top_value(b)) {
            // Backgrounds and rules: each end follows its side. Letters and labels: on the left.
            *e = if b[2] - b[0] >= LONG { [b[0], b[2]].map(|x| if x < WIDTH / 2.0 { -margin } else { margin }) } else { [-margin; 2] };
        }
    }
    // Sphere grid: panel backgrounds; a square name (small letters outside a panel) follows the board.
    let sphere_grid_value = framing == Framing::SphereGrid;
    let backgrounds: Vec<[f32; 4]> = file.iter().zip(&boxes).filter(|(e, b)| sphere_grid_value && e.atlas == WHITE && !veil(b)).map(|(_, b)| *b).collect();
    let name_value = |b: &[f32; 4]| sphere_grid_value && b[2] - b[0] < LETTER && b[3] - b[1] <= 20.0
        && !backgrounds.iter().any(|f| b[0] >= f[0] - 2.0 && b[1] >= f[1] - 2.0 && b[2] <= f[2] + 2.0 && b[3] <= f[3] + 2.0);
    let frame_value = backgrounds.iter().any(|f| top_value(f) && f[2] - f[0] >= BAR_SPHERE_GRID);
    if frame_value {
        // Tiled bar: both ends slide, the middle tiles share the added width.
        let k = 2.0 * margin / (WIDTH - 2.0 * TIP_SPHERE_GRID);
        let slide = |x: f32| ((x - WIDTH / 2.0 - 2.0) * k).clamp(-margin, margin);
        for (e, b) in r.iter_mut().zip(&boxes).filter(|(_, b)| top_value(b) && !name_value(b)) {
            let edge = b[3] <= 0.5 || b[1] >= 19.5 || b[2] >= WIDTH || b[2] - b[0] >= BAR_SPHERE_GRID;
            *e = if edge { [slide(b[0]), slide(b[2])] } else { [-margin; 2] };
        }
    }
    // Image veil (memories): from edge to edge. Plain veils are stretched by `Interface::prepare_framed`.
    for (e, _) in r.iter_mut().zip(file.iter().zip(&boxes)).filter(|(_, (q, b))| q.atlas != WHITE && veil(b)) { *e = [-margin, margin]; }
    let mut order: Vec<usize> = (0..file.len()).filter(|&i| !veil(&boxes[i]) && !((bar || frame_value) && top_value(&boxes[i])) && !name_value(&boxes[i])).collect();
    order.sort_by(|&a, &b| boxes[a][1].total_cmp(&boxes[b][1]));
    // Battle: the band belongs to the HP on the right, never to the commands on the left.
    let band = |b: &[f32; 4]| b[1] >= TEAM_TOP && b[0] >= BAND_START && b[2] - b[0] >= BAND_WIDTH;
    let commands = |b: &[f32; 4]| b[0] < BAND_START && b[2] <= COMMANDS_END;
    let apart = |a: &[f32; 4], b: &[f32; 4]| framing == Framing::Game && (band(a) && commands(b) || band(b) && commands(a));
    for (n, &i) in order.iter().enumerate() {
        let a = boxes[i];
        for &j in &order[n + 1..] {
            let b = boxes[j];
            if b[1] > a[3] + JOINED { break; }
            if b[0] <= a[2] + JOINED && a[0] <= b[2] + JOINED && !apart(&a, &b) {
                let (x, y) = (root_value(&mut chef, i), root_value(&mut chef, j));
                chef[x] = y;
            }
        }
    }
    let mut blocks: std::collections::HashMap<usize, [f32; 4]> = Default::default();
    let anchors: std::collections::HashSet<usize> = order.iter().filter(|&&i| file[i].atlas == WHITE).map(|&i| root_value(&mut chef, i)).collect();
    for &i in &order {
        let (k, b) = (root_value(&mut chef, i), boxes[i]);
        blocks.entry(k).and_modify(|t| *t = [t[0].min(b[0]), t[1].min(b[1]), t[2].max(b[2]), t[3].max(b[3])]).or_insert(b);
    }
    for &i in &order {
        if sphere_grid_value && !anchors.contains(&root_value(&mut chef, i)) { continue; }
        let [x0, y0, x1, y1] = blocks[&root_value(&mut chef, i)];
        let (left_value, right_value) = (x0 <= 1.0, x1 >= WIDTH - 1.0);
        let grand = x1 - x0 >= GRAND || y1 - y0 >= GRAND;
        let center = (x0 + x1) / 2.0;
        r[i] = if left_value && right_value {
            // Bar from edge to edge: its text follows the left edge, its end extends.
            [-margin, if boxes[i][2] >= WIDTH - 1.0 { margin } else { -margin }]
        } else if left_value || (grand && x0 < NEAR && center < WIDTH / 2.0 - 24.0) {
            [-margin; 2]
        } else if right_value || (grand && WIDTH - x1 < NEAR && center > WIDTH / 2.0 + 24.0) {
            [margin; 2]
        } else {
            [0.0; 2]
        };
    }
    // A command window can reach under the party's HP (items, special abilities): the block they then form goes from edge to
    // edge and would drag the HP and the turn order to the left. Both keep to the right: the turn order, and what was drawn
    // before it in the party's corner. The window, drawn after, is not concerned.
    if let (Framing::Game, Some(turns)) = (framing, turn_order(&boxes)) {
        for (i, b) in boxes.iter().enumerate().take(turns.end) {
            if turns.contains(&i) || b[1] >= TEAM_TOP && b[0] >= BAND_START { r[i] = [margin; 2]; }
        }
    }
    if framing == Framing::Game {
        // Names of the party: with the HP on their right.
        let team: Vec<[f32; 4]> = order.iter().filter(|&&i| r[i] == [margin; 2] && boxes[i][1] >= TEAM_TOP).map(|&i| boxes[i]).collect();
        for &i in &order {
            let block = blocks[&root_value(&mut chef, i)];
            let beside = |t: &[f32; 4]| (0.0..=TEAM_GAP).contains(&(t[0] - block[2])) && t[1] < block[3] && block[1] < t[3];
            if r[i] == [0.0; 2] && block[1] >= TEAM_TOP && block[0] >= WIDTH / 2.0 && team.iter().any(beside) { r[i] = [margin; 2]; }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    fn q(x0: f32, y0: f32, x1: f32, y1: f32) -> ElementInterface { ElementInterface::flat_area([x0, y0, x1, y1], [[128; 4]; 4]) }

    #[test]
    fn message_fixed_window() {
        // Start of a subtitle line near the left edge, beside the battle commands.
        let mut f = [q(30.0, 340.0, 120.0, 352.0), q(0.0, 330.0, 130.0, 400.0)];
        assert_eq!(gaps_value(&f, Framing::Game, 86.0), [[-86.0; 2]; 2]);
        f[0].fixed = true;
        assert_eq!(gaps_value(&f, Framing::Game, 86.0), [[0.0; 2], [-86.0; 2]]);
    }

    #[test]
    fn battle_blocks() {
        // Commands (two quads), turn order, damage, veil, help bar and its text.
        let f = [q(0.0, 330.0, 130.0, 400.0), q(20.0, 340.0, 60.0, 352.0), q(440.0, 40.0, 496.0, 180.0), q(30.0, 200.0, 50.0, 212.0), q(0.0, 0.0, 512.0, 416.0), q(0.0, 0.0, 512.0, 24.0), q(30.0, 8.0, 100.0, 20.0)];
        assert_eq!(gaps_value(&f, Framing::Game, 86.0), [[-86.0; 2], [-86.0; 2], [86.0; 2], [0.0; 2], [0.0; 2], [-86.0, 86.0], [-86.0; 2]]);
        assert_eq!(gaps_value(&f, Framing::Center, 86.0), [[0.0; 2]; 7]);
    }

    #[test]
    fn names_stay_with_their_hp() {
        // Two names, their HP, and damage over an enemy at the same height.
        let f = [q(270.0, 352.0, 300.0, 364.0), q(276.0, 374.0, 306.0, 386.0), q(330.0, 350.0, 490.0, 366.0), q(330.0, 368.0, 490.0, 390.0), q(150.0, 360.0, 170.0, 372.0)];
        assert_eq!(gaps_value(&f, Framing::Game, 86.0), [[86.0; 2], [86.0; 2], [86.0; 2], [86.0; 2], [0.0; 2]]);
    }

    #[test]
    fn third_character_band() {
        // Commands and their bottom rule; band of the third character, its HP, turn order linked to them.
        let f = [q(0.0, 330.0, 150.0, 401.0), q(0.0, 407.0, 168.0, 408.0), q(168.0, 407.0, 208.0, 408.0), q(206.0, 390.0, 256.0, 391.0), q(206.0, 409.0, 256.0, 410.0),
            q(206.0, 390.0, 230.0, 409.0), q(230.0, 390.0, 512.0, 409.0), q(334.0, 391.0, 491.0, 407.0), q(438.0, 43.0, 512.0, 397.0)];
        let e = gaps_value(&f, Framing::Game, 86.0);
        assert_eq!(e[..3], [[-86.0; 2]; 3]);
        assert_eq!(e[3..], [[86.0; 2]; 6]);
    }

    #[test]
    fn submenu_window_moves_alone() {
        // In drawing order: band and HP of the party, turn order, then a submenu window reaching under them.
        let mut f = vec![q(206.0, 346.0, 230.0, 365.0), q(230.0, 346.0, 512.0, 365.0), q(285.0, 348.0, 292.0, 362.0)];
        for n in 0..ORDER_PIECES { let y = 40.0 + 22.0 * n as f32; f.push(q(466.0, y, 498.0, y + 24.0)); }
        let party = f.len();
        f.extend([q(0.0, 339.0, 397.0, 401.0), q(285.0, 348.0, 292.0, 362.0)]);
        let e = gaps_value(&f, Framing::Game, 86.0);
        assert!(e[..party].iter().all(|g| *g == [86.0; 2]), "{e:?}");
        assert_eq!(e[party..], [[-86.0; 2]; 2]);
    }

    #[test]
    fn sphere_grid_bar() {
        // Background, ends, two neighbouring tiles, help letter, left panel, square name.
        let f = [q(15.0, -7.0, 502.0, 28.0), q(2.0, 20.0, 18.0, 40.0), q(498.0, 20.0, 514.0, 40.0), q(18.0, 20.0, 34.0, 40.0), q(34.0, 20.0, 50.0, 40.0),
            q(40.0, 4.0, 47.0, 22.0), q(0.0, 51.0, 147.0, 88.0), q(500.0, 200.0, 509.0, 218.0)];
        let e = gaps_value(&f, Framing::SphereGrid, 86.0);
        assert_eq!([e[1], e[2]], [[-86.0; 2], [86.0; 2]]);
        assert_eq!(e[3][1], e[4][0]);
        assert_eq!([e[5], e[6], e[7]], [[-86.0; 2], [-86.0; 2], [0.0; 2]]);
        assert!(e[0][0] == -86.0 && e[0][1] == 86.0);
    }

    #[test]
    fn menu_background_continuous() {
        let f = [q(0.0, 0.0, 256.0, 416.0), q(256.0, 0.0, 512.0, 416.0), q(0.0, 40.0, 300.0, 70.0), q(20.0, 45.0, 90.0, 60.0), q(0.0, 45.0, 40.0, 85.0)];
        assert_eq!(gaps_value(&f, Framing::Menu, 86.0), [[-86.0, 0.0], [0.0, 86.0], [-86.0, 0.0], [0.0; 2], [0.0; 2]]);
    }
}
