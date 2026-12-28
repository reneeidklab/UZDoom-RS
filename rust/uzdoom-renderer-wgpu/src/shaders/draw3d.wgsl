struct DrawUniform {
    model: mat4x4<f32>,
    alpha: vec4<f32>,
    light: vec4<f32>,
    vcolor: vec4<f32>,
    // x: profundidade forçada em 1.0 (glDepthRange(1,1)); y, z: faixa de translucidez (uClipSplit).
    flags: vec4<f32>,
    material: vec4<f32>,
};
struct FrameUniform {
    projection: mat4x4<f32>,
    view: mat4x4<f32>,
    light: vec4<f32>,
    pal: vec4<u32>,
    dynlight: vec4<f32>,
    camera: vec4<f32>,
    // x: altura do plano de clipe (uClipHeight); y: direção (uClipHeightDirection). z, w: sem uso.
    clip: vec4<f32>,
    // uClipLine: linha de portal de linha e de espelho (x, y, z, w).
    clipline: vec4<f32>,
};
@group(0) @binding(0) var<uniform> viewpoint: DrawUniform;
@group(3) @binding(0) var<uniform> frame: FrameUniform;
@group(1) @binding(0) var draw_texture: texture_2d<f32>;
@group(1) @binding(1) var draw_sampler: sampler;
@group(1) @binding(2) var normal_map: texture_2d<f32>;
@group(1) @binding(3) var metallic_map: texture_2d<f32>;
@group(1) @binding(4) var roughness_map: texture_2d<f32>;
@group(1) @binding(5) var ao_map: texture_2d<f32>;
@group(1) @binding(6) var specular_map: texture_2d<f32>;
@group(1) @binding(7) var bright_map: texture_2d<f32>;
@group(1) @binding(8) var glow_map: texture_2d<f32>;
@group(1) @binding(9) var detail_map: texture_2d<f32>;
// Buffer de luzes da engine (FLightBuffer): cabeçalho + 4 vec4 por luz.
@group(2) @binding(0) var<storage, read> lights: array<vec4<f32>>;
// Ossos do modelo (BoneBuffer da engine), só no pipeline de modelo. Equivale a bones[] do GL.
@group(4) @binding(0) var<storage, read> bones: array<mat4x4<f32>>;

struct In { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32> };
struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Profundidade na view (positiva para dentro da tela), igual a pixelpos.w da GL.
    @location(1) depth: f32,
    // Posição no mundo (pixelpos.xyz da GL), usada pelas luzes dinâmicas e pelos recortes.
    @location(2) wpos: vec3<f32>,
    // Normal do vértice no mundo (só desenhos de modelo; ver viewpoint.alpha.z).
    @location(3) normal: vec3<f32>,
};

fn transform_model(position: vec3<f32>, model: mat4x4<f32>) -> Out {
    var o: Out;
    // Divisão homogênea: matrizes projetivas (sombra de luz pontual) precisam dela; as afins ficam com w = 1.
    let world4 = model * vec4<f32>(position, 1.0);
    let safe_w = select(-max(abs(world4.w), 0.000001), max(abs(world4.w), 0.000001), world4.w >= 0.0);
    let world = vec4<f32>(world4.xyz / safe_w, 1.0);
    let eye = frame.view * world4;
    let clip = frame.projection * eye;
    // UZDoom's matrices use OpenGL NDC depth (-1..1); WGPU uses (0..1).
    // Convert after projection, before rasterization/depth testing.
    var z = clip.z * 0.5 + clip.w * 0.5;
    // glDepthRange(1,1): a profundidade do desenho é sempre a mais distante.
    if (viewpoint.flags.x > 0.5) {
        z = clip.w;
    }
    o.position = vec4<f32>(clip.x, clip.y, z, clip.w);
    o.depth = -eye.z / max(abs(world4.w), 0.000001);
    o.wpos = world.xyz;
    return o;
}

fn transform(position: vec3<f32>) -> Out {
    return transform_model(position, viewpoint.model);
}

@vertex fn vs_main(v: In) -> Out {
    var o = transform(v.position);
    o.uv = v.uv;
    return o;
}

struct ModelIn {
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) packed_normal: u32,
    // Buffer 1 (binding de morph): posição e normal do próximo frame.
    @location(3) next_position: vec3<f32>,
    @location(10) next_packed_normal: u32,
    // FModelVertex: boneselector (bytes 36..40) e boneweight (40..44).
    @location(8) bone_selector: vec4<u32>,
    @location(9) bone_weight: vec4<f32>,
};

