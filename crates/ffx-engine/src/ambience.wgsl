struct View {
    clip: mat4x4<f32>,      // map world -> clipping space
    fog: vec4<f32>,  // rgb, floor (0..1)
    slope_v: vec4<f32>,       // x: slope per unit of w
    factor: vec4<f32>,     // scene tint: vertex colour * factor + addition
    addition: vec4<f32>,
    reflection: array<vec4<f32>, 2>, // x and z axes of the reflection, in the map world
};
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var filter_v: sampler;

// Object matrix (game row vector stored as is: the shader's column multiplication
// therefore applies p * matrix) and uv scroll (game f98).
struct Object {
    matrix: mat4x4<f32>,
    // xy: uv scroll (mode 5); z: 1 if the game clips the faces of this group; w: weight of the second key (modes 1, 3, 4).
    scrolling: vec4<f32>,
};
@group(2) @binding(0) var<uniform> object: Object;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) mist: f32,
    @location(3) outside: f32, // 1 if the vertex leaves the game's volume
};

// Game volume (yirender: centre 2048, 2048, 2^23; half-widths 1983 pixels and 2^23 - 1), in units of the clipping space.
// Unless asked otherwise (scroll.z), the game culls a whole face if one of its vertices leaves it (walls stuck to the
// camera); otherwise the GPU clips it.
const STRIP: vec2<f32> = vec2<f32>(1983.0 / 256.0, 1983.0 / 208.0);
fn sort_du_volume(p: vec4<f32>) -> f32 {
    if (object.scrolling.z != 0.0) { return 0.0; }
    // Perspective-free view (ground seen from above for the effects): not concerned.
    if (view.clip[0].w == 0.0 && view.clip[1].w == 0.0 && view.clip[2].w == 0.0) { return 0.0; }
    let inside = p.w > 0.0 && all(abs(p.xy) <= STRIP * p.w) && p.z <= p.w && p.z >= 0.0;
    return select(1.0, 0.0, inside);
}

fn project(p: vec3<f32>, uv: vec2<f32>, c: vec4<f32>) -> Output {
    var s: Output;
    s.position = view.clip * (object.matrix * vec4<f32>(p, 1.0));
    s.uv = uv;
    s.color = clamp(c * view.factor + view.addition, vec4<f32>(0.0), vec4<f32>(1.0));
    s.mist = clamp(1.0 + s.position.w * view.slope_v.x, view.fog.w, 1.0);
    s.outside = sort_du_volume(s.position);
    return s;
}

// One entry point per mode of the VU1 kernel (pre-pass): the still scenery reads neither weight nor second key.
@vertex fn vertex_v(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> Output {
    return project(p, uv, c);
}
@vertex fn scroll_vertex(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> Output {
    return project(p, uv + object.scrolling.xy, c);
}
@vertex fn positions_vertex(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) p2: vec3<f32>) -> Output {
    return project(p + (p2 - p) * object.scrolling.w, uv, c);
}
@vertex fn uv_vertex(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) uv2: vec2<f32>) -> Output {
    return project(p, uv + (uv2 - uv) * object.scrolling.w, c);
}
@vertex fn color_vertex(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) c2: vec4<f32>) -> Output {
    return project(p, uv, c + (c2 - c) * object.scrolling.w);
}

// Reflection layer: the image is read where the normal points (stored in place of the uv, see `map_value::fold_value`), seen from the camera.
fn uv_reflection(o: vec2<f32>) -> vec2<f32> {
    var n = vec3<f32>(o, 1.0 - abs(o.x) - abs(o.y));
    if (n.z < 0.0) { n = vec3<f32>((1.0 - abs(o.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), o >= vec2<f32>(0.0)), n.z); }
    let m = (object.matrix * vec4<f32>(normalize(n), 0.0)).xyz;
    return (vec2<f32>(dot(m, view.reflection[0].xyz), dot(m, view.reflection[1].xyz)) + 1.0) * 0.5;
}
@vertex fn reflection_vertex(@location(0) p: vec3<f32>, @location(1) n: vec2<f32>, @location(2) c: vec4<f32>) -> Output {
    return project(p, uv_reflection(n), c);
}
@vertex fn vertex_reflection_positions(@location(0) p: vec3<f32>, @location(1) n: vec2<f32>, @location(2) c: vec4<f32>, @location(3) p2: vec3<f32>) -> Output {
    return project(p + (p2 - p) * object.scrolling.w, uv_reflection(n), c);
}

// Two entry points rather than an `override` constant: under OpenGL ES, wgpu 24 confuses the variants of one entry point.
@fragment fn fragment(s: Output) -> @location(0) vec4<f32> { return tint(s, textureSample(image, filter_v, s.uv), 1.0); }
@fragment fn fragment_mist(s: Output) -> @location(0) vec4<f32> { return tint(s, textureSample(image, filter_v, s.uv), s.mist); }

// Cut-out pictures drawn without blending (crystals, roots): texels that are hardly there would show at full strength, as a dotted rim.
// Only the picture counts: some faces have a faint colour and are drawn in full all the same.
const FAINT: f32 = 0.05;
@fragment fn fragment_cut(s: Output) -> @location(0) vec4<f32> { let t = textureSample(image, filter_v, s.uv); if (t.a < FAINT) { discard; } return tint(s, t, 1.0); }
@fragment fn fragment_cut_mist(s: Output) -> @location(0) vec4<f32> { let t = textureSample(image, filter_v, s.uv); if (t.a < FAINT) { discard; } return tint(s, t, s.mist); }

// Full scenery: no transparent texel and no face outside the volume. Without `discard`, the GPU eliminates hidden pixels in advance.
@fragment fn fragment_full(s: Output) -> @location(0) vec4<f32> { return mixed(s, textureSample(image, filter_v, s.uv), 1.0); }
@fragment fn fragment_full_mist(s: Output) -> @location(0) vec4<f32> { return mixed(s, textureSample(image, filter_v, s.uv), s.mist); }

// The game data encode 1.0 as 128: the texture x colour product is therefore doubled.
fn tint(s: Output, t: vec4<f32>, mist: f32) -> vec4<f32> {
    // Interpolated: positive everywhere in a face of which one vertex is outside.
    if (t.a * s.color.a <= 0.0 || s.outside > 0.0) { discard; }
    return mixed(s, t, mist);
}
fn mixed(s: Output, t: vec4<f32>, mist: f32) -> vec4<f32> {
    let k = 255.0 / 128.0;
    let a = min(t.a * s.color.a * k, 1.0);
    let c = min(t.rgb * s.color.rgb * k, vec3<f32>(1.0));
    return vec4<f32>(mix(view.fog.rgb, c, mist), min(a * k, 1.0));
}
