use std::sync::Arc;
use std::time::Instant;
use glam::Mat4;

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

use uzdoom_renderer_wgpu::{
    renderer::WgpuRenderer,
    surface::WgpuSurface,
    pipeline::create_pipeline,
    draw::{draw_triangle, DrawOutcome},
    geometry::Geometry,
    vertex::Vertex,
    camera::Camera,
    camera_uniform::{CameraBuffer, CameraUniform},
    pipeline::create_camera_layout,
};

fn create_cube(
    device: &wgpu::Device,
) -> Geometry {
    let vertices = [
        Vertex { position: [-0.8, -0.8,  0.8], color: [1.0, 0.0, 0.0] },
        Vertex { position: [ 0.8, -0.8,  0.8], color: [0.0, 1.0, 0.0] },
        Vertex { position: [ 0.8,  0.8,  0.8], color: [0.0, 0.0, 1.0] },
        Vertex { position: [-0.8,  0.8,  0.8], color: [1.0, 1.0, 0.0] },

        Vertex { position: [-0.8, -0.8, -0.8], color: [1.0, 0.0, 1.0] },
        Vertex { position: [ 0.8, -0.8, -0.8], color: [0.0, 1.0, 1.0] },
        Vertex { position: [ 0.8,  0.8, -0.8], color: [1.0, 1.0, 1.0] },
        Vertex { position: [-0.8,  0.8, -0.8], color: [0.3, 0.3, 0.3] },
    ];

    let indices: [u16; 36] = [
        // Frente
        0, 1, 2, 0, 2, 3,

        // Trás
        5, 4, 7, 5, 7, 6,

        // Esquerda
        4, 0, 3, 4, 3, 7,

        // Direita
        1, 5, 6, 1, 6, 2,

        // Topo
        3, 2, 6, 3, 6, 7,

        // Base
        4, 5, 1, 4, 1, 0,
    ];

    Geometry::new(device, &vertices, &indices)
}

struct TestApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    surface: Option<WgpuSurface>,
    pipeline: Option<wgpu::RenderPipeline>,
    geometry: Option<Geometry>,
    camera: Option<Camera>,
    camera_buffer: Option<CameraBuffer>,
    start_time: Instant,
}

impl TestApp {
    fn new() -> Self {
        Self {
            window: None,
            renderer: None,
            surface: None,
            pipeline: None,
            geometry: None,
            camera: None,
            camera_buffer: None,
            start_time: Instant::now(),
        }
    }
}

impl ApplicationHandler for TestApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("UZDoom-RS Triangle Test")
                        .with_inner_size(
                            winit::dpi::PhysicalSize::new(1280, 720)
                        ),
                )
                .expect("Failed to create window")
        );

        let renderer = pollster::block_on(WgpuRenderer::new())
            .expect("GPU initialization failed");

        let surface = WgpuSurface::new(
            &renderer.instance,
            &renderer.adapter,
            &renderer.device,
            window.clone(),
        )
        .expect("Surface initialization failed");

        let camera_layout = create_camera_layout(&renderer.device);

        let pipeline = create_pipeline(
            &renderer.device,
            surface.config.format,
            &camera_layout,
        );

        let camera = Camera::new(
            surface.config.width,
            surface.config.height,
        );

        let camera_buffer = CameraBuffer::new(
            &renderer.device,
            &camera_layout,
        );

        let mut camera_uniform = CameraUniform::new();

        camera_uniform.update(
            camera.view_projection_matrix(),
        );

        camera_buffer.update(
            &renderer.queue,
            &camera_uniform,
        );

        let vertices = [
            Vertex {
                position: [0.0, 0.5, 0.0],
                color: [1.0, 0.0, 0.0],
            },
            Vertex {
                position: [-0.5, -0.5, 0.0],
                color: [0.0, 1.0, 0.0],
            },
            Vertex {
                position: [0.5, -0.5, 0.0],
                color: [0.0, 0.0, 1.0],
            },
        ];

        let indices: [u16; 3] = [
            0, 1, 2,
        ];

        let geometry = create_cube(&renderer.device);

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.pipeline = Some(pipeline);
        self.geometry = Some(geometry);
        self.camera = Some(camera);
        self.camera_buffer = Some(camera_buffer);

        println!("UZDoom-RS: Triangle renderer initialized!");
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }

            WindowEvent::RedrawRequested => {
                let (
                    Some(renderer),
                    Some(surface),
                    Some(pipeline),
                    Some(geometry),
                    Some(camera),
                    Some(camera_buffer),
                ) = (
                    &self.renderer,
                    &self.surface,
                    &self.pipeline,
                    &self.geometry,
                    &self.camera,
                    &self.camera_buffer,
                )
                else {
                    return;
                };

                let elapsed = self.start_time.elapsed().as_secs_f32();

                let rotation = Mat4::from_rotation_y(elapsed * 0.8)
                    * Mat4::from_rotation_x(elapsed * 0.5);

                let model = rotation;

                let mvp = camera.view_projection_matrix() * model;

                let mut camera_uniform = CameraUniform::new();

                camera_uniform.update(mvp);

                camera_buffer.update(
                    &renderer.queue,
                    &camera_uniform,
                );

                match draw_triangle(
                    &renderer.device,
                    &renderer.queue,
                    &surface.surface,
                    pipeline,
                    geometry,
                    &surface.depth_view,
                    &camera_buffer.bind_group,
                ) {
                    DrawOutcome::Presented => {}
                    DrawOutcome::Skipped => {}
                    DrawOutcome::Reconfigure => {
                        surface.surface.configure(&renderer.device, &surface.config);
                    }
                }
            }

            WindowEvent::Resized(size) => {
                if let (Some(renderer), Some(surface)) =
                    (&self.renderer, &mut self.surface)
                {
                    surface.resize(
                        &renderer.device,
                        size.width,
                        size.height,
                    );

                    if let Some(camera) = &mut self.camera {
                        camera.resize(size.width, size.height);
                    }
                }
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().unwrap();

    let mut app = TestApp::new();

    event_loop.run_app(&mut app).unwrap();
}