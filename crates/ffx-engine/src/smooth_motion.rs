//! Intermediate images: the STATES of two game images are blended, then the scene is redrawn. Calculation only, without GPU.
//! `a` is the displayed image, `b` the next one, `t` in 0..1 the exact instant between the two.

use crate::{ambience::{ObjectState, RenderingState}, effects::{Homogeneous, Sprite}, weather::{Halo, Source}, characters::{position_camera, CharactersState, InstanceState, ShadowState, ProjectedShadow}, Ambience};
use ffx_models::skin::Mat4;
use std::collections::{HashMap, HashSet};

// --- Thresholds (game world units, game pixels; measured in the working notes) ---
/// Camera: movement and rotation between two images beyond which it is a change of shot.
pub const CAMERA_JUMP: f32 = 150.0;
pub const CAMERA_ANGLE: f32 = 25.0 * std::f32::consts::PI / 180.0;
/// Camera: below this, a sudden movement remains a movement.
const CAMERA_JUMP_MIN: f32 = 10.0;
const CAMERA_ANGLE_MIN: f32 = 6.0 * std::f32::consts::PI / 180.0;
/// Actor: movement of a teleport, and below which a sudden movement remains a movement.
pub const ACTOR_JUMP: f32 = 100.0;
const ACTOR_JUMP_MIN: f32 = 20.0;
/// A jump is a speed at least this many times that of the previous interval (RT64).
const REPORT_JUMP: f32 = 10.0;
/// Share of the actors of `b` present in `a` below which it is another scene (Spira).
const PART_PAIRED: f32 = 0.3;
/// Rotation beyond which a frame is not blended.
const ROTATION_MAX: f32 = std::f32::consts::FRAC_PI_2;
/// Sprites: offset of a corner from the average movement, and own movement (camera removed) at most, in pixels.
const SPRITE_GAP: f32 = 10.0;
const SPRITE_MOVEMENT: f32 = 64.0;
/// Scrolling (raw `f98`): jump of a wrap-around.
const SCROLLING_JUMP: f32 = 0.5;

