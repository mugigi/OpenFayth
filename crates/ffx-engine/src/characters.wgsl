// Characters by GPU skinning: position = sum_i weight_i * (local_i,1) x Mg_i[clip],
// normal = sum_i weight_i * (local_i,0) x Mg_i, game lighting (3 lights + ambient).
// Row-vector matrices on the Rust side, sent row by row: `M * v` gives the same result.
// Array sizes: same values as characters.rs.
// Half-widths on screen of the character volume, per unit of `divers.x` (Sg_CalcViewClipMatrix: 500 -> 400 x 466.7
// pixels), in units of the clipping space; in depth, w from 1 to 16770000.
const STRIP: vec2<f32> = vec2<f32>(0.8 / 256.0, 14.0 / 15.0 / 208.0);
const LOINTAIN: f32 = 16770000.0;
// Depth offset per sub-mesh rank: coincident layers (two faces of a strand of hair) are separated as in the
// game, the last one in the file wins. Bounded in proportion to the distance, otherwise a far arm would pierce the torso.
const DEPTH_STEP: f32 = 4.0 / 16777216.0;
const RELATIVE_STEP: f32 = 1.2e-5;

struct View {
    clip: mat4x4<f32>,      // unused: the palette already contains world x camera x clip
    fog: vec4<f32>,  // rgb, floor (0..1)
    slope_v: vec4<f32>,       // x: fog slope per unit of w
};
@group(0) @binding(0) var<uniform> view: View;

struct Palette { os: array<mat4x4<f32>, 255> };
@group(1) @binding(0) var<uniform> pal_pos: Palette;
@group(1) @binding(1) var<uniform> pal_nor: Palette;

struct Part {
    light: array<vec4<f32>, 3>, // local light matrix
    state: vec4<f32>,              // x: alpha (0 = hidden), yzw: camera direction (local)
};
struct Instance {
    light: array<vec4<f32>, 4>,  // colours of the 3 lights + ambient
    parts_v: array<Part, 64>,
    colors: array<vec4<f32>, 32>, // rgb: colour k; w: 1 = material k (layer) is additive
    reflection: vec4<f32>,             // rgb: reflection colour (0..255), w: size
    divers: vec4<f32>,             // x: half-opening of the volume, y: cloth lifted, z: back-face rejection, w: reflection coefficient
    shadow: vec4<f32>,              // projected shadow: rgb, w = 1: one line out of two
    cloth: array<vec4<f32>, 700>,  // simulated positions, in the part frame
};
@group(2) @binding(0) var<uniform> inst: Instance;
@group(3) @binding(0) var images: texture_2d_array<f32>;
@group(3) @binding(1) var filter_v: sampler;
@group(3) @binding(2) var image_reflection: texture_2d<f32>;
@group(3) @binding(3) var filter_clamp: sampler;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) factor: vec3<f32>,
    @location(2) state: vec3<f32>,                 // alpha, fog, 1 if the vertex leaves the volume
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(flat) rejection: u32,   // bit 0: back face not drawn, bit 1: additive, bit 2: reflection
    @location(5) uv_reflection: vec2<f32>,
    @location(6) reflection: vec3<f32>,
};

// The game (vu1_prog1: CLIPw, FCAND) never clips a character face: it removes it whole if a vertex leaves.
fn sort_du_volume(p: vec4<f32>) -> f32 {
    let inside = p.w >= 1.0 && p.w <= LOINTAIN && all(abs(p.xy) <= STRIP * inst.divers.x * p.w);
    return select(1.0, 0.0, inside);
}

// Position in the clipping space: bone, or simulated cloth.
fn pose(lp0: vec4<f32>, lp1: vec4<f32>, lp2: vec4<f32>, lp3: vec4<f32>, gp: vec4<u32>, simulate: vec2<u32>) -> vec4<f32> {
    var p = pal_pos.os[gp.x] * vec4<f32>(lp0.xyz, 1.0) * lp0.w;
    p += pal_pos.os[gp.y] * vec4<f32>(lp1.xyz, 1.0) * lp1.w;
    p += pal_pos.os[gp.z] * vec4<f32>(lp2.xyz, 1.0) * lp2.w;
    p += pal_pos.os[gp.w] * vec4<f32>(lp3.xyz, 1.0) * lp3.w;
    if (simulate.x > 0u && inst.divers.y > 0.5) {
        p = pal_pos.os[simulate.y] * vec4<f32>(inst.cloth[simulate.x - 1u].xyz, 1.0);
    }
    return p;
}

