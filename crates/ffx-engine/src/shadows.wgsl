// Realistic shadows: for each pixel of the scene, its place in the world (depth), then what the light sees there.
// Three maps seen from the light: the still scenery (wide, drawn once), the characters (tight around them, so fine),
// and the few pieces of scenery that move (same frame as the still ones).
struct Map {
    sun: mat4x4<f32>,      // world -> map: xy in texels, z depth (1 = near the light)
    size: vec4<f32>,       // world height of a depth of 1; side of a texel; margin in depth; margin along the normal (world)
    relief: vec4<f32>,     // height that casts a full shadow; strength; side of the map in texels; 1 = map in use
};
struct Setting {
    world: mat4x4<f32>,    // (x, y, w, 1) of the clipping space -> world
    maps: array<Map, 3>,   // 0: still scenery, 1: characters, 2: moving scenery
    to: vec4<f32>,       // direction towards the light; w: strength
    tint: vec4<f32>,     // colour of the full shadow
    zone: vec4<f32>,       // where the scenery casts shadows: centre and radius (world); they fade out before the edge of the map
    z: vec4<f32>,          // depth = z.x + z.y / w; z.z: 1 = the characters also receive the shadows; z.w: pixels of the picture for one of the mask, 0 in the light version
};
@group(0) @binding(0) var<uniform> r: Setting;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var map: texture_2d<f32>;
@group(0) @binding(3) var actors_v: texture_2d<f32>;

// Depth of the characters alone, seen from the camera: tells their pixels from those of the scenery.
@group(0) @binding(4) var people: texture_2d<f32>;

// Of each map, one point for 8x8 texels: the nearest thing to the light in this square and around it, as far as a blur reaches.
// (Hierarchical shadow map, Guennebaud et al. 2006.) One read tells most pixels that nothing can hide their light.
@group(0) @binding(6) var map_near: texture_2d<f32>;
@group(0) @binding(7) var actors_near: texture_2d<f32>;
@group(0) @binding(8) var moving: texture_2d<f32>;
@group(0) @binding(9) var moving_near: texture_2d<f32>;
const SQUARE: f32 = 8.0;

// OpenGL ES calls a depth texture unreadable unless its filter is "nearest", and only a sampler sets that here:
// without it, PowerVR reads 0 everywhere and no shadow is ever drawn.
@group(0) @binding(5) var nearest: sampler;
fn scene_depth(q: vec2<i32>) -> f32 { return textureSampleLevel(scene, nearest, (vec2<f32>(q) + 0.5) / vec2<f32>(textureDimensions(scene)), 0.0).r; }
fn people_depth(q: vec2<i32>) -> f32 { return textureSampleLevel(people, nearest, (vec2<f32>(q) + 0.5) / vec2<f32>(textureDimensions(people)), 0.0).r; }
fn light_depth(k: i32, q: vec2<i32>) -> f32 {
    let uv = (vec2<f32>(q) + 0.5) / r.maps[k].relief.z;
    if (k == 0) { return textureSampleLevel(map, nearest, uv, 0.0).r; }
    if (k == 2) { return textureSampleLevel(moving, nearest, uv, 0.0).r; }
    return textureSampleLevel(actors_v, nearest, uv, 0.0).r;
}

@vertex fn full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn place(p: vec2<i32>) -> vec3<f32> {
    let size_v = vec2<i32>(textureDimensions(scene));
    let q = clamp(p, vec2<i32>(0), size_v - 1);
    let w = r.z.y / (scene_depth(q) - r.z.x);
    let screen = (vec2<f32>(q) + 0.5) / vec2<f32>(size_v) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return (r.world * vec4<f32>(screen * w, w, 1.0)).xyz;
}

// Nearest neighbour in depth: the normal does not cross the contours.
fn slope_v(a: vec3<f32>, c: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    return select(b - c, c - a, dot(c - a, c - a) < dot(b - c, b - c));
}

struct Surface { position: vec3<f32>, normal: vec3<f32>, read: f32 };

// Where a map sees the surface, and how far the edge of the map is (0: outside).
struct Spot { at: vec3<f32>, slope: vec2<f32>, edge: f32 };
fn spot(k: i32, a: Surface) -> Spot {
    let m = r.maps[k];
    let s = (m.sun * vec4<f32>(a.position + a.normal * m.size.w, 1.0)).xyz;
    // Depth of the surface itself, one texel to the right and one texel down: a wide blur must not see the slope as an obstacle.
    let x = vec3<f32>(m.sun[0].x, m.sun[1].x, m.sun[2].x);
    let y = vec3<f32>(m.sun[0].y, m.sun[1].y, m.sun[2].y);
    let up = max(dot(a.normal, r.to.xyz), 0.2);
    let slope = -vec2<f32>(dot(a.normal, x) / dot(x, x), dot(a.normal, y) / dot(y, y)) / (up * m.size.x);
    let side = m.relief.z;
    var edge = smoothstep(0.01, 0.06, min(min(s.x, s.y), min(side - s.x, side - s.y)) / side) * smoothstep(0.0, 0.05, s.z);
    if (k != 1) {
        // The map moves by steps, this does not: no line that jumps across the picture.
        let d = (a.position - r.zone.xyz) / r.zone.w;
        let h = dot(d, r.to.xyz);
        edge *= (1.0 - smoothstep(0.75, 1.0, length(d - h * r.to.xyz))) * (1.0 - smoothstep(1.0, 1.45, -h));
    }
    return Spot(s, slope, select(edge, 0.0, m.relief.w < 0.5));
}