// Normal empacotada como FModelVertex::SetNormal: x em 0..10, y em 10..20, z em 20..30, com escala 512.
fn unpack_normal(p: u32) -> vec3<f32> {
    let x = bitcast<i32>(p << 22u) >> 22u;
    let y = bitcast<i32>(p << 12u) >> 22u;
    let z = bitcast<i32>(p << 2u) >> 22u;
    return vec3<f32>(f32(x), f32(y), f32(z)) / 512.0;
}
@vertex fn vs_model(v: ModelIn) -> Out {
    // Skinning (ApplyBones do GL): mistura das matrizes dos ossos pelos pesos normalizados.
    var skinned = false;
    var blend = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    let wsum = v.bone_weight.x + v.bone_weight.y + v.bone_weight.z + v.bone_weight.w;
    // flags.w carrega uBoneIndexBase (-1 = sem skinning).
    let bone_base = i32(viewpoint.flags.w);
    if (bone_base >= 0 && wsum > 0.0) {
        let w = v.bone_weight / wsum;
        let b = u32(bone_base);
        blend = w.x * bones[b + v.bone_selector.x]
            + w.y * bones[b + v.bone_selector.y]
            + w.z * bones[b + v.bone_selector.z]
            + w.w * bones[b + v.bone_selector.w];
        skinned = true;
    }

    let t = viewpoint.alpha.y;
    var pos = v.position;
    var nrm = unpack_normal(v.packed_normal);
    if (skinned) {
        // Com ossos a normal só gira, sem morph (como o GL).
        pos = (blend * vec4<f32>(v.position, 1.0)).xyz;
        nrm = mat3x3<f32>(blend[0].xyz, blend[1].xyz, blend[2].xyz) * nrm;
    } else {
        nrm = mix(nrm, unpack_normal(v.next_packed_normal), t);
    }

    // Morph de posição: do ponto (já skinned) até o próximo frame, sem ossos (VERTEX2 do GL).
    let morphed = pos + (v.next_position - pos) * t;
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    var o = transform_model(morphed, model);
    o.uv = v.uv;
    o.normal = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz) * nrm;
    return o;
}

// Limpeza de profundidade e/ou stencil: triângulo de tela cheia em profundidade 1.0. Não usa vértices.
@vertex fn vs_clear(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 1.0, 1.0);
}

@fragment fn fs_clear() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// Equação de colormap do ZDoom (R_ZDoomColormap em main.fp), com o quantizador de
// uPalLightLevels. Devolve o índice de colormap normalizado: 0 = claro, 1 = escuro.
fn zdoom_colormap(light: f32, z: f32) -> f32 {
    let L = light * 255.0;
    let vis = min(frame.light.y / max(z, 0.0001), 24.0 / 32.0);
    let shade = 2.0 - (L + 12.0) / 128.0;
    var colormap = (shade - vis) * 31.0;
    if ((frame.pal.x & 0xffu) != 0u) {
        colormap = floor(colormap) + 0.5;
    }
    return clamp(colormap, 0.0, 31.0) / 32.0;
}

// Atenuação de luz de spot (spotLightAttenuation em main.fp).
fn spot_attenuation(lightpos: vec3<f32>, pos: vec3<f32>, spotdir: vec3<f32>, cos_inner: f32, cos_outer: f32) -> f32 {
    let ldir = normalize(lightpos - pos);
    return smoothstep(cos_outer, cos_inner, dot(ldir, spotdir));
}

// lightContribution de material_normal.fp: uma luz (4 vec4 a partir de i).
fn light_contribution(i: u32, pos: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let lightpos = lights[i];
    let lightcolor = lights[i + 1u];
    let lightspot1 = lights[i + 2u];
    let lightspot2 = lights[i + 3u];

    let dist = distance(lightpos.xyz, pos);
    if (lightpos.w < dist) {
        return vec3<f32>(0.0);
    }

    let ldir = normalize(lightpos.xyz - pos);
    let dotprod = dot(normal, ldir);
    if (dotprod < -0.0001) {
        return vec3<f32>(0.0);
    }

    var attenuation = clamp((lightpos.w - dist) / lightpos.w, 0.0, 1.0);

    if (lightspot1.w == 1.0) {
        attenuation = attenuation * spot_attenuation(lightpos.xyz, pos, lightspot1.xyz, lightspot2.x, lightspot2.y);
    }

    // Bit de sinal = luz atenuada pelo ângulo (sem sombra nesta versão).
    if (lightcolor.a < 0.0) {
        attenuation = attenuation * clamp(dotprod, 0.0, 1.0);
    }

    if (attenuation > 0.0) {
        return lightcolor.rgb * attenuation;
    }
    return vec3<f32>(0.0);
}