// Shadow map (shadows.rs): `view_value.clip` is there the matrix from (x, y, w, 1) to the light's view.
struct SunOutput { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) alpha: f32, @location(2) @interpolate(flat) layer: u32 };
@vertex fn sun_vertex(
    @location(0) lp0: vec4<f32>, @location(1) lp1: vec4<f32>, @location(2) lp2: vec4<f32>, @location(3) lp3: vec4<f32>,
    @location(8) gp: vec4<u32>, @location(10) uv: vec2<f32>, @location(11) ids: vec4<u32>, @location(12) simulate: vec2<u32>,
) -> SunOutput {
    let p = pose(lp0, lp1, lp2, lp3, gp, simulate);
    var alpha = inst.parts_v[ids.x & 63u].state.x;
    // An additive layer (glow) does not stop the light.
    if (ids.z < 32u && inst.colors[ids.z].w > 0.5) { alpha = 0.0; }
    return SunOutput(view.clip * vec4<f32>(p.xy, p.w, 1.0), uv, alpha, ids.z);
}
@fragment fn fragment_sun(s: SunOutput) -> @location(0) vec4<f32> {
    if (textureSample(images, filter_v, s.uv, s.layer).a * 255.0 / 128.0 * s.alpha < 0.5) { discard; }
    return vec4<f32>(1.0);
}
// Where the characters are in the picture: every point that `fragment` draws, even the thin edges of the hair.
@fragment fn fragment_place(s: SunOutput) -> @location(0) vec4<f32> {
    if (min(textureSample(images, filter_v, s.uv, s.layer).a * 255.0 / 128.0, 1.0) * s.alpha * 128.0 < 0.999) { discard; }
    return vec4<f32>(1.0);
}

@vertex fn vertex_v(
    @location(0) lp0: vec4<f32>, @location(1) lp1: vec4<f32>, @location(2) lp2: vec4<f32>, @location(3) lp3: vec4<f32>,
    @location(4) ln0: vec4<f32>, @location(5) ln1: vec4<f32>, @location(6) ln2: vec4<f32>, @location(7) ln3: vec4<f32>,
    @location(8) gp: vec4<u32>, @location(9) gn: vec4<u32>, @location(10) uv: vec2<f32>, @location(11) ids: vec4<u32>, @location(12) simulate: vec2<u32>,
) -> Output {
    var s: Output;
    var p = pose(lp0, lp1, lp2, lp3, gp, simulate);
    // ids.x: part number, bit 7 = two-sided sub-mesh.
    let part_v = ids.x & 63u;
    s.rejection = select(0u, 1u, inst.divers.z > 0.5 && (ids.x & 128u) == 0u);
    if (ids.z < 32u && inst.colors[ids.z].w > 0.5) { s.rejection |= 2u; }
    let alpha = inst.parts_v[part_v].state.x;
    s.state = vec3<f32>(alpha, clamp(1.0 + p.w * view.slope_v.x, view.fog.w, 1.0), sort_du_volume(p));
    p.z += f32(ids.w) * min(DEPTH_STEP * p.w, RELATIVE_STEP);
    // Hidden part: all its triangles leave the visible volume.
    if (alpha <= 0.0) { p = vec4<f32>(2.0, 2.0, 2.0, 1.0); }
    s.position = p;
    s.uv = uv;
    s.layer = ids.z;

    var n = (pal_nor.os[gn.x] * vec4<f32>(ln0.xyz, 0.0)).xyz * ln0.w;
    n += (pal_nor.os[gn.y] * vec4<f32>(ln1.xyz, 0.0)).xyz * ln1.w;
    n += (pal_nor.os[gn.z] * vec4<f32>(ln2.xyz, 0.0)).xyz * ln2.w;
    n += (pal_nor.os[gn.w] * vec4<f32>(ln3.xyz, 0.0)).xyz * ln3.w;
    let length_v = length(n);
    if (length_v > 0.0) { n = n / length_v; }
    let turned = max(n.x * inst.parts_v[part_v].light[0].xyz + n.y * inst.parts_v[part_v].light[1].xyz
        + n.z * inst.parts_v[part_v].light[2].xyz, vec3<f32>(0.0));
    let lum = inst.light[0].rgb * turned.x + inst.light[1].rgb * turned.y + inst.light[2].rgb * turned.z + inst.light[3].rgb;
    // Reflection: direction r = v - coef (n.v) n projected on a frame built around v.
    s.uv_reflection = vec2<f32>(0.0);
    s.reflection = vec3<f32>(0.0);
    if ((ids.x & 64u) != 0u) {
        let v = inst.parts_v[part_v].state.yzw;
        let r = v - n * (inst.divers.w * dot(n, v));
        let side_v = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), v));
        let top = normalize(cross(side_v, v));
        s.uv_reflection = vec2<f32>(dot(side_v, r), dot(top, r)) * inst.reflection.w + vec2<f32>(0.5);
        s.reflection = inst.reflection.rgb / 128.0;
        if (any(inst.reflection.rgb > vec3<f32>(0.0))) { s.rejection |= 4u; }
    }
    // Game vertex colour: code 128 = x1 on the texture (up to x2).
    s.factor = clamp(lum * inst.colors[ids.y].rgb, vec3<f32>(0.0), vec3<f32>(255.0)) / 128.0;
    return s;
}