fn between(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn between4<const N: usize>(a: [f32; N], b: [f32; N], t: f32) -> [f32; N] { std::array::from_fn(|i| between(a[i], b[i], t)) }
/// The image closest to the instant.
fn near<T>(a: T, b: T, t: f32) -> T { if t < 0.5 { a } else { b } }
fn bytes_value(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] { std::array::from_fn(|i| between(a[i] as f32, b[i] as f32, t).round() as u8) }

/// Term-by-term blend. For a world -> screen matrix (row vector), each point goes in a straight line to the screen from its
/// place in `a` to its place in `b`: nothing can crush together. This is the blend of the cameras.
pub fn blend_matrix(a: &Mat4, b: &Mat4, t: f32) -> Mat4 { std::array::from_fn(|i| between4(a[i], b[i], t)) }

// ------------------------------------------------------------------ frames

fn norm(v: [f32; 3]) -> f32 { v.iter().map(|x| x * x).sum::<f32>().sqrt() }
fn scalar(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn determinant(m: &[[f32; 3]; 3]) -> f32 {
    scalar(m[0], [m[1][1] * m[2][2] - m[1][2] * m[2][1], m[1][2] * m[2][0] - m[1][0] * m[2][2], m[1][0] * m[2][1] - m[1][1] * m[2][0]])
}

/// (scales of the three axes, possibly mirrored pure rotation); `None`: null or sheared axes.
fn decompose(m: &Mat4) -> Option<([f32; 3], [[f32; 3]; 3], bool)> {
    let mut r: [[f32; 3]; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    let scale_value = r.map(norm);
    if scale_value.iter().any(|&e| !(e > 1e-6)) { return None; }
    for (l, e) in r.iter_mut().zip(scale_value) { *l = l.map(|v| v / e); }
    if scalar(r[0], r[1]).abs() > 0.02 || scalar(r[0], r[2]).abs() > 0.02 || scalar(r[1], r[2]).abs() > 0.02 { return None; }
    let mirror = determinant(&r) < 0.0;
    if mirror { r[2] = r[2].map(|v| -v); }
    Some((scale_value, r, mirror))
}

fn quaternion(m: &[[f32; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, s / 4.0]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [s / 4.0, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, s / 4.0, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, s / 4.0, (m[1][0] - m[0][1]) / s]
    };
    let n = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
    q.map(|v| v / n)
}

fn rotation([x, y, z, w]: [f32; 4]) -> [[f32; 3]; 3] {
    [[1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
     [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
     [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)]]
}

/// Blend of a frame (bone, object): quaternion rotation, scale and translation apart, so as not to flatten a piece
/// that turns quickly. Mirror on one side only: nearest image. More than a quarter turn: rotation not blended.
pub fn blend_frame_of_reference(a: &Mat4, b: &Mat4, t: f32) -> Mat4 {
    if a == b { return *a; }
    let mut m = blend_matrix(a, b, t);
    let (Some((ea, ra, ma)), Some((eb, rb, mb))) = (decompose(a), decompose(b)) else { return m };
    if ma != mb { return *near(a, b, t); }
    let (qa, mut qb) = (quaternion(&ra), quaternion(&rb));
    let mut c: f32 = (0..4).map(|i| qa[i] * qb[i]).sum();
    if c < 0.0 { qb = qb.map(|v| -v); c = -c; }
    let angle = 2.0 * c.min(1.0).acos();
    let q = if angle > ROTATION_MAX { near(qa, qb, t) } else {
        // Normalised linear interpolation: below a quarter turn, the deviation from constant speed is negligible.
        let q = between4(qa, qb, t);
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        q.map(|v| v / n)
    };
    let mut r = rotation(q);
    if ma { r[2] = r[2].map(|v| -v); }
    let e = between4(ea, eb, t);
    for i in 0..3 { for j in 0..3 { m[i][j] = r[i][j] * e[i]; } }
    m
}

// ------------------------------------------------------------------ cuts

fn translation(m: &Mat4) -> [f32; 3] { [m[3][0], m[3][1], m[3][2]] }
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 { norm(std::array::from_fn(|i| a[i] - b[i])) }
fn unit(v: [f32; 3]) -> [f32; 3] { let n = norm(v).max(1e-9); v.map(|x| x / n) }

/// Speeds of the previous interval, to tell a fast but continuous movement from a jump.
#[derive(Default, Clone, Debug)]
pub struct Movement {
    camera: Option<(f32, f32)>,
    actors: HashMap<u32, f32>,
}

fn jump_value(d: f32, before_value: Option<f32>, maximum: f32, minimum: f32) -> bool {
    // A speed never measured does not count; a movement already fast (even beyond the maximum) stays continuous.
    let continuous = before_value.is_some_and(|v| v > minimum && d <= v * 1.5 && d <= maximum * 3.0);
    !continuous && (d > maximum || d > minimum && before_value.is_some_and(|v| d > v.max(minimum / REPORT_JUMP) * REPORT_JUMP))
}

fn pair_up(a: &CharactersState, e: &InstanceState) -> Option<usize> {
    a.instances.iter().position(|x| x.actor == e.actor && x.model == e.model && x.os.len() == e.os.len())
}

/// Analysis of an interval: cut of the whole scene, actors that jump, speeds to keep.
pub struct Analyse { pub cutoff: bool, pub skipped_value: HashSet<u32>, pub movement: Movement }

pub fn analyse(a: &CharactersState, b: &CharactersState, before_value: &Movement) -> Analyse {
    let (pa, pb) = (position_camera(&a.camera), position_camera(&b.camera));
    let (va, vb) = ([0, 1, 2].map(|i| a.camera[i][3]), [0, 1, 2].map(|i| b.camera[i][3]));
    let angle = scalar(unit(va), unit(vb)).clamp(-1.0, 1.0).acos();
    let d = distance(pa, pb);
    // Zoom: horizontal scale of the projection (the screen's x axis, centre removed).
    let focal = |m: &Mat4| { let v = unit([m[0][3], m[1][3], m[2][3]]); let x = [m[0][0], m[1][0], m[2][0]]; let s = scalar(x, v); norm(std::array::from_fn(|i| x[i] - s * v[i])) / norm([m[0][3], m[1][3], m[2][3]]).max(1e-9) };
    let zoom = focal(&b.camera) / focal(&a.camera).max(1e-9);
    let mut cutoff = jump_value(d, before_value.camera.map(|c| c.0), CAMERA_JUMP, CAMERA_JUMP_MIN)
        || jump_value(angle, before_value.camera.map(|c| c.1), CAMERA_ANGLE, CAMERA_ANGLE_MIN)
        || !(0.75..=1.33).contains(&zoom) || !d.is_finite();
    let mut movement = Movement { camera: Some((d, angle)), actors: HashMap::new() };
    let (mut skipped_value, mut pairs_value) = (HashSet::new(), 0);
    for e in &b.instances {
        let Some(k) = pair_up(a, e) else { continue };
        pairs_value += 1;
        let d = distance(translation(&a.instances[k].object), translation(&e.object));
        if jump_value(d, before_value.actors.get(&e.actor).copied(), ACTOR_JUMP, ACTOR_JUMP_MIN) { skipped_value.insert(e.actor); }
        movement.actors.insert(e.actor, d);
    }
    if !b.instances.is_empty() && (pairs_value as f32) < PART_PAIRED * b.instances.len() as f32 { cutoff = true; }
    Analyse { cutoff, skipped_value, movement }
}

// ------------------------------------------------------------------ scene

/// Camera, fog and tint of the scene.
pub fn blend_ambience(a: &Ambience, b: &Ambience, t: f32) -> Ambience {
    Ambience { matrix: blend_matrix(&a.matrix, &b.matrix, t), screen: near(a.screen, b.screen, t), mist_color: between4(a.mist_color, b.mist_color, t),
        mist: between4(a.mist, b.mist, t), tint: [between4(a.tint[0], b.tint[0], t), between4(a.tint[1], b.tint[1], t)],
        reflection: [between4(a.reflection[0], b.reflection[0], t), between4(a.reflection[1], b.reflection[1], t)] }
}

pub fn blend_background(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] { std::array::from_fn(|i| between(a[i] as f32, b[i] as f32, t).round() as u8) }

fn in_lines(m: &[f32; 16]) -> Mat4 { std::array::from_fn(|i| std::array::from_fn(|j| m[4 * i + j])) }

/// Animated objects of the scenery. Visibility and animated textures: those of the closest image.
pub fn blend_rendering(a: &RenderingState, b: &RenderingState, t: f32) -> RenderingState {
    let mut s = near(a, b, t).clone();
    if a.objects.len() != b.objects.len() { return s; }
    s.objects = a.objects.iter().zip(&b.objects).map(|(x, y)| {
        let m = blend_frame_of_reference(&in_lines(&x.matrix), &in_lines(&y.matrix), t);
        ObjectState {
            matrix: std::array::from_fn(|k| m[k / 4][k % 4]),
            scrolling: std::array::from_fn(|k| if (x.scrolling[k] - y.scrolling[k]).abs() > SCROLLING_JUMP { near(x.scrolling[k], y.scrolling[k], t) } else { between(x.scrolling[k], y.scrolling[k], t) }),
        }
    }).collect();
    s
}

// ------------------------------------------------------------------ characters

fn blend_projected_shadow(a: Option<ProjectedShadow>, b: Option<ProjectedShadow>, t: f32) -> Option<ProjectedShadow> {
    match (a, b) {
        (Some(a), Some(b)) => Some(ProjectedShadow { flat_area: blend_matrix(&a.flat_area, &b.flat_area, t), color_value: near(a.color_value, b.color_value, t) }),
        _ => near(a, b, t),
    }
}

fn blend_instance(a: &InstanceState, b: &InstanceState, t: f32) -> InstanceState {
    let n = near(a, b, t);
    let mut s = n.clone();
    // Bones are in the model's frame: a character turning on the spot does not move them.
    s.os = a.os.iter().zip(&b.os).map(|(x, y)| blend_frame_of_reference(x, y, t)).collect();
    s.object = blend_frame_of_reference(&a.object, &b.object, t);
    s.rotation = blend_frame_of_reference(&a.rotation, &b.rotation, t);
    s.directions = blend_matrix(&a.directions, &b.directions, t);
    s.light = std::array::from_fn(|i| between4(a.light[i], b.light[i], t));
    s.alpha = between(a.alpha, b.alpha, t);
    s.reflection = between4(a.reflection, b.reflection, t);
    s.reflection_size = between(a.reflection_size, b.reflection_size, t);
    s.coeff_reflection = between(a.coeff_reflection, b.coeff_reflection, t);
    s.projected_shadow = blend_projected_shadow(a.projected_shadow, b.projected_shadow, t);
    if a.cloth.len() == b.cloth.len() { s.cloth = a.cloth.iter().zip(&b.cloth).map(|(x, y)| between4(*x, *y, t)).collect(); }
    if a.colors.len() == b.colors.len() { s.colors = a.colors.iter().zip(&b.colors).map(|(x, y)| between4(*x, *y, t)).collect(); }
    // A part hidden on one side stays that of the closest image.
    if a.parts_value.len() == b.parts_value.len() { s.parts_value = a.parts_value.iter().zip(&b.parts_value).map(|(&x, &y)| if x > 0.0 && y > 0.0 { between(x, y, t) } else { near(x, y, t) }).collect(); }
    s
}

/// Round shadows: without identity, matched to the nearest (and vice versa).
fn blend_shadows(a: &[ShadowState], b: &[ShadowState], t: f32) -> Vec<ShadowState> {
    let plus_near = |list_value: &[ShadowState], p: [f32; 3]| (0..list_value.len()).min_by(|&i, &j| distance(list_value[i].base, p).total_cmp(&distance(list_value[j].base, p)));
    let (n, other_value) = if t < 0.5 { (a, b) } else { (b, a) };
    n.iter().enumerate().map(|(i, o)| {
        let pair = plus_near(other_value, o.base).filter(|&j| plus_near(n, other_value[j].base) == Some(i) && distance(other_value[j].base, o.base) < ACTOR_JUMP_MIN);
        let Some(p) = pair.map(|j| &other_value[j]) else { return o.clone() };
        let (x, y) = if t < 0.5 { (o, p) } else { (p, o) };
        ShadowState { base: between4(x.base, y.base, t), normal: between4(x.normal, y.normal, t), radius_value: between(x.radius_value, y.radius_value, t), height_value: between(x.height_value, y.height_value, t), alpha: between(x.alpha, y.alpha, t) }
    }).collect()
}

/// Characters of the closest image, blended pose. The result carries no send nor release: the caller places them.
pub fn blend_characters(a: &CharactersState, b: &CharactersState, t: f32, skipped_value: &HashSet<u32>) -> CharactersState {
    let (n, other_value) = if t < 0.5 { (a, b) } else { (b, a) };
    let instances = n.instances.iter().map(|e| match pair_up(other_value, e) {
        Some(k) if !skipped_value.contains(&e.actor) => { let p = &other_value.instances[k]; if t < 0.5 { blend_instance(e, p, t) } else { blend_instance(p, e, t) } }
        _ => e.clone(),
    }).collect();
    CharactersState { camera: blend_matrix(&a.camera, &b.camera, t), screen: n.screen, planned: Vec::new(), instances, shadows_value: blend_shadows(&a.shadows_value, &b.shadows_value, t), shadows_after: n.shadows_after,
        new_models: Vec::new(), textures_new: Vec::new(), models_freed: Vec::new(), textures_freed: Vec::new(), texture_reflection: None }
}

// ------------------------------------------------------------------ effects (corners already projected to the screen)

/// Inverse of a 4x4 matrix (Gauss-Jordan in double).
fn inverse(m: &Mat4) -> Option<[[f64; 4]; 4]> {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| if j < 4 { m[i][j] as f64 } else { (j - 4 == i) as u8 as f64 }));
    for c in 0..4 {
        let p = (c..4).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-12 { return None; }
        a.swap(c, p);
        let d = a[c][c];
        a[c] = a[c].map(|v| v / d);
        for i in 0..4 { if i != c { let f = a[i][c]; for j in 0..8 { a[i][j] -= f * a[c][j]; } } }
    }
    Some(std::array::from_fn(|i| std::array::from_fn(|j| a[i][j + 4])))
}

/// Passing a screen from one camera to that of another, for a still point of the world.
pub struct Reprojection([[f64; 4]; 4]);
impl Reprojection {
    pub fn new_data(de: &Mat4, to_value: &Mat4) -> Option<Reprojection> {
        let i = inverse(de)?;
        Some(Reprojection(std::array::from_fn(|l| std::array::from_fn(|c| (0..4).map(|k| i[l][k] * to_value[k][c] as f64).sum()))))
    }
    pub fn point(&self, p: Homogeneous) -> Homogeneous { std::array::from_fn(|c| (0..4).map(|k| p[k] as f64 * self.0[k][c]).sum::<f64>() as f32) }
    /// The corners of a perspective drawing follow the camera; a screen drawing (w = 1) does not move.
    fn corners(&self, c: [Homogeneous; 4]) -> [Homogeneous; 4] {
        if c.iter().any(|p| p[3] == 1.0 || p[3] <= 0.0) { return c; }
        let r = c.map(|p| self.point(p));
        if r.iter().any(|p| !(p[3] > 0.0)) { c } else { r }
    }
}

fn screen(p: Homogeneous) -> [f32; 2] { [p[0] / p[3], p[1] / p[3]] }

/// Do the four corners move together, and only slightly once the camera is removed? `tracking`: the corners of `n` seen by the
/// camera of the other image.
fn consistent(n: &[Homogeneous; 4], other_value: &[Homogeneous; 4], tracking: &[Homogeneous; 4]) -> bool {
    if n.iter().chain(other_value).chain(tracking).any(|p| !(p[3] > 0.0)) { return false; }
    let gaps_value: [[f32; 2]; 4] = std::array::from_fn(|i| { let (a, b) = (screen(n[i]), screen(other_value[i])); [b[0] - a[0], b[1] - a[1]] });
    let average = [0, 1].map(|k| gaps_value.iter().map(|e| e[k]).sum::<f32>() / 4.0);
    let clamp_value = SPRITE_GAP.max(average[0].hypot(average[1]) / 2.0);
    let clean: f32 = (0..4).map(|i| { let (a, b) = (screen(tracking[i]), screen(other_value[i])); (b[0] - a[0]).hypot(b[1] - a[1]) }).sum::<f32>() / 4.0;
    gaps_value.iter().all(|e| (e[0] - average[0]).hypot(e[1] - average[1]) <= clamp_value) && clean <= SPRITE_MOVEMENT
}

/// Safe pairs between `n` and `other_value`: same identity, same number of drawings under this identity, taken in order.
fn pairs_value<'a>(n: impl Iterator<Item = &'a Sprite> + Clone, other_value: impl Iterator<Item = &'a Sprite>) -> Vec<Option<usize>> {
    let mut la: HashMap<u64, Vec<usize>> = HashMap::new();
    for (j, s) in other_value.enumerate() { if s.ident != 0 { la.entry(s.ident).or_default().push(j); } }
    let mut here_value: HashMap<u64, usize> = HashMap::new();
    for s in n.clone() { *here_value.entry(s.ident).or_default() += 1; }
    let mut rank: HashMap<u64, usize> = HashMap::new();
    n.map(|s| {
        let k = rank.entry(s.ident).or_default();
        let j = la.get(&s.ident).filter(|v| Some(&v.len()) == here_value.get(&s.ident)).map(|v| v[*k]);
        *k += 1;
        j
    }).collect()
}

/// A drawing of the closest image, placed at instant `t`: between its two positions if it has a safe pair, otherwise
/// carried along by the camera.
fn place(s: &Sprite, pair: Option<&Sprite>, t: f32, follow: Option<&Reprojection>, to_other: Option<&Reprojection>) -> Sprite {
    let mut r = *s;
    let pair = pair.filter(|p| p.blend_value == s.blend_value && consistent(&s.corners, &p.corners, &to_other.map_or(s.corners, |v| v.corners(s.corners))));
    match pair {
        Some(p) => {
            let (a, b) = if t < 0.5 { (s, p) } else { (p, s) };
            r.corners = std::array::from_fn(|i| between4(a.corners[i], b.corners[i], t));
            r.colors = std::array::from_fn(|i| bytes_value(a.colors[i], b.colors[i], t));
        }
        None => if let Some(v) = follow { r.corners = v.corners(s.corners); }
    }
    r
}

/// Cameras of an interval, for the effects.
pub struct Cameras { t: f32, follow: Option<Reprojection>, to_other: Option<Reprojection> }
impl Cameras {
    pub fn new_item(a: &Mat4, b: &Mat4, t: f32) -> Cameras {
        let (n, other_value) = if t < 0.5 { (a, b) } else { (b, a) };
        Cameras { t, follow: Reprojection::new_data(n, &blend_matrix(a, b, t)), to_other: Reprojection::new_data(n, other_value) }
    }

    /// List of the closest image (its drawing order), each drawing placed at the wanted instant.
    pub fn sprites(&self, a: &[Sprite], b: &[Sprite]) -> Vec<Sprite> {
        let (n, other_value) = if self.t < 0.5 { (a, b) } else { (b, a) };
        pairs_value(n.iter(), other_value.iter()).into_iter().zip(n).map(|(j, s)| place(s, j.map(|j| &other_value[j]), self.t, self.follow.as_ref(), self.to_other.as_ref())).collect()
    }

    pub fn halos(&self, a: &[Halo], b: &[Halo]) -> Vec<Halo> {
        let (n, other_value) = if self.t < 0.5 { (a, b) } else { (b, a) };
        pairs_value(n.iter().map(|h| &h.sprite), other_value.iter().map(|h| &h.sprite)).into_iter().zip(n).map(|(j, h)| {
            let p = j.map(|j| &other_value[j]);
            let source = match (h.source, p.and_then(|p| p.source)) {
                (Some(x), Some(y)) => {
                    let (x, y) = if self.t < 0.5 { (x, y) } else { (y, x) };
                    let [sx, sy, sz, l, ha] = between4([x.x, x.y, x.z, x.l, x.h], [y.x, y.y, y.z, y.l, y.h], self.t);
                    Some(Source { x: sx, y: sy, z: sz, l, h: ha })
                }
                _ => h.source,
            };
            Halo { sprite: place(&h.sprite, p.map(|p| &p.sprite), self.t, self.follow.as_ref(), self.to_other.as_ref()), source }
        }).collect()
    }
}

// ------------------------------------------------------------------ clock

/// Game time (in VBL) from the real clock (seconds): follows the arrivals of the game's images smoothly, including
/// when the game slows down.
pub struct Clock { nominal: f64, period: f64, instant: f64, vbl: f64, last_data: f64, pose: bool }

impl Clock {
    pub fn new_data(vbl_per_second: f64) -> Clock { let p = 1.0 / vbl_per_second; Clock { nominal: p, period: p, instant: 0.0, vbl: 0.0, last_data: 0.0, pose: false } }

    /// A game image carrying the number `vbl` arrives at instant `t`.
    pub fn arrival(&mut self, t: f64, vbl: u64) {
        let v = vbl as f64;
        let elapsed_value = v - self.vbl;
        let planned_value = self.instant + elapsed_value * self.period;
        if !self.pose || elapsed_value < 0.0 || (t - planned_value).abs() > 0.15 {
            (self.instant, self.period, self.last_data, self.pose) = (t, self.nominal, f64::MIN, true);
        } else {
            let error_value = t - planned_value;
            self.instant = planned_value + 0.15 * error_value;
            if elapsed_value > 0.0 { self.period = (self.period + 0.03 * error_value / elapsed_value).clamp(0.9 * self.nominal, 6.0 * self.nominal); }
        }
        self.vbl = v;
    }

    /// Game time to show at instant `t`, `lag` VBL behind; never goes back.
    pub fn show_value(&mut self, t: f64, lag: f64) -> f64 {
        self.last_data = self.last_data.max(self.vbl + (t - self.instant) / self.period - lag);
        self.last_data
    }
}

/// Rate requested "without limit": everything the graphics card can do in addition to the game's images.
pub const UNLIMITED: u32 = 1000;

/// Chooses how many intermediate images to draw without ever slowing the game. We start from the game's images alone and go up
/// one step per successful second; a step that is too heavy is abandoned after half a second, then retried less and less
/// often. Nothing is timed on the graphics card: only what has really been shown counts.
pub struct LevelStep { request_value: u32, /** Screen: no point going beyond. */ ceiling: u32, /** 0: game images alone. */ rank: usize, start_data: f64, last_data: f64, done_value: u32, skipped: u32,
    /** Step too heavy, instant of the next attempt, waiting. */ refusal: Option<(usize, f64, f64)>,
    /** The scene has just changed: until then, a lost image is the loading, not the card. */ calm: f64, /** When the step was reached. */ since: f64,
    /** Last hiccup forgiven. */ forgiven: f64 }

const LEVEL_STEPS: [u32; 13] = [0, 30, 60, 90, 120, 144, 165, 200, 250, 330, 500, 700, UNLIMITED];
/// Wait before retrying a step that is too heavy, in seconds: doubled at each failure.
const WAIT: [f64; 2] = [1.0, 64.0];
/// Seconds without judging the card after a change of scene; seconds a step must hold for its past failures to be forgotten.
const CALM: f64 = 1.0;
const HELD: f64 = 10.0;
/// A step held for this long forgives one hiccup (the first picture of a spell), then judges again after a short pause: only a
/// card that keeps falling behind loses the step. In seconds.
const PROVEN: f64 = 3.0;
const PAUSE: f64 = 0.3;

impl LevelStep {
    pub fn new_value(ceiling: u32) -> LevelStep { LevelStep { request_value: 0, ceiling, rank: 0, start_data: 0.0, last_data: f64::MIN, done_value: 0, skipped: 0, refusal: None, calm: f64::MIN, since: 0.0, forgiven: f64::MIN } }

    /// Another rate requested, or another place: the past failures no longer say anything.
    pub fn request_value(&mut self, pace: u32, new_place: bool) {
        if pace != self.request_value { (self.request_value, self.rank) = (pace, 0); } else if !new_place { return; }
        (self.refusal, self.last_data) = (None, f64::MIN);
    }

    fn pace_of(&self, rank: usize) -> u32 { LEVEL_STEPS[rank].min(self.request_value).min(self.ceiling) }

    /// Images per second to aim at; 0: game images alone.
    pub fn pace(&self) -> u32 { self.pace_of(self.rank) }

    /// Scene without intermediate images: the current measurement is worth nothing.
    pub fn interrupt(&mut self) { self.last_data = f64::MIN; }

    /// An image has just been shown at instant `t`. `skipped`: game images lost since the start. True if the step changes.
    pub fn shown_value(&mut self, t: f64, skipped: u32) -> bool {
        // Scene without intermediate images (video, menu, loading): the measurement starts again.
        if t - self.last_data > 0.3 { (self.start_data, self.done_value, self.skipped, self.calm) = (t, 0, skipped, t + CALM); }
        self.last_data = t;
        self.done_value += 1;
        let duration = t - self.start_data;
        if t < self.calm {
            if skipped != self.skipped { (self.start_data, self.done_value, self.skipped) = (t, 1, skipped); }
            return false;
        }
        let lost = skipped != self.skipped;
        let slow = duration >= 0.5 && ((self.done_value - 1) as f64) < 0.9 * duration * self.pace() as f64;
        if self.rank > 0 && (lost || slow) && t - self.since >= PROVEN && t - self.forgiven >= PROVEN {
            (self.start_data, self.done_value, self.skipped, self.forgiven, self.calm) = (t, 1, skipped, t, t + PAUSE);
            return false;
        }
        if self.rank > 0 && (lost || slow) {
            let wait_value = self.refusal.filter(|r| r.0 == self.rank && t - self.since < HELD).map_or(WAIT[0], |r| (r.2 * 2.0).min(WAIT[1]));
            self.refusal = Some((self.rank, t + wait_value, wait_value));
            self.rank -= 1;
        } else if lost || duration >= 1.0 {
            let mount = !lost && self.rank + 1 < LEVEL_STEPS.len() && self.pace_of(self.rank + 1) > self.pace() && self.refusal.is_none_or(|r| self.rank + 1 < r.0 || t >= r.1);
            (self.start_data, self.done_value, self.skipped) = (t, 1, skipped);
            if !mount { return false; }
            self.rank += 1;
        } else { return false; }
        (self.start_data, self.done_value, self.skipped, self.since) = (t, 1, skipped, t);
        true
    }
}

/// Instants of the intermediate images strictly between two game images, at `pace` images per second (tests).
pub fn instants(vbl_a: u64, vbl_b: u64, pace: u32, vbl_per_second: u32) -> Vec<f32> {
    let (c, f) = (pace as u64, vbl_per_second as u64);
    if c == 0 || f == 0 || vbl_b <= vbl_a { return Vec::new(); }
    (vbl_a * c / f + 1..).take_while(|k| k * f < vbl_b * c).map(|k| ((k * f - vbl_a * c) as f64 / ((vbl_b - vbl_a) * c) as f64) as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffx_models::skin::{product, IDENTITY};

    fn turn(angle: f32, x: f32) -> Mat4 {
        let (s, c) = angle.sin_cos();
        let mut m = IDENTITY;
        (m[0][0], m[0][1], m[1][0], m[1][1], m[3][0]) = (c, s, -s, c, x);
        m
    }

    /// Simulated graphics card: `cost` seconds per image, 25 game images per second. Returns (final steps, game images lost, images per second).
    fn simulate(cost: f64, request_value: u32, ceiling: u32, duration: f64) -> (u32, u32, f64) {
        let mut p = LevelStep::new_value(ceiling);
        p.request_value(request_value, false);
        let (mut t, mut game, mut lost_value, mut shown_item) = (0.0f64, 0.0f64, 0u32, 0u32);
        while t < duration {
            let step = match p.pace() { 0 => 0.04, c => 1.0 / c as f64 };
            t = (t + cost).max((t / step).floor() * step + step);
            // The game loses an image when the card is more than two images behind.
            game += 0.04;
            while game + 0.12 < t { game += 0.04; if cost > 0.04 { lost_value += 1; } }
            game = game.min(t);
            shown_item += 1;
            p.shown_value(t, lost_value);
        }
        (p.pace(), lost_value, shown_item as f64 / duration)
    }

    /// A place loads (images lost, nothing in between for half a second): the rate must not fall for seconds.
    #[test]
    fn level_step_after_a_loading() {
        let mut p = LevelStep::new_value(60);
        p.request_value(60, false);
        let (mut t, mut lost, mut low) = (0.0, 0, 0.0);
        while t < 60.0 {
            let step = 1.0 / p.pace().max(25) as f64;
            t += step;
            if (t % 15.0) < step { t += 0.5; lost += 9; p.request_value(60, true); p.interrupt(); }
            if (t % 15.0) > 0.9 && (t % 15.0) < 0.9 + step { lost += 1; }
            p.shown_value(t, lost);
            if t > 10.0 && p.pace() < 60 { low += step; }
        }
        assert!(low < 0.1, "{low} s below the requested rate");
        // One hiccup outside a loading (a spell appears): the rate stays.
        t += 0.12;
        lost += 2;
        p.shown_value(t, lost);
        assert_eq!(p.pace(), 60);
        for _ in 0..240 { t += 1.0 / 60.0; p.shown_value(t, lost); assert_eq!(p.pace(), 60); }
        // The card really falls behind: the step goes within a second, then comes back once it can.
        let late = t;
        while p.pace() == 60 { t += 1.0 / 40.0; p.shown_value(t, lost); }
        assert!(t - late < 1.5, "{} s", t - late);
        let hiccup = t;
        while p.pace() < 60 { t += 1.0 / p.pace().max(25) as f64; p.shown_value(t, lost); }
        assert!(t - hiccup < 2.5, "{} s", t - hiccup);
    }

    #[test]
    fn level_steps() {
        // Fast card: the requested rate; console screen: its ceiling; average card: 30; card just fast enough for the game: 25, without loss.
        assert_eq!(simulate(0.001, 60, 1000, 20.0).0, 60);
        assert_eq!(simulate(0.001, 144, 1000, 20.0).0, 144);
        assert_eq!(simulate(0.002, UNLIMITED, 60, 20.0).0, 60);
        assert!(simulate(0.0025, UNLIMITED, 1000, 20.0).2 > 200.0);
        let (_, _, fps) = simulate(0.024, 60, 60, 60.0);
        assert!((29.0..42.0).contains(&fps), "{fps}");
        let (_, lost_value, fps) = simulate(0.038, 60, 60, 60.0);
        assert!(lost_value == 0 && fps > 24.5, "{lost_value} {fps}");
        // A refused step is retried less and less often; a new place resets everything.
        let mut p = LevelStep::new_value(60);
        p.request_value(60, false);
        let (mut t, mut trials) = (0.0, 0);
        while t < 100.0 { t += 0.04; trials += (p.shown_value(t, 0) && p.pace() == 30) as u32; }
        assert!(p.pace() <= 30 && (5..=8).contains(&trials), "{trials}"); // after 1, 2, 4... 64 s
        assert!(p.refusal.is_some_and(|r| r.2 == WAIT[1]));
        p.request_value(60, true);
        assert!(p.refusal.is_none());
    }

    fn pres(a: &Mat4, b: &Mat4) { for i in 0..4 { for j in 0..4 { assert!((a[i][j] - b[i][j]).abs() < 1e-3, "{a:?}\n{b:?}"); } } }

    /// Camera placed at (x, 0, -500) rotated by `angle` around y, simple projection with screen centre at 2048.
    fn camera(x: f32, angle: f32) -> Mat4 {
        let (s, c) = angle.sin_cos();
        let mut back_off = IDENTITY;
        (back_off[3][0], back_off[3][2]) = (-x, 500.0);
        let mut r = IDENTITY;
        (r[0][0], r[0][2], r[2][0], r[2][2]) = (c, -s, s, c);
        let p: Mat4 = [[400.0, 0.0, 0.0, 0.0], [0.0, 400.0, 0.0, 0.0], [2048.0, 2048.0, 1.0, 1.0], [0.0, 0.0, 100_000.0, 0.0]];
        product(&product(&back_off, &r), &p)
    }

    fn instance(actor: u32, x: f32, angle: f32) -> InstanceState {
        InstanceState { actor, model: 1, textures: vec![], os: vec![turn(angle, x)], object: turn(0.0, x), rotation: IDENTITY, normals: None, parts_value: vec![1.0], cloth: vec![],
            colors: vec![[x; 4]], directions: IDENTITY, light: [[0.0; 4]; 4], alpha: 1.0, depth_value: 0, reject_faces: false, volume: 1.0, additive: 0,
            reflection: [0.0; 3], reflection_size: 0.0, coeff_reflection: 0.0, projected_shadow: None, depth_scale: 1.0 }
    }

    fn characters_value(camera: Mat4, instances: Vec<InstanceState>) -> CharactersState {
        CharactersState { camera, screen: [512.0, 416.0], planned: vec![], new_models: vec![], textures_new: vec![], models_freed: vec![], textures_freed: vec![], instances, texture_reflection: None, shadows_value: vec![], shadows_after: false }
    }

    #[test]
    fn markers_ends_and_rotation() {
        let (a, b) = (turn(0.2, 0.0), turn(1.2, 10.0));
        pres(&blend_frame_of_reference(&a, &b, 0.0), &a);
        pres(&blend_frame_of_reference(&a, &b, 1.0), &b);
        // The rotation stays a rotation: no flattening.
        pres(&blend_frame_of_reference(&a, &b, 0.5), &turn(0.7, 5.0));
        // More than a quarter turn: rotation of the nearest, translation blended.
        pres(&blend_frame_of_reference(&turn(0.0, 0.0), &turn(2.5, 10.0), 0.4), &turn(0.0, 4.0));
        // Mirror on one side only: no blending.
        let mut mirror = a;
        mirror[2][2] = -1.0;
        pres(&blend_frame_of_reference(&a, &mirror, 0.7), &mirror);
        // Scale kept apart.
        let mut grand = turn(1.0, 0.0);
        for l in grand.iter_mut().take(3) { for v in l.iter_mut().take(3) { *v *= 3.0; } }
        assert!((norm([blend_frame_of_reference(&IDENTITY, &grand, 0.5)[0][0], blend_frame_of_reference(&IDENTITY, &grand, 0.5)[0][1], 0.0]) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn camera_points_in_line_right() {
        let (a, b) = (camera(0.0, 0.0), camera(20.0, 0.1));
        let p = |m: &Mat4| { let c: [f32; 4] = std::array::from_fn(|c| 30.0 * m[0][c] + 10.0 * m[1][c] + m[3][c]); screen(c) };
        let (x, y, z) = (p(&a), p(&b), p(&blend_matrix(&a, &b, 0.5)));
        let cross = (y[0] - x[0]) * (z[1] - x[1]) - (y[1] - x[1]) * (z[0] - x[0]);
        assert!(cross.abs() < 1.0, "{x:?} {y:?} {z:?}");
    }

    #[test]
    fn actors_appeared_gone_teleported() {
        let a = characters_value(camera(0.0, 0.0), vec![instance(1, 0.0, 0.0), instance(2, 0.0, 0.0), instance(3, 0.0, 0.0)]);
        let b = characters_value(camera(10.0, 0.0), vec![instance(1, 10.0, 0.4), instance(2, 900.0, 0.0), instance(4, 5.0, 0.0)]);
        let an = analyse(&a, &b, &Movement::default());
        assert!(!an.cutoff && an.skipped_value.contains(&2) && !an.skipped_value.contains(&1));
        let start_data = blend_characters(&a, &b, 0.0, &an.skipped_value);
        assert_eq!(start_data.instances.iter().map(|e| e.actor).collect::<Vec<_>>(), [1, 2, 3]);
        pres(&start_data.instances[0].os[0], &a.instances[0].os[0]);
        pres(&start_data.camera, &a.camera);
        let end_value = blend_characters(&a, &b, 1.0, &an.skipped_value);
        assert_eq!(end_value.instances.iter().map(|e| e.actor).collect::<Vec<_>>(), [1, 2, 4]);
        pres(&end_value.instances[0].os[0], &b.instances[0].os[0]);
        pres(&end_value.camera, &b.camera);
        let middle = blend_characters(&a, &b, 0.4, &an.skipped_value);
        assert!((middle.instances[0].object[3][0] - 4.0).abs() < 1e-3);
        assert_eq!(middle.instances[1].object[3][0], 0.0, "the teleport is not blended");
    }

    #[test]
    fn cutoffs() {
        let a = characters_value(camera(0.0, 0.0), vec![]);
        let before_value = Movement::default();
        assert!(!analyse(&a, &characters_value(camera(20.0, 0.05), vec![]), &before_value).cutoff);
        assert!(analyse(&a, &characters_value(camera(400.0, 0.0), vec![]), &before_value).cutoff);
        assert!(analyse(&a, &characters_value(camera(0.0, 1.0), vec![]), &before_value).cutoff);
        // Camera still then an average jump: cut. The same jump in an already fast movement: continuous.
        let still = analyse(&a, &a_copy(&a), &before_value).movement;
        assert!(analyse(&a, &characters_value(camera(100.0, 0.0), vec![]), &still).cutoff);
        let fast = analyse(&a, &characters_value(camera(90.0, 0.0), vec![]), &before_value).movement;
        assert!(!analyse(&a, &characters_value(camera(100.0, 0.0), vec![]), &fast).cutoff);
        // Less than 30% of common actors: another scene.
        let x = characters_value(camera(0.0, 0.0), (0..4).map(|i| instance(i, 0.0, 0.0)).collect());
        let y = characters_value(camera(0.0, 0.0), (3..7).map(|i| instance(i, 0.0, 0.0)).collect());
        assert!(analyse(&x, &y, &before_value).cutoff);
    }

    fn a_copy(a: &CharactersState) -> CharactersState { blend_characters(a, a, 0.0, &HashSet::new()) }

    #[test]
    fn scrolling_loop_back() {
        let object = |d: f32| RenderingState { scenery_off: false, alpha_before: false, mask_value: 1, objects: vec![ObjectState { matrix: ObjectState::default().matrix, scrolling: [d, 0.1 + d / 10.0] }], h84: vec![0], frames: vec![] };
        let s = blend_rendering(&object(0.95), &object(0.05), 0.4);
        assert_eq!(s.objects[0].scrolling[0], 0.95, "loop: no blending");
        assert!((s.objects[0].scrolling[1] - 0.159).abs() < 1e-4);
        assert_eq!(blend_rendering(&object(0.0), &object(0.2), 1.0).objects[0].scrolling[0], 0.2);
    }

    fn sprite(ident: u64, x: f32) -> Sprite {
        let c = |dx: f32, dy: f32| [2048.0 + x + dx, 2048.0 + dy, 100.0, 1.0];
        Sprite { corners: [c(0.0, 0.0), c(8.0, 0.0), c(0.0, 8.0), c(8.0, 8.0)], uv: [[0.0; 2]; 4], colors: [[128; 4]; 4], repeat: false, tex0: 1, anime: None,
            blend_value: 0x48, emitter_value: 0, without_z: false, write_z: false, ident, mist: Default::default() }
    }

    #[test]
    fn sprites_paired_per_identity() {
        let m = camera(0.0, 0.0);
        let x = |l: &[Sprite]| l.iter().map(|s| s.corners[0][0] - 2048.0).collect::<Vec<_>>();
        // Order changed: the identity decides; without identity: stays in place; gone: stays until the middle.
        let a = [sprite(7, 0.0), sprite(9, 100.0), sprite(0, 50.0), sprite(5, 200.0)];
        let b = [sprite(9, 110.0), sprite(7, 20.0), sprite(0, 80.0)];
        assert_eq!(x(&Cameras::new_item(&m, &m, 0.25).sprites(&a, &b)), [5.0, 102.5, 50.0, 200.0]);
        assert_eq!(x(&Cameras::new_item(&m, &m, 0.75).sprites(&a, &b)), [107.5, 15.0, 80.0]);
        // Too far: particle replaced, no blade through the screen.
        assert_eq!(x(&Cameras::new_item(&m, &m, 0.25).sprites(&[sprite(7, 0.0)], &[sprite(7, 300.0)])), [0.0]);
        // Different number under the same identity: no pair.
        assert_eq!(x(&Cameras::new_item(&m, &m, 0.25).sprites(&[sprite(7, 0.0)], &[sprite(7, 4.0), sprite(7, 8.0)])), [0.0]);
    }

    #[test]
    fn reprojection_suit_la_camera() {
        let (a, b) = (camera(0.0, 0.0), camera(40.0, 0.0));
        let point = |m: &Mat4| -> Homogeneous { std::array::from_fn(|c| 30.0 * m[0][c] + 10.0 * m[1][c] + m[3][c]) };
        let r = Reprojection::new_data(&a, &b).unwrap().point(point(&a));
        for (x, y) in screen(r).into_iter().zip(screen(point(&b))) { assert!((x - y).abs() < 0.1); }
    }

    #[test]
    fn instants_exact() {
        // 25 game images/s at 60 images/s: t is not rounded.
        assert_eq!(instants(0, 2, 60, 50), [(5.0f64 / 12.0) as f32, (10.0f64 / 12.0) as f32]);
        assert_eq!(instants(2, 4, 60, 50), [0.25, (8.0f64 / 12.0) as f32]);
        assert_eq!(instants(0, 2, 200, 50).len(), 7);
        for pace in [60, 90, 120, 144, 165, 200] {
            // Over one second of game, as many images as the rate (game instants included).
            let n: usize = (0..25).map(|i| instants(2 * i, 2 * i + 2, pace, 50).len()).sum();
            assert!((n + 25).abs_diff(pace as usize) <= 25, "{pace} {n}");
        }
    }

    #[test]
    fn clock_suit_game() {
        for speed in [50.0, 25.0, 10.0] {
            let mut h = Clock::new_data(50.0);
            let mut final_lag = 0.0;
            for i in 0..400u64 {
                let t = i as f64 * 2.0 / speed;
                h.arrival(t, 2 * i);
                final_lag = (2 * i) as f64 - h.show_value(t, 2.0);
            }
            assert!((final_lag - 2.0).abs() < 0.5, "{speed} : {final_lag}");
        }
    }
}