// Height of the obstacle above the surface at `d` texels, in world units; 0: the light gets through.
fn gap(k: i32, s: Spot, d: vec2<f32>) -> f32 {
    let m = r.maps[k];
    let t = vec2<i32>(floor(s.at.xy + d));
    let g = light_depth(k, t) - s.at.z - dot(s.slope, vec2<f32>(t) + 0.5 - s.at.xy);
    return select(0.0, g * m.size.x, g > m.size.z);
}

// Nothing above the surface as far as a blur of this map can reach.
fn nothing_near(k: i32, s: Spot) -> bool {
    let m = r.maps[k];
    let uv = s.at.xy / m.relief.z;
    var near = 0.0;
    if (k == 0) { near = textureSampleLevel(map_near, nearest, uv, 0.0).r; } else if (k == 2) { near = textureSampleLevel(moving_near, nearest, uv, 0.0).r; } else { near = textureSampleLevel(actors_near, nearest, uv, 0.0).r; }
    let reach = select(13.5, 3.5, r.z.w < 0.5);
    return near - s.at.z + (abs(s.slope.x) + abs(s.slope.y)) * reach <= m.size.z;
}

fn strength(k: i32, height: f32) -> f32 { let m = r.maps[k].relief; return smoothstep(m.x * 0.25, m.x, height); }

// Points spread evenly on a disc, turned by an angle that changes from one pixel to the next.
fn disc(i: i32, n: f32, turn: f32) -> vec2<f32> {
    let a = f32(i) * 2.399963 + turn;
    return vec2<f32>(cos(a), sin(a)) * sqrt((f32(i) + 0.5) / n);
}

fn hidden(k: i32, a: Surface, turn: f32) -> f32 {
    let s = spot(k, a);
    if (s.edge <= 0.0 || nothing_near(k, s)) { return 0.0; }
    let texel = r.maps[k].size.y;
    // How high is what hides the light: the sun is not a point, a high obstacle has a soft shadow.
    let search = clamp(0.5 / texel, 2.0, 12.0);
    var sum = 0.0;
    var count = 0.0;
    var least = 1e9;
    for (var i = 0; i < 8; i++) {
        let h = gap(k, s, disc(i, 8.0, turn) * search);
        least = min(least, h);
        if (h > 0.0) { sum += h; count += 1.0; }
    }
    if (count == 0.0) { return 0.0; }
    let width = clamp(0.035 * sum / count / texel, 1.5, 12.0);
    // The whole blur is already known to be in full shadow.
    if (least >= r.maps[k].relief.x && width <= search * 1.25) { return s.edge * r.maps[k].relief.y; }
    var dark = 0.0;
    for (var i = 0; i < 16; i++) { dark += strength(k, gap(k, s, disc(i, 16.0, turn) * width)); }
    return dark / 16.0 * s.edge * r.maps[k].relief.y;
}

fn total(a: Surface, scenery: f32, actors: f32) -> f32 { return (1.0 - (1.0 - scenery) * (1.0 - actors)) * a.read; }
fn shade(dark: f32) -> vec4<f32> { return vec4<f32>(mix(vec3<f32>(1.0), r.tint.rgb, dark * r.to.w), 1.0); }

// A character keeps its picture, unless the player wants shadows on the characters too.
fn covered(p: vec2<i32>, seen: f32) -> bool {
    if (r.z.z > 0.5) { return false; }
    let person = people_depth(p);
    return person > 0.0 && r.z.y / (person - r.z.x) < r.z.y / (seen - r.z.x) * 1.002 + 0.02;
}