@fragment fn fragment(s: Output, @builtin(front_facing) front_v: bool) -> @location(0) vec4<f32> {
    let t = textureSample(images, filter_v, s.uv, s.layer);
    let a = clamp(t.a * 255.0 / 128.0, 0.0, 1.0) * s.state.x;
    // Game alpha test: only the integer alpha 0 is rejected. Outside the volume: positive interpolated value over the whole face.
    if (a * 128.0 < 0.999 || s.state.z > 0.0 || ((s.rejection & 1u) != 0u && !front_v)) { discard; }
    // Premultiplied colour: zero alpha at output = addition to the image (game ALPHA 0x48).
    var color = clamp(mix(view.fog.rgb, t.rgb * s.factor, s.state.y), vec3<f32>(0.0), vec3<f32>(1.0)) * a;
    // Second game pass, done here in one go: additive reflection without alpha or fog (PRIM 0x50, ALPHA: Cs x 1 + Cd).
    if ((s.rejection & 4u) != 0u) { color += textureSampleLevel(image_reflection, filter_clamp, s.uv_reflection, 0.0).rgb * s.reflection; }
    return vec4<f32>(color, select(a, 0.0, (s.rejection & 2u) != 0u));
}

// Texture without holes, opaque part, all within the volume, back faces already culled by the tube: same colour as `fragment`.
// Neither `discard` nor blending: the GPU eliminates in advance the pixels that another one will cover.
@fragment fn fragment_full(s: Output) -> @location(0) vec4<f32> {
    let t = textureSample(images, filter_v, s.uv, s.layer);
    var color = clamp(mix(view.fog.rgb, t.rgb * s.factor, s.state.y), vec3<f32>(0.0), vec3<f32>(1.0));
    if ((s.rejection & 4u) != 0u) { color += textureSampleLevel(image_reflection, filter_clamp, s.uv_reflection, 0.0).rgb * s.reflection; }
    return vec4<f32>(color, 1.0);
}

// Projected shadow: the same vertex (flattened palette), opaque solid colour.
@fragment fn fragment_projected(s: Output) -> @location(0) vec4<f32> {
    // Zero alpha: hidden part already out of the volume through the vertex. Game SCANMSK: one line out of two.
    if (s.state.z > 0.0 || (inst.shadow.w > 0.5 && (u32(s.position.y) & 1u) != 0u)) { discard; }
    return vec4<f32>(inst.shadow.rgb, 1.0);
}

// Round shadow: black, opacity interpolated from the centre to the edge.
struct ShadowOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) alpha: f32,
};
@vertex fn shadow_vertex(@location(0) position: vec4<f32>, @location(1) alpha: f32) -> ShadowOutput {
    return ShadowOutput(position, alpha);
}
@fragment fn fragment_shadow(s: ShadowOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, s.alpha);
}
