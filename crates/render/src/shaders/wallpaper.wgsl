// Full-screen wallpaper, scaled to cover the target (cropping, never stretching).

struct Params {
    // uv = screen_uv * scale + offset
    scale: vec2<f32>,
    offset: vec2<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var tex: texture_2d<f32>;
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

/// Zoom in slightly while parallax is on so shifted pixels never reveal the image's
/// edges. Must match text.wgsl.
fn zoom(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(0.5) + (uv - vec2<f32>(0.5)) / (1.0 + 2.0 * scene.strength);
}


struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the whole screen.
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(p.x, 1.0 - p.y);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Depth parallax: nearer pixels shift further with the mouse.
    let uv = shifted(zoom(in.uv) * params.scale + params.offset);
    return textureSample(tex, samp, uv);
}
