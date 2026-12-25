use std::sync::Arc;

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
};

struct TestApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    surface: Option<WgpuSurface>,
    pipeline: Option<wgpu::RenderPipeline>,
    geometry: Option<Geometry>,
}

impl TestApp {
    fn new() -> Self {
        Self {
            window: None,
            renderer: None,
            surface: None,
            pipeline: None,
            geometry: None,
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

        let pipeline = create_pipeline(
            &renderer.device,
            surface.config.format,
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

        let geometry = Geometry::new(
            &renderer.device,
            &vertices,
            &indices,
        );

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.pipeline = Some(pipeline);
        self.geometry = Some(geometry);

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
                ) = (
                    &self.renderer,
                    &self.surface,
                    &self.pipeline,
                    &self.geometry,
                )
                else {
                    return;
                };

                match draw_triangle(
                    &renderer.device,
                    &renderer.queue,
                    &surface.surface,
                    pipeline,
                    geometry,
                    &surface.depth_view,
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