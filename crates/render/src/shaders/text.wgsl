// SDF text. Each instance is one glyph quad; shadow and text are separate instances.

struct Screen {
    size: vec2<f32>,
};

struct Instance {
    @location(0) rect: vec4<f32>,   // x, y, w, h in pixels (top-left origin)
    @location(1) uv: vec4<f32>,     // u0, v0, u1, v1
    @location(2) color: vec4<f32>,  // straight (non-premultiplied) RGBA
    @location(3) params: vec4<f32>, // x: softness in SDF units (0 = crisp text), y: 1 = overlay (never hidden by the scene)
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct SceneParams {
    cover_scale: vec2<f32>,
    cover_offset: vec2<f32>,
    text_depth: f32,
    feather: f32,
    enabled: f32,
    strength: f32,
    parallax: vec2<f32>,
    _pad: vec2<f32>,
};

@group(1) @binding(0) var<uniform> scene: SceneParams;
@group(1) @binding(1) var depth_map: texture_2d<f32>;
@group(1) @binding(2) var depth_samp: sampler;
/// Blurred depth: drives the parallax shift only, so it never tears at outlines.
@group(1) @binding(3) var depth_soft: texture_2d<f32>;

/// Image uv the wallpaper shows at `base` after the parallax shift.
/// Must match the other shader.
fn shifted(base: vec2<f32>) -> vec2<f32> {
    let d = textureSampleLevel(depth_soft, depth_samp, base, 0.0).r * scene.enabled;
    return base + scene.parallax * d * scene.cover_scale;
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) softness: f32,
    @location(3) overlay: f32,
};

/// The wallpaper zooms in slightly while parallax is on, so shifted pixels never
/// reveal its edges. Must match wallpaper.wgsl.
fn zoom(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(0.5) + (uv - vec2<f32>(0.5)) / (1.0 + 2.0 * scene.strength);
}


@vertex
fn vs_main(@builtin(vertex_index) i: u32, inst: Instance) -> VsOut {
    // Triangle strip corners: (0,0) (1,0) (0,1) (1,1)
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    // Scene parallax: lyric text moves with its own depth; overlays stay put.
    let shift = -scene.parallax * scene.text_depth * screen.size * (1.0 - inst.params.y);
    let px = inst.rect.xy + corner * inst.rect.zw + shift;
    var out: VsOut;
    out.pos = vec4<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0, 0.0, 1.0);
    out.uv = mix(inst.uv.xy, inst.uv.zw, corner);
    out.color = inst.color;
    out.softness = inst.params.x;
    out.overlay = inst.params.y;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = textureSample(atlas, samp, in.uv).r;
    // Anti-alias over about one screen pixel, widened by softness for shadows/glow.
    let aa = max(fwidth(d) * 0.75, 0.0001) + in.softness;
    var a = smoothstep(0.5 - aa, 0.5 + aa, d) * in.color.a;

    // Scene mode: hide text where the wallpaper is nearer than the text.
    let screen_uv = zoom(in.pos.xy / screen.size);
    // Depth of whatever the wallpaper actually shows at this pixel, parallax included.
    let image_uv = shifted(screen_uv * scene.cover_scale + scene.cover_offset);
    let scene_depth = textureSampleLevel(depth_map, depth_samp, image_uv, 0.0).r;
    let hidden = smoothstep(scene.text_depth - scene.feather, scene.text_depth + scene.feather, scene_depth);
    a = a * (1.0 - hidden * scene.enabled * (1.0 - in.overlay));

    return vec4<f32>(in.color.rgb * a, a);
}
