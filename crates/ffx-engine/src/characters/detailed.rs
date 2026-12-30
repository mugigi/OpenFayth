//! Player option: the main characters always wear the detailed model the game keeps for its close-ups.
//!
//! The disc holds both versions of each of them. The detailed file brings the table the game itself uses to play the
//! motions of the simple model on the detailed skeleton (`ChrBoneRemap`): a covered bone takes the matrix of the simple
//! bone, the others follow their parent in their rest position. Only the drawing changes: the game keeps moving the
//! simple model and knows nothing of this.

use super::*;
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, OnceLock};

/// Characters 1 to 8: Tidus, Yuna, Auron, Kimahri, Wakka, Lulu, Rikku, Seymour.
const CHARACTERS: usize = 8;
/// Number on the disc (European numbering) of the detailed file of the first one, and step to the next one.
const FIRST_FILE: u32 = 11_724;
const FILE_STEP: u32 = 5;

// Archive of a model file (CbArcHdr) and its parts.
const ARCHIVE_MODEL: u32 = 0x10;
const ARCHIVE_TEXTURES: u32 = 0x18;
const ARCHIVE_REMAPS: u32 = 0x30;
const ARCHIVE_COUNT_REMAPS: u32 = 0x34;
const ARCHIVE_PARAMETERS: u32 = 0x58; // CbParamData
const PARAMETERS_REFLECTION: u32 = 0x38; // size, coefficient, colour
const MODEL_COUNT_BONES: u32 = 0x0a;
const MODEL_COLORS: u32 = 0x18;
const MODEL_REPOS: u32 = 0x1c; // ChrBoneInit[]
const REPOS_SIZE: u32 = 20;
const NOT_COVERED: u16 = 0xffff;

/// Private memory in which a file is laid like the game does: the readers of this module's parent then apply unchanged.
const FILE_ADDRESS: u32 = 0x10_0000;
const LINKS_ADDRESS: u32 = 0x1000;
const PALETTES_ADDRESS: u32 = 0x4000;
const IMAGES_ADDRESS: u32 = 0xa000;


/// Auron has two busts, and the game shows one or the other: arm resting in the coat, or out of its sleeve in battle.
/// The detailed model only has the first: in battle, the simple bust replaces that piece of it.
/// (character, simple part that the detailed model also has, simple part that replaces it).
const BUSTS: [(u16, usize, usize); 1] = [(3, 2, 1)];

/// What moves a bone.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drive {
    /// Matrix of this bone of the simple model.
    Simple(u16),
    /// Rest position under the parent (fingers: see `fingers`).
    Parent,
}

struct Bone { parent: u16, drive: Drive, /** Rest position relative to the parent. */ local: Mat4 }

/// How a finger of the detailed hand turns against its hand.
enum Finger {
    /// Like a finger of the simple hand (hand, finger).
    Follows(u16, u16),
    /// Always closed, like simple hands whose fingers do not move: they were modelled around the weapon.
    Closed(Mat4),
}
/// Bend of the joints from the palm, in degrees, added up along the finger; the thumb bends less.
const CLOSED_FINGER: [f32; 3] = [55.0, 125.0, 165.0];
const CLOSED_THUMB: [f32; 3] = [10.0, 35.0, 60.0];

/// A simulated vertex of the detailed cloth stays at the same place against a triangle of the simple cloth, which the game moves.
struct Follower { part: u8, triangle: [u16; 3], weights: [f32; 3], /** From that point of the triangle, in its frame. */ offset: [f32; 3] }
/// Vertex of the simple model that a triangle uses.
struct Guide { part: u8, simulated: Option<u16>, skin: Vec<Influence> }
struct Cloth { followers: Vec<Follower>, guides: Vec<Guide> }

struct Detailed {
    plan: Arc<PlanModel>,
    bones: Vec<Bone>,
    /// Bones, parents first.
    order: Vec<u16>,
    simple_bones: usize,
    simple_rest: OnceLock<Vec<Mat4>>,
    textures: Vec<TextureRaw>,
    additive: u32,
    base_colors: Vec<[f32; 3]>,
    /// Reflection: colour, size, coefficient.
    reflection: ([f32; 3], f32, f32),
    cloth: OnceLock<Cloth>,
    rest: Vec<Mat4>,
    /// Without the bust, and the clothes of what remains.
    without_bust: OnceLock<(Arc<PlanModel>, Cloth)>,
}

static WANTED: AtomicBool = AtomicBool::new(false);
static MODELS: OnceLock<Vec<Option<Detailed>>> = OnceLock::new();

