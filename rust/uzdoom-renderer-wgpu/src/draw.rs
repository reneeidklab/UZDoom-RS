
use wgpu::*;

use crate::geometry::Geometry;

pub enum DrawOutcome {
    Presented,
    Skipped,
    Reconfigure,
}

pub fn draw_triangle(
    device: &Device,
    queue: &Queue,
    surface: &Surface<'_>,
    pipeline: &RenderPipeline,
    geometry: &Geometry,
    depth_view: &TextureView,
    camera_bind_group: &wgpu::BindGroup,
) -> DrawOutcome {
    let frame = match surface.get_current_texture() {
        CurrentSurfaceTexture::Success(frame) => frame,

        CurrentSurfaceTexture::Suboptimal(frame) => {
            let view = frame.texture.create_view(&TextureViewDescriptor::default());

            render_frame(device, queue, &view, depth_view, pipeline, geometry, camera_bind_group);

            queue.present(frame);
            return DrawOutcome::Reconfigure;
        }

        CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => {
            return DrawOutcome::Skipped;
        }

        CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
            return DrawOutcome::Reconfigure;
        }

        CurrentSurfaceTexture::Validation => {
            eprintln!("UZDoom-RS: Surface validation error!");
            return DrawOutcome::Skipped;
        }
    };

    let view = frame.texture.create_view(&TextureViewDescriptor::default());

    render_frame(device, queue, &view, depth_view, pipeline, geometry, camera_bind_group);

    queue.present(frame);

    DrawOutcome::Presented
}

fn render_frame(
    device: &Device,
    queue: &Queue,
    view: &TextureView,
    depth_view: &TextureView,
    pipeline: &RenderPipeline,
    geometry: &Geometry,
    camera_bind_group: &wgpu::BindGroup,
) {
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("UZDoom-RS Render Encoder"),
    });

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

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("UZDoom-RS Render Pass"),
            color_attachments: &color_attachments,

            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.0),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),

            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, camera_bind_group, &[]);

        pass.set_vertex_buffer(
            0,
            geometry.vertex_buffer.slice(..),
        );

        pass.set_index_buffer(
            geometry.index_buffer.slice(..),
            IndexFormat::Uint16,
        );

        pass.draw_indexed(
            0..geometry.index_count,
            0,
            0..1,
        );
    }

    queue.submit(Some(encoder.finish()));
}