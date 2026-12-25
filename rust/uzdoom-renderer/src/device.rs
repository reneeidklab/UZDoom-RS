pub trait GraphicsDevice {
    fn initialize(&mut self) -> Result<(), String>;
    fn shutdown(&mut self);
}