fn mapped_normal(n: vec3<f32>, pos: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let dp1 = dpdx(pos);
    let dp2 = dpdy(pos);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let t = cross(dp2, n) * duv1.x + cross(n, dp1) * duv2.x;
    let b = cross(dp2, n) * duv1.y + cross(n, dp1) * duv2.y;
    let scale = max(dot(t, t), dot(b, b));
    var map = textureSample(normal_map, draw_sampler, uv).xyz * (255.0 / 127.0) - vec3<f32>(128.0 / 127.0);
    if (scale < 0.00000001) { return n; }
    map.y = -map.y;
    let result = mat3x3<f32>(t * inverseSqrt(scale), b * inverseSqrt(scale), n) * map;
    return result * inverseSqrt(max(dot(result, result), 0.00000001));
}

fn pbr_light(i: u32, pos: vec3<f32>, n: vec3<f32>, view: vec3<f32>, albedo: vec3<f32>,
             metal: f32, rough: f32) -> vec3<f32> {
    let radiance = light_contribution(i, pos, n);
    let l = normalize(lights[i].xyz - pos);
    let h = normalize(view + l);
    let nv = max(dot(n, view), 0.0);
    let nl = max(dot(n, l), 0.0);
    let nh = max(dot(n, h), 0.0);
    let a2 = pow(rough, 4.0);
    let d = a2 / max(3.14159265 * pow(nh * nh * (a2 - 1.0) + 1.0, 2.0), 0.000001);
    let k = pow(rough + 1.0, 2.0) / 8.0;
    let g = (nv / max(nv * (1.0 - k) + k, 0.0001)) *
            (nl / max(nl * (1.0 - k) + k, 0.0001));
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - clamp(dot(h, view), 0.0, 1.0), 5.0);
    let spec = d * g * fresnel / max(4.0 * nv * nl, 0.001);
    return ((vec3<f32>(1.0) - fresnel) * (1.0 - metal) * albedo / 3.14159265 + spec) * radiance;
}

fn specular_light(i: u32, pos: vec3<f32>, n: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    let halfdir = normalize(view + normalize(lights[i].xyz - pos));
    let power = pow(max(dot(halfdir, n), 0.0), max(viewpoint.light.w * 4.0, 0.0001));
    return light_contribution(i, pos, n) * power * viewpoint.alpha.w;
}