/// Turns the option on or off. The first time, the models are read in the background: the simple ones stay until then.
pub fn set(on: bool, disc: &str) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    WANTED.store(on, Relaxed);
    if !on || STARTED.swap(true, Relaxed) { return; }
    let disc = disc.to_string();
    let _ = std::thread::Builder::new().name("detailed models".into()).spawn(move || {
        let path = std::path::Path::new(&disc);
        // Once opened for the game, every European disc has the same numbers: the English one is renumbered (`language_pack`).
        let models = match ffx_assets::iso::Iso::open_data(path) {
            Ok(mut iso) => (0..CHARACTERS).map(|k| {
                let read = iso.read_data(FIRST_FILE + FILE_STEP * k as u32).map_err(|e| e.to_string());
                let read = read.and_then(|d| Detailed::new(&d, k as u16 + 1).ok_or_else(|| "unexpected contents".to_string()));
                read.map_err(|e| eprintln!("ENGINE detailed model {} left out: {e}", k + 1)).ok()
            }).collect(),
            Err(e) => { eprintln!("ENGINE detailed models left out: {e}"); Vec::new() }
        };
        let _ = MODELS.set(models);
    });
}

fn multiply3(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = product(a, b);
    m[3] = [0.0, 0.0, 0.0, 1.0];
    m
}

/// Rotation without the scale.
fn turn(m: &Mat4) -> Mat4 {
    let mut r = IDENTITY;
    for i in 0..3 {
        let n = (m[i][0] * m[i][0] + m[i][1] * m[i][1] + m[i][2] * m[i][2]).sqrt().max(1e-9);
        for j in 0..3 { r[i][j] = m[i][j] / n; }
    }
    r
}

