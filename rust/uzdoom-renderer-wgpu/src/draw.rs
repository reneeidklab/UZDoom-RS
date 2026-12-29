use wgpu::*;

use crate::scene::Scene;
use crate::model_uniform::ModelUniform;

pub enum DrawOutcome {
    Presented,
    Skipped,
    Reconfigure,
}

pub fn draw_scene(
    device: &Device,
    queue: &Queue,
    surface: &Surface<'_>,
    pipeline: &RenderPipeline,
    scene: &mut Scene,
    depth_view: &TextureView,
    camera_bind_group: &BindGroup,
    light_bind_group: &BindGroup,
) -> DrawOutcome {
    // Atualiza o uniform individual de cada objeto.
    for object in &mut scene.objects {
        let mut uniform = ModelUniform::new();
        uniform.update(object.model.matrix());

        object.model_buffer.update_if_changed(queue, &uniform, &mut object.last_model);

        let color = object.material.base_color.to_array();
        if color != object.last_material_color {
            object.material_buffer.update(queue, &object.material);
            object.last_material_color = color;
        }
    }

    let frame = match surface.get_current_texture() {
        CurrentSurfaceTexture::Success(frame) => frame,

        CurrentSurfaceTexture::Suboptimal(frame) => {
            let view = frame.texture.create_view(
                &TextureViewDescriptor::default()
            );

            render_frame(
                device,
                queue,
                &view,
                depth_view,
                pipeline,
                scene,
                camera_bind_group,
                light_bind_group,
            );

            queue.present(frame);
            return DrawOutcome::Reconfigure;
        }

        CurrentSurfaceTexture::Timeout
        | CurrentSurfaceTexture::Occluded => {
            return DrawOutcome::Skipped;
        }

        CurrentSurfaceTexture::Outdated
        | CurrentSurfaceTexture::Lost => {
            return DrawOutcome::Reconfigure;
        }

        CurrentSurfaceTexture::Validation => {
            eprintln!("UZDoom-RS: Surface validation error!");
            return DrawOutcome::Skipped;
        }
    };

    let view = frame.texture.create_view(
        &TextureViewDescriptor::default()
    );

    render_frame(
        device,
        queue,
        &view,
        depth_view,
        pipeline,
        scene,
        camera_bind_group,
        light_bind_group,
    );

    queue.present(frame);

    DrawOutcome::Presented
}

fn render_frame(
    device: &Device,
    queue: &Queue,
    view: &TextureView,
    depth_view: &TextureView,
    pipeline: &RenderPipeline,
    scene: &Scene,
    camera_bind_group: &BindGroup,
    light_bind_group: &BindGroup,
) {
    let mut encoder = device.create_command_encoder(
        &CommandEncoderDescriptor {
            label: Some("UZDoom-RS Render Encoder"),
        }
    );

    {
        let color_attachments = [Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color {
                    r: 0.05,
                    g: 0.05,
                    b: 0.08,
                    a: 1.0,
                }),
                store: StoreOp::Store,
            },
        })];

        let mut pass = encoder.begin_render_pass(
            &RenderPassDescriptor {
                label: Some("UZDoom-RS Render Pass"),
                color_attachments: &color_attachments,

                depth_stencil_attachment: Some(
                    RenderPassDepthStencilAttachment {
                        view: depth_view,
                        depth_ops: Some(Operations {
                            load: LoadOp::Clear(1.0),
                            store: StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }
                ),

                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }
        );

        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, camera_bind_group, &[]);

        for object in &scene.objects {
            let geometry = &object.mesh.geometry;

            pass.set_bind_group(
                1,
                &object.model_buffer.bind_group,
                &[],
            );

            pass.set_vertex_buffer(
                0,
                geometry.vertex_buffer.slice(..),
            );

            pass.set_index_buffer(
                geometry.index_buffer.slice(..),
                IndexFormat::Uint16,
            );

            pass.set_bind_group(2, &object.material_buffer.bind_group, &[]);

            pass.set_bind_group(
                3,
                &object.texture_bind_group.bind_group,
                &[],
            );

            pass.set_bind_group(
                4,
                light_bind_group,
                &[],
            );

            pass.draw_indexed(
                0..geometry.index_count,
                0,
                0..1,
            );
        }
    }

    queue.submit(Some(encoder.finish()));
}
