use wgpu::{Adapter, Device, Instance, Queue};

use crate::instance::create_instance;
use crate::adapter::request_adapter;
use crate::device::request_device;

pub struct WgpuRenderer {
    pub instance: Instance,
    pub adapter: Adapter,
    pub device: Device,
    pub queue: Queue,
}

impl WgpuRenderer {
    pub async fn new() -> Result<Self, String> {
        // Initialize wgpu.
        let instance = create_instance();

        // Select GPU.
        let adapter = request_adapter(&instance).await?;

        // Create logical device and command queue.
        let (device, queue) = request_device(&adapter).await?;

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }
}