
use std::sync::Arc;
use std::time::Instant;

use glam::{Quat, Vec3, Vec4};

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
        create_material_layout,
        create_texture_layout,
        create_light_layout,
    },
    draw::{draw_scene, DrawOutcome},
    vertex::Vertex,
    camera::Camera,
    camera_uniform::{CameraBuffer, CameraUniform},
    mesh::Mesh,
    model::Model,
    scene::Scene,
    material::Material,
    texture_loader::TextureLoader,
    sampler::Sampler,
    light_uniform::LightUniform,
    light_buffer::LightBuffer,
};

fn create_cube(device: &wgpu::Device) -> Mesh {
    let vertices = [
        // Front (+Z)
        Vertex { position: [-0.8, -0.8,  0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [ 0.0,  0.0,  1.0] },
        Vertex { position: [ 0.8, -0.8,  0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [ 0.0,  0.0,  1.0] },
        Vertex { position: [ 0.8,  0.8,  0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [ 0.0,  0.0,  1.0] },
        Vertex { position: [-0.8,  0.8,  0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [ 0.0,  0.0,  1.0] },

        // Back (-Z)
        Vertex { position: [ 0.8, -0.8, -0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [ 0.0,  0.0, -1.0] },
        Vertex { position: [-0.8, -0.8, -0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [ 0.0,  0.0, -1.0] },
        Vertex { position: [-0.8,  0.8, -0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [ 0.0,  0.0, -1.0] },
        Vertex { position: [ 0.8,  0.8, -0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [ 0.0,  0.0, -1.0] },

        // Left (-X)
        Vertex { position: [-0.8, -0.8, -0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [-1.0,  0.0,  0.0] },
        Vertex { position: [-0.8, -0.8,  0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [-1.0,  0.0,  0.0] },
        Vertex { position: [-0.8,  0.8,  0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [-1.0,  0.0,  0.0] },
        Vertex { position: [-0.8,  0.8, -0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [-1.0,  0.0,  0.0] },

        // Right (+X)
        Vertex { position: [ 0.8, -0.8,  0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [ 1.0,  0.0,  0.0] },
        Vertex { position: [ 0.8, -0.8, -0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [ 1.0,  0.0,  0.0] },
        Vertex { position: [ 0.8,  0.8, -0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [ 1.0,  0.0,  0.0] },
        Vertex { position: [ 0.8,  0.8,  0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [ 1.0,  0.0,  0.0] },

        // Top (+Y)
        Vertex { position: [-0.8,  0.8,  0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [ 0.0,  1.0,  0.0] },
        Vertex { position: [ 0.8,  0.8,  0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [ 0.0,  1.0,  0.0] },
        Vertex { position: [ 0.8,  0.8, -0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [ 0.0,  1.0,  0.0] },
        Vertex { position: [-0.8,  0.8, -0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [ 0.0,  1.0,  0.0] },

        // Bottom (-Y)
        Vertex { position: [-0.8, -0.8, -0.8], color: [1.0; 3], uv: [0.0, 1.0], normal: [ 0.0, -1.0,  0.0] },
        Vertex { position: [ 0.8, -0.8, -0.8], color: [1.0; 3], uv: [1.0, 1.0], normal: [ 0.0, -1.0,  0.0] },
        Vertex { position: [ 0.8, -0.8,  0.8], color: [1.0; 3], uv: [1.0, 0.0], normal: [ 0.0, -1.0,  0.0] },
        Vertex { position: [-0.8, -0.8,  0.8], color: [1.0; 3], uv: [0.0, 0.0], normal: [ 0.0, -1.0,  0.0] },
    ];

    let mut indices = Vec::with_capacity(36);

    for face in 0..6u16 {
        let base = face * 4;

        indices.extend_from_slice(&[
            base, base + 1, base + 2,
            base, base + 2, base + 3,
        ]);
    }

    Mesh::new(device, &vertices, &indices)
}

struct TestApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    surface: Option<WgpuSurface>,
    pipeline: Option<wgpu::RenderPipeline>,
    scene: Option<Scene>,

    model_layout: Option<wgpu::BindGroupLayout>,
    material_layout: Option<wgpu::BindGroupLayout>,

    camera: Option<Camera>,
    camera_buffer: Option<CameraBuffer>,

    start_time: Instant,

    light_buffer: Option<LightBuffer>,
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
            material_layout: None,

            camera: None,
            camera_buffer: None,

            start_time: Instant::now(),

            light_buffer: None,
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
                        .with_title("UZDoom-RS Material Test")
                        .with_inner_size(
                            winit::dpi::PhysicalSize::new(1280, 720),
                        ),
                )
                .expect("Failed to create window")
        );

        // Inicializa o renderer.
        let renderer = pollster::block_on(WgpuRenderer::new())
            .expect("GPU initialization failed");

        // Cria a surface.
        let surface = WgpuSurface::new(
            &renderer.instance,
            &renderer.adapter,
            &renderer.device,
            window.clone(),
        )
        .expect("Surface initialization failed");

        // Cria os layouts.
        let camera_layout = create_camera_layout(&renderer.device);
        let model_layout = create_model_layout(&renderer.device);
        let material_layout = create_material_layout(&renderer.device);
        let texture_layout = create_texture_layout(&renderer.device);
        let light_layout = create_light_layout(&renderer.device);

        // Luz
        let light_uniform = LightUniform::new(
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::ONE,
            1.0,
            0.15,
        );

        let light_buffer = LightBuffer::new(
            &renderer.device,
            &light_layout,
            &light_uniform,
        );

        // Carrega a textura PNG.
        let texture = TextureLoader::load(
            &renderer.device,
            &renderer.queue,
            concat!(env!("CARGO_MANIFEST_DIR"), "/assets/test.png"),
        )
        .expect("Failed to load test texture");

        // Cria o sampler.
        let sampler = Sampler::new(&renderer.device);

        // Cria o pipeline.
        let pipeline = create_pipeline(
            &renderer.device,
            surface.config.format,
            &camera_layout,
            &model_layout,
            &material_layout,
            &texture_layout,
            &light_layout,
        );

        // Cria a câmera.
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

        // Compartilha a mesma geometria entre os três objetos.
        let cube_mesh = Arc::new(create_cube(&renderer.device));

        // Cria os materiais.
        let red_material = Arc::new(
            Material::with_color(Vec4::new(1.0, 0.2, 0.2, 1.0))
        );

        let green_material = Arc::new(
            Material::with_color(Vec4::new(0.2, 1.0, 0.2, 1.0))
        );

        let blue_material = Arc::new(
            Material::with_color(Vec4::new(0.2, 0.4, 1.0, 1.0))
        );

        // Cubo esquerdo.
        let mut left = Model::new();
        left.position = Vec3::new(-2.0, 0.0, 0.0);
        left.scale = Vec3::splat(0.65);

        scene.add(
            &renderer.device,
            &model_layout,
            &material_layout,
            &texture_layout,
            Arc::clone(&cube_mesh),
            left,
            red_material,
            &texture,
            &sampler,
        );

        // Cubo central.
        let mut center = Model::new();
        center.position = Vec3::ZERO;
        center.scale = Vec3::splat(0.8);

        scene.add(
            &renderer.device,
            &model_layout,
            &material_layout,
            &texture_layout,
            Arc::clone(&cube_mesh),
            center,
            green_material,
            &texture,
            &sampler,
        );

        // Cubo direito.
        let mut right = Model::new();
        right.position = Vec3::new(2.0, 0.0, 0.0);
        right.scale = Vec3::splat(0.65);

        scene.add(
            &renderer.device,
            &model_layout,
            &material_layout,
            &texture_layout,
            cube_mesh,
            right,
            blue_material,
            &texture,
            &sampler,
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
        self.material_layout = Some(material_layout);
        self.light_buffer = Some(light_buffer);

        println!("UZDoom-RS: Material renderer initialized!");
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

                // Rotação independente dos objetos.
                for (index, object) in scene.objects.iter_mut().enumerate() {
                    let speed = 0.5 + index as f32 * 0.3;

                    object.model.rotation =
                        Quat::from_rotation_y(elapsed * speed)
                        * Quat::from_rotation_x(elapsed * speed * 0.6);
                }

                // Atualiza a câmera.
                let mut camera_uniform = CameraUniform::new();
                camera_uniform.update(camera.view_projection_matrix());

                camera_buffer.update(
                    &renderer.queue,
                    &camera_uniform,
                );

                // Renderiza a cena.
                match draw_scene(
                    &renderer.device,
                    &renderer.queue,
                    &surface.surface,
                    pipeline,
                    scene,
                    &surface.depth_view,
                    &camera_buffer.bind_group,
                    &self.light_buffer.as_ref().unwrap().bind_group,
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
