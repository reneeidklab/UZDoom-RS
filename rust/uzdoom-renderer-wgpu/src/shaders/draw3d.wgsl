struct Viewpoint { projection: mat4x4<f32>, view: mat4x4<f32>, };
@group(0) @binding(0) var<uniform> viewpoint: Viewpoint;
@group(1) @binding(0) var draw_texture: texture_2d<f32>;
@group(1) @binding(1) var draw_sampler: sampler;
struct In { @location(0) position: vec3<f32>, @location(1) uv: vec2<f32> };
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(v: In) -> Out { var o: Out; o.position = viewpoint.projection * viewpoint.view * vec4<f32>(v.position, 1.0); o.uv = v.uv; return o; }
@fragment fn fs_main(v: Out) -> @location(0) vec4<f32> { return textureSample(draw_texture, draw_sampler, v.uv); }
