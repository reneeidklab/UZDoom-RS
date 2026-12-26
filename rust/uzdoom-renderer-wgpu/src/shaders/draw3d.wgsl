struct Viewpoint {
    projection: mat4x4<f32>,           // 0
    view: mat4x4<f32>,                 // 64
    alpha: vec4<f32>,                  // 128: x = limiar de alpha (AlphaFunc)
    model: mat4x4<f32>,                // 144: matriz de modelo do desenho (identidade fora de modelos)
    light: vec4<f32>,                  // 208: x = nível de luz do setor (<0 = sem luz), y = globVis
    pal: vec4<u32>,                    // 224: x = uPalLightLevels
    vcolor: vec4<f32>,                 // 240: cor do vértice (uVertexColor)
};
@group(0) @binding(0) var<uniform> viewpoint: Viewpoint;
@group(1) @binding(0) var draw_texture: texture_2d<f32>;
@group(1) @binding(1) var draw_sampler: sampler;

struct In { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32> };
struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Profundidade na view (positiva para dentro da tela), igual a pixelpos.w da GL.
    @location(1) depth: f32,
};

fn transform(position: vec3<f32>) -> Out {
    var o: Out;
    let eye = viewpoint.view * viewpoint.model * vec4<f32>(position, 1.0);
    let clip = viewpoint.projection * eye;
    // UZDoom's matrices use OpenGL NDC depth (-1..1); WGPU uses (0..1).
    // Convert after projection, before rasterization/depth testing.
    o.position = vec4<f32>(clip.x, clip.y, clip.z * 0.5 + clip.w * 0.5, clip.w);
    o.depth = -eye.z;
    return o;
}

@vertex fn vs_main(v: In) -> Out {
    var o = transform(v.position);
    o.uv = v.uv;
    return o;
}

struct ModelIn { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) packed_normal: u32 };
@vertex fn vs_model(v: ModelIn) -> Out {
    var o = transform(v.position);
    o.uv = v.uv;
    return o;
}

// Equação de colormap do ZDoom (R_ZDoomColormap em main.fp), com o quantizador de
// uPalLightLevels. Devolve o índice de colormap normalizado: 0 = claro, 1 = escuro.
fn zdoom_colormap(light: f32, z: f32) -> f32 {
    let L = light * 255.0;
    let vis = min(viewpoint.light.y / max(z, 0.0001), 24.0 / 32.0);
    let shade = 2.0 - (L + 12.0) / 128.0;
    var colormap = (shade - vis) * 31.0;
    if ((viewpoint.pal.x & 0xffu) != 0u) {
        colormap = floor(colormap) + 0.5;
    }
    return clamp(colormap, 0.0, 31.0) / 32.0;
}

@fragment fn fs_main(v: Out) -> @location(0) vec4<f32> {
    let texel = textureSample(draw_texture, draw_sampler, v.uv);
    // Alpha test: sem isso, texels transparentes escrevem profundidade e recortam o que está atrás.
    if (texel.a < viewpoint.alpha.x) {
        discard;
    }
    // Como o GL: textura x cor do vértice, depois o nível de luz do setor.
    var color = texel.rgb * viewpoint.vcolor.rgb;
    if (viewpoint.light.x >= 0.0) {
        let light = 1.0 - zdoom_colormap(viewpoint.light.x, v.depth);
        color = color * light;
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a * viewpoint.vcolor.a);
}
