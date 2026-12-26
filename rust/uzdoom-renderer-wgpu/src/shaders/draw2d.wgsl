// Shader 2D do backend wgpu.
//
// Vertex: posição (x, y, z) float3, UV float2 e cor RGBA Unorm8x4,
// exatamente o layout de F2DDrawer::TwoDVertex (stride 24).
// A projeção vem do primeiro campo de HWViewpointUniforms (ortho 2D),
// armazenado em ordem de coluna, como o GLSL da UZDoom.

struct Viewpoint {
    projection: mat4x4<f32>,
    view: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> viewpoint: Viewpoint;

@group(1) @binding(0)
var draw_texture: texture_2d<f32>;

@group(1) @binding(1)
var draw_sampler: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(input: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = viewpoint.projection * vec4<f32>(input.position.x, input.position.y, 0.0, 1.0);
    out.uv = input.uv;
    out.color = input.color;
    return out;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    return textureSample(draw_texture, draw_sampler, input.uv) * input.color;
}