@fragment fn fs_main(v: Out) -> @location(0) vec4<f32> {
    // Normal geométrica pela derivada da posição (os vértices não trazem normal).
    // Derivadas só em fluxo uniforme: calculadas antes de qualquer discard.
    var normal = normalize(cross(dpdx(v.wpos), dpdy(v.wpos)));
    if (dot(normal, frame.camera.xyz - v.wpos) < 0.0) {
        normal = -normal;
    }
    // Desenhos de modelo usam a normal do vértice (sombreamento suave, como o GL).
    // viewpoint.alpha.z = 1 nesses desenhos; mundo e sprites continuam com a derivada.
    if (viewpoint.alpha.z > 0.5 && dot(v.normal, v.normal) > 1e-8) {
        normal = normalize(v.normal);
    }

    let flags = u32(viewpoint.light.z);
    if ((flags & 1u) != 0u) { normal = mapped_normal(normal, v.wpos, v.uv); }
    var texel = textureSample(draw_texture, draw_sampler, v.uv);
    if ((flags & 32u) != 0u) {
        let detail = textureSample(detail_map, draw_sampler, v.uv * viewpoint.material.xy);
        texel = vec4<f32>(texel.rgb * detail.rgb * 2.0, texel.a);
    }
    let view = normalize(frame.camera.xyz - v.wpos);
    var metal = 0.0;
    var rough = 1.0;
    var ao = 1.0;
    if ((flags & 4u) != 0u) {
        metal = textureSample(metallic_map, draw_sampler, v.uv).r;
        rough = clamp(textureSample(roughness_map, draw_sampler, v.uv).r, 0.04, 1.0);
        ao = textureSample(ao_map, draw_sampler, v.uv).r;
    }
    var specular = vec3<f32>(0.0);
    if ((flags & 2u) != 0u) { specular = textureSample(specular_map, draw_sampler, v.uv).rgb; }
    var bright = vec3<f32>(0.0);
    var glow = vec4<f32>(0.0);
    if ((flags & 8u) != 0u) { bright = textureSample(bright_map, draw_sampler, v.uv).rgb; }
    if ((flags & 16u) != 0u) { glow = textureSample(glow_map, draw_sampler, v.uv); }

    // Recortes do GL (main.vp), depois do textureSample para manter o fluxo uniforme.
    // ClipDistance0: plano de altura (espelho plano), senão linha de portal.
    if (frame.clip.y != 0.0) {
        if ((v.wpos.y - frame.clip.x) * frame.clip.y < 0.0) {
            discard;
        }
    } else if (frame.clipline.x > -1000000.0) {
        let d = -((v.wpos.z - frame.clipline.y) * frame.clipline.z + (frame.clipline.x - v.wpos.x) * frame.clipline.w) + 1.0 / 32768.0;
        if (d < 0.0) {
            discard;
        }
    }
    // ClipDistance1/2: faixa de translucidez (uClipSplit).
    if (v.wpos.y < viewpoint.flags.y || v.wpos.y > viewpoint.flags.z) {
        discard;
    }

    // Alpha test: sem isso, texels transparentes escrevem profundidade e recortam o que está atrás.
    if (texel.a < viewpoint.alpha.x) {
        discard;
    }

    // Luz de setor (como GL): vColor x (1 - colormap).
    var lightcol = viewpoint.vcolor.rgb;
    if (viewpoint.light.x >= 0.0) {
        lightcol = lightcol * (1.0 - zdoom_colormap(viewpoint.light.x, v.depth));
    }

    // Luzes dinâmicas (ProcessMaterialLight de material_normal.fp).
    var dyn = frame.dynlight.rgb;
    var addl = vec3<f32>(0.0);
    var spec_light = vec3<f32>(0.0);
    var pbr = vec3<f32>(0.0);
    let albedo = pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    let idx = i32(viewpoint.light.y);
    if (idx >= 0) {
        let hdr = vec4<i32>(lights[u32(idx)]) + vec4<i32>(idx + 1);
        // Moduladas: [x, y); subtrativas: [y, z); aditivas: [z, w).
        if (hdr.z > hdr.x) {
            for (var i = hdr.x; i < hdr.y; i = i + 4) {
                if ((flags & 4u) != 0u) {
                    pbr += pbr_light(u32(i), v.wpos, normal, view, albedo, metal, rough);
                } else {
                    dyn += light_contribution(u32(i), v.wpos, normal);
                    if ((flags & 2u) != 0u) { spec_light += specular_light(u32(i), v.wpos, normal, view); }
                }
            }
            for (var i = hdr.y; i < hdr.z; i = i + 4) {
                if ((flags & 4u) != 0u) {
                    pbr -= pbr_light(u32(i), v.wpos, normal, view, albedo, metal, rough);
                } else {
                    dyn -= light_contribution(u32(i), v.wpos, normal);
                    if ((flags & 2u) != 0u) { spec_light -= specular_light(u32(i), v.wpos, normal, view); }
                }
            }
        }
        if (hdr.w > hdr.z) {
            for (var i = hdr.z; i < hdr.w; i = i + 4) {
                addl = addl + light_contribution(u32(i), v.wpos, normal);
            }
        }
    }

    // Modo padrão da GL: base x clamp(cor + dinâmicas, 0, 1.4); depois aditivas com clamp em 1.
    let base = select(texel.rgb, vec3<f32>(1.0), viewpoint.light.x == -2.0);
    var frag = base * clamp(lightcol + dyn, vec3<f32>(0.0), vec3<f32>(1.4));
    if ((flags & 4u) != 0u) {
        let f0 = mix(vec3<f32>(0.04), albedo, metal);
        let fresnel = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) *
            pow(1.0 - clamp(dot(normal, view), 0.0, 1.0), 5.0);
        let ambient = (vec3<f32>(1.0) - fresnel) * pow(max(lightcol + dyn, vec3<f32>(0.0)), vec3<f32>(2.2)) * albedo * ao;
        frag = pow(max(ambient + pbr, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    } else if ((flags & 2u) != 0u) {
        frag += specular * spec_light;
    }
    frag = clamp(frag + addl, vec3<f32>(0.0), vec3<f32>(1.0));
    frag = min(mix(frag, glow.rgb, glow.a) + bright, vec3<f32>(1.0));
    return vec4<f32>(frag, texel.a * viewpoint.vcolor.a);
}
