//! The wgpu backend, used where there is no Metal (Linux, for testing).

use std::sync::Arc;

use winit::window::Window;

use super::{Quad, surface_extent};
use crate::config::Rgb;

/// The value of a future that is done at once. wgpu's native backends answer these requests
/// before returning the future, so nothing needs to wake us; if one is not done, give up.
fn now<T>(future: impl std::future::Future<Output = T>) -> Result<T, String> {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(value) => Ok(value),
        std::task::Poll::Pending => Err("the graphics driver did not answer".into()),
    }
}

pub struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Frames in a row that could not be shown.
    failures: u32,
}

pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    bind_group: wgpu::BindGroup,
    screen: wgpu::Buffer,
    vertices: wgpu::Buffer,
    atlas: wgpu::Texture,
}

impl Gpu {
    pub fn new(window: &Arc<Window>, atlas: u32) -> Result<(Self, Target), String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let adapter = now(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?
        .map_err(|e| e.to_string())?;
        let (device, queue) = now(adapter.request_device(&wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?
        .map_err(|e| e.to_string())?;

        // Blend in gamma space, as other terminals do; sRGB blending makes light text look thin.
        let formats = surface.get_capabilities(&adapter).formats;
        let format = formats.iter().copied().find(|f| {
            matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)
        });
        let format = format.or(formats.first().copied()).ok_or("the display offers no usable format")?;

        let shader = device.create_shader_module(wgpu::include_wgsl!("../shader.wgsl"));
        let atlas = atlas_texture(&device, atlas);
        let screen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertices = vertex_buffer(&device, 8192);
        let blend = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("quads"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Quad>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Unorm8x4, 4 => Uint32
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let bind_group = make_bind_group(&device, &pipeline, &screen, &atlas);

        let gpu = Self { instance, adapter, device, queue, pipeline, format, bind_group, screen, vertices, atlas };
        let target = gpu.target(surface, window);
        Ok((gpu, target))
    }

    pub fn add_window(&self, window: &Arc<Window>) -> Result<Target, String> {
        let surface = self.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        Ok(self.target(surface, window))
    }

    fn target(&self, surface: wgpu::Surface<'static>, window: &Window) -> Target {
        let size = window.inner_size();
        let (width, height) = surface_extent(size.width, size.height, self.max_texture());
        let mut config = surface
            .get_default_config(&self.adapter, width, height)
            .expect("every window uses the same GPU");
        config.format = self.format;
        config.view_formats = vec![];
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&self.device, &config);
        Target { surface, config, failures: 0 }
    }

    pub fn resize(&self, target: &mut Target, width: u32, height: u32) {
        (target.config.width, target.config.height) = surface_extent(width, height, self.max_texture());
        target.failures = 0;
        target.surface.configure(&self.device, &target.config);
    }

    pub fn max_texture(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    pub fn atlas(&mut self, size: u32) {
        self.atlas = atlas_texture(&self.device, size);
        self.bind_group = make_bind_group(&self.device, &self.pipeline, &self.screen, &self.atlas);
    }

    pub fn upload(&self, x: u32, y: u32, width: u32, height: u32, pixels: &[u8]) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }

    /// Returns false when the frame could not be shown and should be tried again.
    pub fn present(&mut self, target: &mut Target, window: &Arc<Window>, quads: &[Quad], background: Rgb) -> bool {
        use wgpu::CurrentSurfaceTexture as Current;
        let texture = match target.surface.get_current_texture() {
            Current::Success(texture) => texture,
            Current::Suboptimal(texture) => {
                // The texture must be gone before the surface can be configured again.
                drop(texture);
                target.surface.configure(&self.device, &target.config);
                return !retry(&mut target.failures);
            },
            Current::Outdated => {
                target.surface.configure(&self.device, &target.config);
                return !retry(&mut target.failures);
            },
            Current::Lost => {
                if let Ok(surface) = self.instance.create_surface(window.clone()) {
                    surface.configure(&self.device, &target.config);
                    target.surface = surface;
                }
                return !retry(&mut target.failures);
            },
            Current::Timeout => return !retry(&mut target.failures),
            // Nothing to see; the window asks for a redraw when it is visible again.
            Current::Occluded => return true,
            Current::Validation => {
                crate::error!("could not acquire a frame");
                return true;
            },
        };
        target.failures = 0;

        if quads.len() as u64 * size_of::<Quad>() as u64 > self.vertices.size() {
            self.vertices = vertex_buffer(&self.device, quads.len().next_power_of_two());
        }
        let size = [target.config.width as f32, target.config.height as f32, 0.0, 0.0];
        self.queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&size));
        self.queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(quads));

        let view = texture.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let clear = background.map(|v| v as f64 / 255.0);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: clear[0], g: clear[1], b: clear[2], a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..4, 0..quads.len() as u32);
        }
        self.queue.submit([encoder.finish()]);
        window.pre_present_notify();
        self.queue.present(texture);
        true
    }
}

/// How many times in a row a frame is tried again at once before waiting for the next event.
const MAX_RETRIES: u32 = 8;

/// Whether a frame that could not be shown should be tried again now. A surface that stays
/// unusable (a window beyond what the GPU takes, say) must not turn into a busy loop.
fn retry(failures: &mut u32) -> bool {
    *failures += 1;
    *failures <= MAX_RETRIES
}

fn atlas_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("atlas"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn make_bind_group(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    screen: &wgpu::Buffer,
    atlas: &wgpu::Texture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: screen.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&atlas.create_view(&Default::default())),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&device.create_sampler(&Default::default())),
            },
        ],
    })
}

fn vertex_buffer(device: &wgpu::Device, quads: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quads"),
        size: (quads * size_of::<Quad>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_that_stays_broken_is_not_retried_for_ever() {
        let mut failures = 0;
        assert_eq!((0..100).take_while(|_| retry(&mut failures)).count(), MAX_RETRIES as usize);
    }
}
