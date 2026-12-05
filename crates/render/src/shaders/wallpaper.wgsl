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

/// Zoom in slightly while parallax is on so shifted pixels never reveal the image's
/// edges. Must match text.wgsl.
fn zoom(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(0.5) + (uv - vec2<f32>(0.5)) / (1.0 + 2.0 * scene.strength);
}

/// Steep parallax: the image point shown at `base` is the frontmost surface whose own
/// depth shift lands here. Marching near-to-far avoids the "doubled subject" a single
/// lookup gives at depth edges. Must match the other shader.
fn parallax_uv(base: vec2<f32>) -> vec2<f32> {
    let off = scene.parallax * scene.cover_scale;
    if scene.enabled < 0.5 || (off.x == 0.0 && off.y == 0.0) {
        return base;
    }
    let steps = 16;
    var miss = 1.0;
    for (var i = 0; i < steps; i++) {
        let t = 1.0 - f32(i) / f32(steps - 1);
        if textureSampleLevel(depth_map, depth_samp, base + off * t, 0.0).r >= t {
            // Refine between the last miss and this hit so edges don't staircase.
            var hit = t;
            for (var k = 0; k < 5; k++) {
                let m = 0.5 * (hit + miss);
                if textureSampleLevel(depth_map, depth_samp, base + off * m, 0.0).r >= m {
                    hit = m;
                } else {
                    miss = m;
                }
            }
            return base + off * hit;
        }
        miss = t;
    }
    return base;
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
    let uv = parallax_uv(zoom(in.uv) * params.scale + params.offset);
    return textureSample(tex, samp, uv);
}