fn facing(c: vec3<f32>, across: vec3<f32>) -> Surface {
    var n = across / max(length(across), 1e-12);
    let eye = (r.world * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
    if (dot(n, eye - c) < 0.0) { n = -n; }
    // A face turned away from the light is already dark in the game.
    return Surface(c, n, smoothstep(0.1, 0.5, dot(n, r.to.xyz)));
}

// First pass: how dark each point is, for one pixel out of `z.w` in each direction.
@fragment fn mask(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = min(vec2<i32>(position.xy) * i32(r.z.w), vec2<i32>(textureDimensions(scene)) - 1);
    let seen = scene_depth(p);
    if (seen <= 0.0 || covered(p, seen)) { return vec4<f32>(0.0); }
    let c = place(p);
    let dx = slope_v(place(p - vec2<i32>(1, 0)), c, place(p + vec2<i32>(1, 0)));
    let dy = slope_v(place(p - vec2<i32>(0, 1)), c, place(p + vec2<i32>(0, 1)));
    let a = facing(c, cross(dx, dy));
    if (a.read <= 0.0) { return vec4<f32>(0.0); }
    // Interleaved gradient noise (Jimenez 2014): any 3x3 square holds well spread angles, which the second pass averages.
    let turn = 6.283185 * fract(52.9829189 * fract(dot(position.xy, vec2<f32>(0.06711056, 0.00583715))));
    return vec4<f32>(total(a, max(hidden(0, a, turn), hidden(2, a, turn)), hidden(1, a, turn)));
}

@group(1) @binding(0) var dark_mask: texture_2d<f32>;
fn mask_at(q: vec2<i32>) -> f32 { return textureSampleLevel(dark_mask, nearest, (vec2<f32>(q) + 0.5) / vec2<f32>(textureDimensions(dark_mask)), 0.0).r; }
fn away(d: f32) -> f32 { return r.z.y / (d - r.z.x); }

// Second pass: the nine points of the mask around the pixel, those of the same surface only.
@fragment fn shadow(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(position.xy);
    let last = vec2<i32>(textureDimensions(dark_mask)) - 1;
    let step = i32(r.z.w);
    let middle = (p + step / 2) / step;
    // Most of the picture is lit: one read is enough to know it.
    let around = textureGather(0, dark_mask, nearest, (vec2<f32>(p) + 0.5 + f32(step) * 0.5) / (vec2<f32>(textureDimensions(dark_mask)) * f32(step)));
    if (all(around <= vec4<f32>(0.0))) { return vec4<f32>(1.0); }
    var darks: array<f32, 9>;
    var least = 1.0;
    var most = 0.0;
    for (var i = 0; i < 9; i++) {
        let d = mask_at(clamp(middle + vec2<i32>(i % 3, i / 3) - 1, vec2<i32>(0), last));
        darks[i] = d;
        least = min(least, d);
        most = max(most, d);
    }
    let seen = scene_depth(p);
    if (seen <= 0.0 || covered(p, seen)) { return vec4<f32>(1.0); }
    if (most - least < 0.01) { return shade(most); }
    let w = away(seen);
    // Along the slope of the surface, the distance changes evenly from one pixel to the next.
    let across = vec2<f32>(away(scene_depth(p + vec2<i32>(1, 0))) - w, away(scene_depth(p + vec2<i32>(0, 1))) - w);
    let slope = select(vec2<f32>(0.0), across, abs(across) < vec2<f32>(0.02 * w));
    var sum = 0.0;
    var weights = 0.0;
    for (var i = 0; i < 9; i++) {
        let q = clamp(middle + vec2<i32>(i % 3, i / 3) - 1, vec2<i32>(0), last) * step;
        let d = vec2<f32>(q - p);
        let near = max(vec2<f32>(1.5) - abs(d) / f32(step), vec2<f32>(0.0));
        let there = scene_depth(q);
        if (there <= 0.0 || covered(q, there)) { continue; }
        let error = abs(away(there) - w - dot(slope, d)) / (0.004 * w + 0.02);
        let k = near.x * near.y * exp(-error * error) + 1e-6;
        sum += darks[i] * k;
        weights += k;
    }
    return shade(sum / max(weights, 1e-6));
}

// Mobile version: 4x4 texels with fixed softness, a third of the depth reads.
fn hidden_light(k: i32, a: Surface) -> f32 {
    let s = spot(k, a);
    if (s.edge <= 0.0 || nothing_near(k, s)) { return 0.0; }
    let q = s.at.xy - 0.5;
    let f = q - floor(q);
    var dark = 0.0;
    for (var j = -1; j <= 2; j++) {
        for (var i = -1; i <= 2; i++) {
            let o = vec2<f32>(f32(i), f32(j)) - f;
            let d = max(vec2<f32>(2.0) - abs(o), vec2<f32>(0.0));
            dark += d.x * d.y * strength(k, gap(k, s, o));
        }
    }
    return dark / 16.0 * s.edge * r.maps[k].relief.y;
}

@fragment fn shadow_light(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(position.xy);
    let seen = scene_depth(p);
    if (seen <= 0.0 || covered(p, seen)) { return vec4<f32>(1.0); }
    let c = place(p);
    let a = facing(c, cross(slope_v(place(p - vec2<i32>(1, 0)), c, place(p + vec2<i32>(1, 0))), slope_v(place(p - vec2<i32>(0, 1)), c, place(p + vec2<i32>(0, 1)))));
    if (a.read <= 0.0) { return vec4<f32>(1.0); }
    return shade(total(a, max(hidden_light(0, a), hidden_light(2, a)), hidden_light(1, a)));
}
