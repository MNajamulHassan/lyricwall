// SDF text. Each instance is one glyph quad; shadow and text are separate instances.

struct Screen {
    size: vec2<f32>,
};

struct Instance {
    @location(0) rect: vec4<f32>,   // x, y, w, h in pixels (top-left origin)
    @location(1) uv: vec4<f32>,     // u0, v0, u1, v1
    @location(2) color: vec4<f32>,  // straight (non-premultiplied) RGBA
    @location(3) params: vec4<f32>, // x: softness in SDF units (0 = crisp text)
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) softness: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32, inst: Instance) -> VsOut {
    // Triangle strip corners: (0,0) (1,0) (0,1) (1,1)
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    let px = inst.rect.xy + corner * inst.rect.zw;
    var out: VsOut;
    out.pos = vec4<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0, 0.0, 1.0);
    out.uv = mix(inst.uv.xy, inst.uv.zw, corner);
    out.color = inst.color;
    out.softness = inst.params.x;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = textureSample(atlas, samp, in.uv).r;
    // Anti-alias over about one screen pixel, widened by softness for shadows/glow.
    let aa = max(fwidth(d) * 0.75, 0.0001) + in.softness;
    let a = smoothstep(0.5 - aa, 0.5 + aa, d) * in.color.a;
    return vec4<f32>(in.color.rgb * a, a);
}