/// Rest matrix of a bone relative to its parent (`Ch_InitBone`: angles in 1/100 degree, X then Y then Z).
fn rest_matrix(ram: &[u8], a: u32) -> Mat4 {
    let v = |k: u32| u16_(ram, a + 2 * k) as i16 as f32;
    let [(sx, cx), (sy, cy), (sz, cz)] = [1, 2, 3].map(|k| (v(k) / 100.0).to_radians().sin_cos());
    let x = [[1.0, 0.0, 0.0, 0.0], [0.0, cx, sx, 0.0], [0.0, -sx, cx, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let y = [[cy, 0.0, -sy, 0.0], [0.0, 1.0, 0.0, 0.0], [sy, 0.0, cy, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let z = [[cz, sz, 0.0, 0.0], [-sz, cz, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut m = product(&product(&x, &y), &z);
    m[3] = [v(4), v(5), v(6), 1.0];
    m
}

/// Rest skeleton of a model header: (parent, relative, in the model) of each bone, and the bones with parents first.
fn skeleton(ram: &[u8], m: u32) -> (Vec<(u16, Mat4)>, Vec<Mat4>, Vec<u16>) {
    let table = target_model(m, u32_(ram, m + MODEL_REPOS));
    let count = u16_(ram, m + MODEL_COUNT_BONES).min(1024);
    let bones: Vec<(u16, Mat4)> = (0..count).map(|b| { let a = table + b as u32 * REPOS_SIZE; (u16_(ram, a), rest_matrix(ram, a)) }).collect();
    let mut order: Vec<u16> = Vec::with_capacity(count as usize);
    let mut placed = vec![false; count as usize];
    while order.len() < count as usize {
        let before = order.len();
        for b in 0..count {
            let parent = bones[b as usize].0;
            if !placed[b as usize] && (parent >= count || parent == b || placed[parent as usize]) { placed[b as usize] = true; order.push(b); }
        }
        if order.len() == before { break; } // loop: the rest stays at the origin
    }
    let mut world = vec![IDENTITY; count as usize];
    for &b in &order {
        let (parent, local) = &bones[b as usize];
        world[b as usize] = if *parent < count && *parent != b { product(local, &world[*parent as usize]) } else { *local };
    }
    (bones, world, order)
}

type Influence = ffx_models::skin::Influence;

/// Position, in the frame of its part, of a vertex under its skin alone.
fn skinned(model: &Model, skin: &[Influence], bone: &dyn Fn(u16) -> Mat4) -> [f32; 3] {
    let mut p = [0f32; 3];
    for i in skin {
        let g = &model.groups_position[i.group as usize];
        let m = product(&bone(g.os), &inverse_rigid(&bone(g.os_ref)));
        for k in 0..3 { p[k] += i.weight * (i.local[0] * m[0][k] + i.local[1] * m[1][k] + i.local[2] * m[2][k] + m[3][k]); }
    }
    p
}

fn point(p: [f32; 3], m: &Mat4) -> [f32; 3] { std::array::from_fn(|k| p[0] * m[0][k] + p[1] * m[1][k] + p[2] * m[2][k] + m[3][k]) }

impl Detailed {
    /// `id`: character of the simple model whose motions are looked for.
    fn new(file: &[u8], id: u16) -> Option<Detailed> {
        let mut ram = vec![0u8; FILE_ADDRESS as usize + file.len() + 64];
        ram[FILE_ADDRESS as usize..FILE_ADDRESS as usize + file.len()].copy_from_slice(file);
        let part = |ram: &[u8], offset: u32| FILE_ADDRESS + u32_(ram, FILE_ADDRESS + offset);
        let m = part(&ram, ARCHIVE_MODEL);
        let remap = (0..u32_(&ram, FILE_ADDRESS + ARCHIVE_COUNT_REMAPS).min(16)).find_map(|k| {
            let r = FILE_ADDRESS + u32_(&ram, part(&ram, ARCHIVE_REMAPS) + 4 * k);
            (u16_(&ram, r) == id).then(|| (0..u16_(&ram, r + 2) as u32).map(|i| u16_(&ram, r + 8 + 2 * i)).collect::<Vec<u16>>())
        })?;
        let textures = part(&ram, ARCHIVE_TEXTURES);
        lay_textures(&mut ram, textures);
        let plan = plan_model(&ram, 0, m)?;
        let textures = plan.materials.iter().map(|&b2| source_texture(&ram, 0, b2).map(|s| s.to_owned_raw())).collect::<Option<Vec<_>>>()?;
        let additive = additive_materials(&ram, 0, &plan);
        let materials = target_model(m, u32_(&ram, m + MODEL_COLORS));
        let base_colors = plan.colors.iter().map(|&b1| {
            let p = u32_(&ram, materials + 4 * b1 as u32);
            std::array::from_fn(|k| if p == 0 { 127.5 } else { u8_(&ram, target_model(m, p) + 4 + k as u32) as f32 })
        }).collect();
        let p = part(&ram, ARCHIVE_PARAMETERS) + PARAMETERS_REFLECTION;
        let reflection = (std::array::from_fn(|k| u8_(&ram, p + 8 + k as u32) as f32), f32_(&ram, p), f32_(&ram, p + 4));
        let (rest, world, order) = skeleton(&ram, m);
        let mut bones: Vec<Bone> = rest.into_iter().map(|(parent, local)| Bone { parent, drive: Drive::Parent, local }).collect();
        for (simple, &b) in remap.iter().enumerate() {
            if b != NOT_COVERED { bones.get_mut(b as usize)?.drive = Drive::Simple(simple as u16); }
        }
        Some(Detailed { plan: Arc::new(plan), bones, order, simple_bones: remap.len(), simple_rest: OnceLock::new(), textures, additive, base_colors, reflection, cloth: OnceLock::new(), rest: world, without_bust: OnceLock::new() })
    }

    /// Finds the fingers: the simple hand has a thumb and two pairs of fingers, the detailed one five fingers.
    /// Needs the simple model, known only once the game has loaded it.
    fn fingers(&self, simple: &(Vec<(u16, Mat4)>, Vec<Mat4>, Vec<u16>)) -> HashMap<u16, (u16, Finger)> {
        let covers: HashMap<u16, u16> = self.bones.iter().enumerate().filter_map(|(b, bone)| if let Drive::Simple(s) = bone.drive { Some((s, b as u16)) } else { None }).collect();
        let children = |parents: &dyn Fn(u16) -> u16, count: usize, of: u16| (0..count as u16).filter(|&b| b != of && parents(b) == of).collect::<Vec<u16>>();
        let simple_children = |of: u16| children(&|b| simple.0[b as usize].0, simple.0.len(), of).into_iter().filter(|b| !covers.contains_key(b)).collect::<Vec<u16>>();
        let own_children = |of: u16| children(&|b| self.bones[b as usize].parent, self.bones.len(), of).into_iter().filter(|&b| self.bones[b as usize].drive == Drive::Parent).collect::<Vec<u16>>();
        let distance = |a: &Mat4, b: &Mat4| (0..3).map(|k| (a[3][k] - b[3][k]).powi(2)).sum::<f32>();
        let mut found = HashMap::new();
        for (&simple_hand, &hand) in &covers {
            let bases = simple_children(simple_hand);
            let chains = own_children(hand);
            // Hands are far from the middle of the body: hair may have five strands too.
            let closed = bases.is_empty() && self.rest[hand as usize][3][0].abs() > 2000.0;
            if !(bases.len() == 3 || closed) || chains.len() != 5 { continue; }
            // The thumb starts nearest to the wrist.
            let thumb = chains.iter().copied().min_by(|&a, &b| distance(&self.rest[a as usize], &self.rest[hand as usize]).total_cmp(&distance(&self.rest[b as usize], &self.rest[hand as usize])));
            for base in chains {
                if closed {
                    let frame = turn(&self.rest[hand as usize]);
                    let bends = if Some(base) == thumb { CLOSED_THUMB } else { CLOSED_FINGER };
                    // At rest the arms hang aside, palms down: the fingers close around the depth axis, towards the body.
                    let side = self.rest[hand as usize][3][0].signum();
                    let (mut b, mut joint) = (base, 0);
                    loop {
                        let (sin, cos) = (side * bends[joint.min(2)]).to_radians().sin_cos();
                        let mut bend = IDENTITY;
                        bend[0][0] = cos; bend[0][1] = sin; bend[1][0] = -sin; bend[1][1] = cos;
                        found.insert(b, (hand, Finger::Closed(multiply3(&multiply3(&frame, &bend), &inverse_rigid(&frame)))));
                        let Some(&next) = own_children(b).first() else { break };
                        if distance(&self.rest[b as usize], &self.rest[next as usize]) > 1.0 { joint += 1; }
                        b = next;
                    }
                    continue;
                }
                let Some(&near) = bases.iter().min_by(|&&a, &&b| distance(&simple.1[a as usize], &self.rest[base as usize]).total_cmp(&distance(&simple.1[b as usize], &self.rest[base as usize]))) else { continue };
                let joints = [near, *simple_children(near).first().unwrap_or(&near)];
                // Two bones in the same place are one joint.
                let (mut b, mut joint) = (base, 0);
                loop {
                    found.insert(b, (hand, Finger::Follows(simple_hand, joints[joint.min(1)])));
                    let Some(&next) = own_children(b).first() else { break };
                    if distance(&self.rest[b as usize], &self.rest[next as usize]) > 1.0 { joint += 1; }
                    b = next;
                }
            }
        }
        found
    }

    /// Matrices of all the bones, from those of the simple model.
    fn pose(&self, simple: &dyn Fn(u16) -> Mat4, fingers: &HashMap<u16, (u16, Finger)>, simple_rest: &[Mat4]) -> Vec<Mat4> {
        let mut world = vec![IDENTITY; self.bones.len()];
        for &b in &self.order {
            let bone = &self.bones[b as usize];
            let parent = if bone.parent != b { world.get(bone.parent as usize).copied().unwrap_or(IDENTITY) } else { IDENTITY };
            world[b as usize] = match bone.drive {
                Drive::Simple(s) => simple(s),
                _ => {
                    let mut m = product(&bone.local, &parent);
                    if let Some((hand, finger)) = fingers.get(&b) {
                        let hand = *hand;
                        let relative = |finger: &Mat4, hand: &Mat4| multiply3(&turn(finger), &inverse_rigid(&multiply3(&turn(hand), &IDENTITY)));
                        let turned = match finger {
                            Finger::Closed(bend) => *bend,
                            &Finger::Follows(simple_hand, finger) => {
                                let rest = relative(&simple_rest[finger as usize], &simple_rest[simple_hand as usize]);
                                multiply3(&inverse_rigid(&rest), &relative(&simple(finger), &simple(simple_hand)))
                            }
                        };
                        let own = relative(&self.rest[b as usize], &self.rest[hand as usize]);
                        let r = multiply3(&multiply3(&own, &turned), &world[hand as usize]);
                        for i in 0..3 { m[i] = r[i]; }
                    }
                    m
                }
            };
        }
        world
    }

    /// Bone of the simple model that carries a bone.
    fn carrier(&self, mut b: u16) -> u16 {
        for _ in 0..self.bones.len() {
            match self.bones.get(b as usize) { Some(Bone { drive: Drive::Simple(s), .. }) => return *s, Some(bone) => b = bone.parent, None => break }
        }
        0
    }

    /// The model without the triangles that lie nearest to the simple part `bust`; `other`: the part shown in its place.
    fn cut(&self, simple: &PlanModel, simple_rest: &[Mat4], fingers: &HashMap<u16, (u16, Finger)>, bust: usize, other: usize) -> PlanModel {
        // At rest the two models do not hold their arms alike: both are laid in the pose of the simple one.
        let rest = self.pose(&|b| simple_rest.get(b as usize).copied().unwrap_or(IDENTITY), fingers, simple_rest);
        let places = |plan: &PlanModel, rest: &[Mat4]| -> Vec<Vec<[f32; 3]>> {
            let of = |b: u16| rest.get(b as usize).copied().unwrap_or(IDENTITY);
            let skin = influences(&plan.model, false);
            plan.model.parts_value.iter().zip(&skin).map(|(p, skin)| skin.iter().map(|s| point(skinned(&plan.model, s, &of), &of(p.os))).collect()).collect()
        };
        let simple_places = places(simple, simple_rest);
        let mut triangles: Vec<(usize, [[f32; 3]; 3])> = Vec::new();
        for (p, part) in simple.model.parts_value.iter().enumerate() {
            for t in part.under_meshes.iter().flat_map(|s| &s.strips).flat_map(|s| s.vertices.windows(3)) {
                triangles.push((p, [t[0], t[1], t[2]].map(|v| simple_places[p][v.position_index as usize])));
            }
        }
        let own = places(&self.plan, &rest);
        // Squared distance to the nearest triangle of some parts.
        let to = |c: [f32; 3], of: &dyn Fn(usize) -> bool| triangles.iter().filter(|t| of(t.0)).map(|&(_, t)| { let d = subtract(c, blend_corners(t, nearest_point(c, t))); dot(d, d) }).fold(f32::INFINITY, f32::min);
        // At the seam the pieces overlap, without a slit between them: a triangle stays if one corner is out of the bust, unless
        // another one would stick out of what is shown, on the side of the arm that changes (the left one, x > 0).
        const STICKS_OUT: f32 = 150.0;
        let corner = |q: [f32; 3]| (to(q, &|p| p == bust) < to(q, &|p| p != bust && p != other), q[0] > 0.0 && to(q, &|p| p != bust) > STICKS_OUT * STICKS_OUT);
        let mut plan = PlanModel { model: self.plan.model.clone(), os: self.plan.os.clone(), simulated: self.plan.simulated.clone(), materials: self.plan.materials.clone(),
            dimensions: self.plan.dimensions.clone(), colors: self.plan.colors.clone(), zones: Vec::new() };
        let corners: Vec<Vec<(bool, bool)>> = own.iter().map(|p| p.iter().map(|&q| corner(q)).collect()).collect();
        for (p, part) in plan.model.parts_value.iter_mut().enumerate() {
            for mesh in &mut part.under_meshes {
                let mut kept: Vec<ffx_models::format::Strip> = Vec::new();
                for strip in &mesh.strips {
                    let mut open = false;
                    for (j, t) in strip.vertices.windows(3).enumerate() {
                        let c = [t[0], t[1], t[2]].map(|v| corners[p][v.position_index as usize]);
                        if c.iter().all(|c| c.0) || c.iter().any(|c| c.0 && c.1) { open = false; continue; }
                        if !open {
                            // One triangle out of two is turned over: a piece that begins on such a one keeps its side.
                            kept.push(ffx_models::format::Strip { vertices: if j % 2 == 1 { vec![t[0], t[0], t[1]] } else { vec![t[0], t[1]] } });
                            open = true;
                        }
                        kept.last_mut().unwrap().vertices.push(t[2]);
                    }
                }
                mesh.strips = kept;
            }
        }
        plan
    }

    /// `parents`: of the bones of the simple model; `ignored`: part of the simple model that is not shown.
    fn cloth(&self, simple: &PlanModel, simple_rest: &[Mat4], parents: &[u16], ignored: Option<usize>) -> Cloth {
        // Steps between two bones: at rest a sleeve hangs against the hip, and must not take hold of it.
        let line = |mut b: u16| { let mut l = vec![b]; while let Some(&p) = parents.get(b as usize) { if p == b || l.len() > parents.len() { break; } l.push(p); b = p; } l };
        let steps = |a: &[u16], b: &[u16]| a.iter().enumerate().find_map(|(i, x)| Some(i + b.iter().position(|y| x == y)?)).unwrap_or(99);
        let main_bone = |plan: &PlanModel, skin: &[Influence]| skin.iter().max_by(|a, b| a.weight.total_cmp(&b.weight)).map_or(0, |i| plan.model.groups_position[i.group as usize].os);
        let of = |rest: &[Mat4], b: u16| rest.get(b as usize).copied().unwrap_or(IDENTITY);
        let place = |plan: &PlanModel, part: u8, skin: &[Influence], rest: &[Mat4]| point(skinned(&plan.model, skin, &|b| of(rest, b)), &of(rest, plan.model.parts_value[part as usize].os));
        let simulated: HashMap<(u8, u16), u16> = simple.simulated.iter().enumerate().map(|(k, &v)| (v, k as u16)).collect();
        let skin = influences(&simple.model, false);
        let (mut guides, mut places, mut ranks): (Vec<Guide>, Vec<[f32; 3]>, HashMap<(u8, u16), u16>) = Default::default();
        let mut triangles: Vec<[u16; 3]> = Vec::new();
        for (p, part) in simple.model.parts_value.iter().enumerate().filter(|(p, _)| Some(*p) != ignored) {
            for strip in part.under_meshes.iter().flat_map(|s| &s.strips) {
                for t in strip.vertices.windows(3) {
                    let t = [t[0].position_index, t[1].position_index, t[2].position_index];
                    if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] || !t.iter().any(|&v| simulated.contains_key(&(p as u8, v))) { continue; }
                    triangles.push(t.map(|v| *ranks.entry((p as u8, v)).or_insert_with(|| {
                        let skin = skin[p][v as usize].clone();
                        places.push(place(simple, p as u8, &skin, simple_rest));
                        guides.push(Guide { part: p as u8, simulated: simulated.get(&(p as u8, v)).copied(), skin });
                        guides.len() as u16 - 1
                    })));
                }
            }
        }
        let own_skin = influences(&self.plan.model, false);
        let lines: Vec<Vec<u16>> = guides.iter().map(|g| line(main_bone(simple, &g.skin))).collect();
        let followers = self.plan.simulated.iter().map(|&(part, v)| {
            let p = place(&self.plan, part, &own_skin[part as usize][v as usize], &self.rest);
            let own_line = line(self.carrier(main_bone(&self.plan, &own_skin[part as usize][v as usize])));
            let far: Vec<f32> = lines.iter().map(|l| (1 + steps(&own_line, l)) as f32).collect();
            let mut best = (f32::INFINITY, Follower { part, triangle: [0; 3], weights: [1.0, 0.0, 0.0], offset: [0.0; 3] });
            for &t in &triangles {
                let corners = t.map(|k| places[k as usize]);
                let weights = nearest_point(p, corners);
                let d = subtract(p, blend_corners(corners, weights));
                // 30: a layer laid right on another one is still told apart by its bones.
                let distance = (dot(d, d) + 900.0) * t.iter().map(|&k| far[k as usize]).fold(f32::INFINITY, f32::min).powi(2);
                if distance >= best.0 { continue; }
                let Some(frame) = triangle_frame(corners) else { continue };
                best = (distance, Follower { part, triangle: t, weights, offset: frame.map(|axis| dot(d, axis)) });
            }
            best.1
        }).collect();
        Cloth { followers, guides }
    }
}

fn subtract(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { std::array::from_fn(|k| a[k] - b[k]) }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn blend_corners(c: [[f32; 3]; 3], w: [f32; 3]) -> [f32; 3] { std::array::from_fn(|k| c[0][k] * w[0] + c[1][k] * w[1] + c[2][k] * w[2]) }

/// Axes of a triangle: first edge, in its plane, normal. None if it is flat.
fn triangle_frame(c: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let unit = |v: [f32; 3]| { let n = dot(v, v).sqrt(); (n > 1e-3).then(|| v.map(|x| x / n)) };
    let edge = unit(subtract(c[1], c[0]))?;
    let normal = unit(cross(edge, unit(subtract(c[2], c[0]))?))?;
    Some([edge, cross(normal, edge), normal])
}

/// Weights of the corners at the point of a triangle nearest to `p`.
fn nearest_point(p: [f32; 3], [a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let (ab, ac, ap) = (subtract(b, a), subtract(c, a), subtract(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 { return [1.0, 0.0, 0.0]; }
    let bp = subtract(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 { return [0.0, 1.0, 0.0]; }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { let v = d1 / (d1 - d3).max(1e-9); return [1.0 - v, v, 0.0]; }
    let cp = subtract(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 { return [0.0, 0.0, 1.0]; }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { let w = d2 / (d2 - d6).max(1e-9); return [1.0 - w, 0.0, w]; }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 { let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(1e-9); return [0.0, 1.0 - w, w]; }
    let total = (va + vb + vc).max(1e-9);
    [va / total, vb / total, vc / total]
}

/// Lays the texture tables of a file as the game does for an actor at address 0 (Ch_TextureReMapping).
fn lay_textures(ram: &mut [u8], s: u32) {
    let put = |ram: &mut [u8], a: u32, bytes: &[u8]| { let o = a as usize; if let Some(t) = ram.get_mut(o..o + bytes.len()) { t.copy_from_slice(bytes); } };
    let counts = [4, 8, 12].map(|o| u16_(ram, s + o).min(100) as u32); // links, palettes, images
    let [links, palettes, images] = [0x14, 0x18, 0x1c].map(|o| s + u32_(ram, s + o));
    for (a, v) in [(ACTOR_LINKS_TEXTURE, LINKS_ADDRESS), (ACTOR_COUNT_LINKS, counts[0]), (ACTOR_TABLE_PALETTES, PALETTES_ADDRESS), (ACTOR_COUNT_PALETTES, counts[1]), (ACTOR_TABLE_IMAGES, IMAGES_ADDRESS), (ACTOR_COUNT_IMAGES, counts[2])] {
        put(ram, a, &v.to_le_bytes());
    }
    for k in 0..counts[0] {
        let (from, to) = (links + 16 * k, LINKS_ADDRESS + LINK_SIZE * k);
        let (image, palette) = (u8_(ram, from), u8_(ram, from + 1));
        let [format, width, height, modes] = [2, 4, 6, 8].map(|o| u16_(ram, from + o) as u64);
        let power = |n: u64| n.max(1).next_power_of_two().trailing_zeros() as u64;
        let tex0 = (width >> 6) << 14 | format << 20 | power(width) << 26 | power(height) << 30 | 1 << 34 | 1 << 61;
        put(ram, to, &(palette as u16).to_le_bytes());
        put(ram, to + 2, &(image as u16).to_le_bytes());
        put(ram, to + LINK_BLEND, &[modes as u8]);
        put(ram, to + LINK_TEX0, &tex0.to_le_bytes());
    }
    let upload = |ram: &mut [u8], to: u32, data: u32| {
        put(ram, to + SENDING_SOURCE, &data.to_le_bytes());
        put(ram, to + SENDING_SLOT, &(SLOT_NON_ALLOCATE as u16).to_le_bytes());
    };
    for k in 0..counts[1] {
        let data = s + u32_(ram, palettes + 8 * k + 4);
        // Pure green or red as first colour: transparent (Ch_TexDataMapping).
        if matches!([u8_(ram, data), u8_(ram, data + 1), u8_(ram, data + 2)], [0, 255, 0] | [255, 0, 0]) { put(ram, data, &[0; 4]); }
        upload(ram, PALETTES_ADDRESS + SENDING_SIZE * k, data);
    }
    for k in 0..counts[2] {
        let data = s + u32_(ram, images + 16 * k + 12);
        upload(ram, IMAGES_ADDRESS + SENDING_SIZE * k, data);
    }
}

/// Models already handed to the engine: identifiers of the model and of its textures; fingers found.
#[derive(Default)]
pub(super) struct Sent(HashMap<u16, (u32, Vec<u32>, HashMap<u16, (u16, Finger)>)>, /** The same, for the models without their bust. */ HashMap<u16, u32>);

/// Puts the detailed model on an actor that is about to be drawn. Outputs: false if the actor keeps its simple model.
pub(super) fn dress(ram: &[u8], actor: u32, simple: &PlanModel, instance: &mut InstanceState, sent: &mut Sent, last_id: &mut u32, state: &mut CharactersState) -> bool {
    let id = u16_(ram, actor);
    if !WANTED.load(Relaxed) || id == 0 { return false; }
    let Some(Some(d)) = MODELS.get().and_then(|m| m.get(id as usize - 1)) else { return false };
    let m = u32_(ram, actor + ACTOR_MODEL);
    if u16_(ram, m + MODEL_COUNT_BONES) as usize != d.simple_bones { return false; }
    let (model, textures, fingers) = sent.0.entry(id).or_insert_with(|| {
        let mut new_id = || { *last_id += 1; *last_id };
        let model = new_id();
        state.new_models.push((model, d.plan.clone()));
        let textures = d.textures.iter().map(|t| { let n = new_id(); state.textures_new.push((n, t.clone())); n }).collect();
        let rest = skeleton(ram, m);
        let fingers = d.fingers(&rest);
        let _ = d.simple_rest.set(rest.1);
        (model, textures, fingers)
    });
    let simple_rest = d.simple_rest.get_or_init(|| skeleton(ram, m).1);
    let os_ram = u32_(ram, actor + ACTOR_OS);
    let simple_bone = |b: u16| os_matrix(ram, actor, os_ram, b);
    let world = d.pose(&simple_bone, fingers, simple_rest);
    let shown = |k: usize| instance.parts_value.get(k).is_some_and(|&a| a > 0.0);
    let busts = BUSTS.iter().find(|b| b.0 == id);
    // The simple bust, if the detailed model does not have the one that is shown.
    let bust = busts.filter(|b| shown(b.2)).map(|&(_, own, other)| {
        let mut e = instance.clone();
        for (k, a) in e.parts_value.iter_mut().enumerate() { if k != other { *a = 0.0; } }
        (e, own, other)
    });
    let parents = || skeleton(ram, m).0.iter().map(|b| b.0).collect::<Vec<u16>>();
    let mut model = *model;
    let without = bust.as_ref().map(|&(_, own, other)| d.without_bust.get_or_init(|| (Arc::new(d.cut(simple, simple_rest, fingers, own, other)), d.cloth(simple, simple_rest, &parents(), Some(own)))));
    if let Some((plan, _)) = without {
        model = *sent.1.entry(id).or_insert_with(|| { *last_id += 1; state.new_models.push((*last_id, plan.clone())); *last_id });
    }
    if !instance.cloth.is_empty() {
        let cloth = match without { Some((_, cloth)) => cloth, None => d.cloth.get_or_init(|| d.cloth(simple, simple_rest, &parents(), busts.map(|b| b.2))) };
        let frame = |part: u8| simple_bone(simple.model.parts_value[part as usize].os);
        let frames: Vec<Mat4> = (0..simple.model.parts_value.len() as u8).map(frame).collect();
        let places: Vec<[f32; 3]> = cloth.guides.iter().map(|g| {
            let p = match g.simulated.and_then(|k| instance.cloth.get(k as usize)) { Some(p) => [p[0], p[1], p[2]], None => skinned(&simple.model, &g.skin, &simple_bone) };
            point(p, &frames[g.part as usize])
        }).collect();
        let back: Vec<Mat4> = d.plan.model.parts_value.iter().map(|p| inverse_rigid(&world[p.os as usize])).collect();
        instance.cloth = cloth.followers.iter().map(|f| {
            let corners = f.triangle.map(|k| places.get(k as usize).copied().unwrap_or_default());
            let mut p = blend_corners(corners, f.weights);
            if let Some(axes) = triangle_frame(corners) { for (axis, o) in axes.iter().zip(f.offset) { for k in 0..3 { p[k] += axis[k] * o; } } }
            let q = point(p, &back[f.part as usize]);
            [q[0], q[1], q[2], 1.0]
        }).collect();
    }
    instance.model = model;
    instance.textures = textures.clone();
    instance.os = d.plan.os.iter().map(|&b| world.get(b as usize).copied().unwrap_or(IDENTITY)).collect();
    instance.parts_value = vec![((instance.alpha * 128.0) as i32).clamp(0, 128) as f32 / 128.0; d.plan.model.parts_value.len()];
    let tint = tint_actor(ram, actor);
    instance.colors = d.base_colors.iter().map(|c| [c[0] * tint[0] * 2.0, c[1] * tint[1] * 2.0, c[2] * tint[2] * 2.0, 255.0]).collect();
    instance.additive = d.additive;
    if instance.reflection != [0.0; 3] {
        let effect = f32_(ram, actor + ACTOR_TWEENS + 12 * TWEEN_EFFECT);
        instance.reflection = d.reflection.0.map(|c| ((c * effect) as i32 & 0xff) as f32);
        (instance.reflection_size, instance.coeff_reflection) = (d.reflection.1, d.reflection.2);
    }
    instance.normals = None;
    if let Some((e, ..)) = bust { state.instances.push(e); }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs FFX_ISO (otherwise skipped): the eight files are read and every bone they use is reached.
    #[test]
    fn detailed_models_of_the_disc() {
        let Ok(iso) = std::env::var("FFX_ISO") else { return };
        let path = std::path::Path::new(&iso);
        ffx_assets::language_pack::prepare(path, &[]).unwrap();
        let mut iso = ffx_assets::iso::Iso::open_data(path).unwrap();
        for k in 0..CHARACTERS as u32 {
            let d = Detailed::new(&iso.read_data(FIRST_FILE + FILE_STEP * k).unwrap(), k as u16 + 1).unwrap();
            assert!(d.plan.os.iter().all(|&b| (b as usize) < d.bones.len()));
            assert_eq!(d.order.len(), d.bones.len());
            assert!(d.textures.iter().all(|t| t.decode().is_some()));
            let vertices: usize = d.plan.model.parts_value.iter().map(|p| p.vertices_count as usize).sum();
            println!("{} vertices {vertices} bones {} cloth {} materials {} colors {:?}", k + 1, d.bones.len(), d.plan.simulated.len(), d.plan.materials.len(), &d.base_colors[..d.base_colors.len().min(3)]);
            assert!(vertices > 4000);
        }
    }
}
