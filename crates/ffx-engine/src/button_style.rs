//! Which controller the button pictures show (player option). Pictures only: what the buttons do does not change.
//! The buttons keep their places: the bottom one is Cross on PlayStation, A on Xbox, B on Switch.
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style { PlayStation, Xbox, SwitchWhite, SwitchDark }
pub const ALL: [Style; 4] = [Style::PlayStation, Style::Xbox, Style::SwitchWhite, Style::SwitchDark];

static CHOICE: AtomicUsize = AtomicUsize::new(0);
pub fn rule(n: usize) { CHOICE.store(n.min(ALL.len() - 1), Ordering::Relaxed) }
pub fn style() -> Style { ALL[CHOICE.load(Ordering::Relaxed)] }

/// Places of the face buttons, in the order of the icon sheet.
#[derive(Clone, Copy)]
pub enum Place { Top, Bottom, Right, Left }

impl Style {
    /// Letter of a face button; none on PlayStation, which has symbols.
    pub fn letter(self, place: Place) -> &'static str {
        let (xbox, switch) = match place { Place::Top => ("Y", "X"), Place::Bottom => ("A", "B"), Place::Right => ("B", "A"), Place::Left => ("X", "Y") };
        match self { Style::PlayStation => "", Style::Xbox => xbox, _ => switch }
    }
    /// L1, L2, R1, R2.
    pub fn shoulders(self) -> [&'static str; 4] {
        match self { Style::PlayStation => ["L1", "L2", "R1", "R2"], Style::Xbox => ["LB", "LT", "RB", "RT"], _ => ["L", "ZL", "R", "ZR"] }
    }
    /// Fill of a button and colour of its rim.
    pub fn plate(self) -> ([u8; 3], [u8; 3]) {
        match self { Style::SwitchWhite => ([246, 247, 250], [34, 40, 56]), Style::SwitchDark => ([34, 40, 56], [246, 247, 250]), _ => ([38, 44, 60], [128, 142, 172]) }
    }
    /// Colour of what is written on it.
    pub fn ink(self, place: Option<Place>) -> [u8; 3] {
        match (self, place) {
            (Style::Xbox, Some(Place::Top)) => [250, 204, 64], (Style::Xbox, Some(Place::Bottom)) => [110, 208, 96],
            (Style::Xbox, Some(Place::Right)) => [255, 104, 96], (Style::Xbox, Some(Place::Left)) => [104, 168, 255],
            (Style::SwitchWhite, _) => [34, 40, 56], _ => [246, 247, 250],
        }
    }
}
