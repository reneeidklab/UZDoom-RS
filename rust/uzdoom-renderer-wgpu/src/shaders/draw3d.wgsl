struct Viewpoint {
    projection: mat4x4<f32>,
    view: mat4x4<f32>,
    // x = limiar de alpha (AlphaFunc da engine). Texels abaixo dele são descartados.
    alpha: vec4<f32>,
    // Matriz de modelo do desenho (identidade fora dos modelos). Ordem de coluna, como a GL.
    model: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> viewpoint: Viewpoint;
@group(1) @binding(0) var draw_texture: texture_2d<f32>;
@group(1) @binding(1) var draw_sampler: sampler;
struct In { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32> };
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(v: In) -> Out {
    var o: Out;
    // UZDoom's matrices use OpenGL NDC depth (-1..1); WGPU uses (0..1).
    // Convert after projection, before rasterization/depth testing.
    let clip = viewpoint.projection * viewpoint.view * viewpoint.model * vec4<f32>(v.position, 1.0);
    o.position = vec4<f32>(clip.x, clip.y, clip.z * 0.5 + clip.w * 0.5, clip.w);
    o.uv = v.uv;
    return o;
}
struct ModelIn { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) packed_normal: u32 };
@vertex fn vs_model(v: ModelIn) -> Out {
    var o: Out;
    let clip = viewpoint.projection * viewpoint.view * viewpoint.model * vec4<f32>(v.position, 1.0);
    o.position = vec4<f32>(clip.x, clip.y, clip.z * 0.5 + clip.w * 0.5, clip.w);
    o.uv = v.uv; return o;
}
@fragment fn fs_main(v: Out) -> @location(0) vec4<f32> {
    let color = textureSample(draw_texture, draw_sampler, v.uv);
    // Alpha test: sem isso, texels transparentes escrevem profundidade e recortam o que está atrás.
    if (color.a < viewpoint.alpha.x) {
        discard;
    }
    return color;
}
