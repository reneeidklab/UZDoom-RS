#[derive(Debug, Clone, Copy)]
pub enum RenderCommand {
    BeginFrame,
    EndFrame,
    Draw {
        vertex_count: u32,
        instance_count: u32,
    },
}