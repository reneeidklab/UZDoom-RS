use std::sync::Arc;
use std::time::Instant;

use glam::{Quat, Vec3};

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

use uzdoom_renderer_wgpu::{
    renderer::WgpuRenderer,
    surface::WgpuSurface,
    pipeline::{
        create_pipeline,
        create_camera_layout,
        create_model_layout,
    },
    draw::{draw_scene, DrawOutcome},
    vertex::Vertex,
    camera::Camera,
    camera_uniform::{CameraBuffer, CameraUniform},
    mesh::Mesh,
    model::Model,
    scene::Scene,
};

fn create_cube(device: &wgpu::Device) -> Mesh {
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
        0, 1, 2, 0, 2, 3,
        5, 4, 7, 5, 7, 6,
        4, 0, 3, 4, 3, 7,
        1, 5, 6, 1, 6, 2,
        3, 2, 6, 3, 6, 7,
        4, 5, 1, 4, 1, 0,
    ];

    Mesh::new(device, &vertices, &indices)
}

struct TestApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    surface: Option<WgpuSurface>,
    pipeline: Option<wgpu::RenderPipeline>,
    scene: Option<Scene>,
    model_layout: Option<wgpu::BindGroupLayout>,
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
            scene: None,
            model_layout: None,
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
                        .with_title("UZDoom-RS Scene Test")
                        .with_inner_size(winit::dpi::PhysicalSize::new(1280, 720)),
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
        let model_layout = create_model_layout(&renderer.device);

        let pipeline = create_pipeline(
            &renderer.device,
            surface.config.format,
            &camera_layout,
            &model_layout,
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
        camera_uniform.update(camera.view_projection_matrix());

        camera_buffer.update(
            &renderer.queue,
            &camera_uniform,
        );

        // Cria a cena.
        let mut scene = Scene::new();

        // Cria a geometria uma única vez.
        let cube_mesh = Arc::new(create_cube(&renderer.device));

        // Cubo esquerdo.
        let mut left = Model::new();
        left.position = Vec3::new(-2.0, 0.0, 0.0);
        left.scale = Vec3::splat(0.65);

        scene.add(
            &renderer.device,
            &model_layout,
            Arc::clone(&cube_mesh),
            left,
        );

        // Cubo central.
        let mut center = Model::new();
        center.position = Vec3::ZERO;
        center.scale = Vec3::splat(0.8);

        scene.add(
            &renderer.device,
            &model_layout,
            Arc::clone(&cube_mesh),
            center,
        );

        // Cubo direito.
        let mut right = Model::new();
        right.position = Vec3::new(2.0, 0.0, 0.0);
        right.scale = Vec3::splat(0.65);

        scene.add(
            &renderer.device,
            &model_layout,
            cube_mesh,
            right,
        );

        // Armazena os recursos.
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.pipeline = Some(pipeline);
        self.camera = Some(camera);
        self.camera_buffer = Some(camera_buffer);
        self.scene = Some(scene);
        self.model_layout = Some(model_layout);

        println!("UZDoom-RS: Scene renderer initialized!");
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
                    Some(camera),
                    Some(camera_buffer),
                    Some(scene),
                ) = (
                    &self.renderer,
                    &self.surface,
                    &self.pipeline,
                    &self.camera,
                    &self.camera_buffer,
                    &mut self.scene,
                )
                else {
                    return;
                };

                let elapsed = self.start_time.elapsed().as_secs_f32();

                // Rotação independente dos três objetos.
                for (index, object) in scene.objects.iter_mut().enumerate() {
                    let speed = 0.5 + index as f32 * 0.3;

                    object.model.rotation = Quat::from_rotation_y(elapsed * speed)
                        * Quat::from_rotation_x(elapsed * speed * 0.6);
                }

                // Atualiza somente a câmera.
                let mut camera_uniform = CameraUniform::new();

                camera_uniform.update(camera.view_projection_matrix());

                camera_buffer.update(
                    &renderer.queue,
                    &camera_uniform,
                );

                match draw_scene(
                    &renderer.device,
                    &renderer.queue,
                    &surface.surface,
                    pipeline,
                    scene,
                    &surface.depth_view,
                    &camera_buffer.bind_group,
                ) {
                    DrawOutcome::Presented => {}
                    DrawOutcome::Skipped => {}
                    DrawOutcome::Reconfigure => {
                        surface.surface.configure(
                            &renderer.device,
                            &surface.config,
                        );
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