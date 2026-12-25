use uzdoom_renderer_wgpu::renderer::WgpuRenderer;

fn main() {
    let renderer = pollster::block_on(
        WgpuRenderer::new()
    );

    match renderer {
        Ok(_) => println!("UZDoom-RS: GPU initialized!"),
        Err(error) => eprintln!("Renderer error: {}", error),
    }
}