
struct CameraUniform {
    view_projection: mat4x4<f32>,
};

struct ModelUniform {
    model: mat4x4<f32>,
};

struct MaterialUniform {
    base_color: vec4<f32>,
};

struct LightUniform {
    direction: vec4<f32>,
    color: vec4<f32>,
    ambient: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var<uniform> object: ModelUniform;

@group(2) @binding(0)
var<uniform> material: MaterialUniform;

@group(3) @binding(0)
var diffuse_texture: texture_2d<f32>;

@group(3) @binding(1)
var diffuse_sampler: sampler;

@group(4) @binding(0)
var<uniform> light: LightUniform;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) normal: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec3<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;

    let world_position =
        object.model * vec4<f32>(input.position, 1.0);

    output.position =
        camera.view_projection * world_position;

    output.color = input.color;
    output.uv = input.uv;

    output.normal = normalize(
        (object.model * vec4<f32>(input.normal, 0.0)).xyz
    );

    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(
        diffuse_texture,
        diffuse_sampler,
        input.uv
    );

    let normal = normalize(input.normal);

    // Direção da superfície em relação à luz.
    let light_direction = normalize(-light.direction.xyz);

    // Iluminação difusa.
    let diffuse = max(dot(normal, light_direction), 0.0);

    // Iluminação ambiente + difusa.
    let ambient = light.ambient.x;

    let diffuse_color =
        light.color.rgb * diffuse * light.color.w;

    let lighting = vec3<f32>(ambient) + diffuse_color;

    return texel * material.base_color * vec4<f32>(lighting, 1.0);
}
