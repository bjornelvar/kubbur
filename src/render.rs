//! GPU drawing: one pipeline, one glyph atlas, shared by every window.

use std::collections::HashMap;
use std::sync::Arc;

use crossfont::{
    BitmapBuffer, Error as FontError, FontDesc, FontKey, GlyphKey, Rasterize, RasterizedGlyph,
    Rasterizer, Size, Slant, Style, Weight,
};
use unicode_width::UnicodeWidthChar;
use winit::window::Window;

use crate::config::{Font, Rgb};

const ATLAS: u32 = 1024;
/// The atlas doubles when a screenful does not fit, up to this or what the GPU allows.
const MAX_ATLAS: u32 = 4096;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Quad {
    pos: [f32; 2],
    size: [f32; 2],
    uv: [f32; 4],
    color: [u8; 4],
    kind: u32,
}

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

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Face {
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Copy)]
struct Glyph {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    uv: [f32; 4],
    colored: bool,
    /// The font's stand-in box, not the character.
    missing: bool,
}

/// A font at one pixel size. Windows on different displays use different ones.
#[derive(Clone, Copy)]
pub struct Metrics {
    size: Size,
    keys: [FontKey; 4],
    pub cell_width: f32,
    pub cell_height: f32,
    descent: f32,
    underline: f32,
    strikeout: f32,
    pub stroke: f32,
}

struct Shelf {
    x: u32,
    y: u32,
    height: u32,
}

/// Quads for one frame, painted in the order they were added.
#[derive(Default)]
pub struct Frame {
    quads: Vec<Quad>,
    /// Fills the window before anything else is drawn.
    pub background: Rgb,
}

impl Frame {
    pub fn clear(&mut self) {
        self.quads.clear();
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb, alpha: f32) {
        let color = [color[0], color[1], color[2], (alpha * 255.0) as u8];
        self.quads.push(Quad { pos: [x, y], size: [w, h], uv: [0.0; 4], color, kind: 0 });
    }
}

pub struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Frames in a row that could not be shown.
    failures: u32,
}

pub struct Renderer {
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
    atlas_size: u32,
    max_atlas: u32,
    /// Configuring a surface larger than this is a fatal wgpu error.
    max_surface: u32,
    shelf: Shelf,
    atlas_full: bool,
    glyphs: HashMap<(char, FontKey, Size), Option<Glyph>>,
    rasterizer: Rasterizer,
    fonts: HashMap<Size, Metrics>,
    font: Font,
}

impl Renderer {
    pub fn new(window: Arc<Window>, font: Font) -> Result<(Self, Target), String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::METAL | wgpu::Backends::VULKAN;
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

        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let atlas = atlas_texture(&device, ATLAS);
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

        let max_surface = device.limits().max_texture_dimension_2d;
        let max_atlas = MAX_ATLAS.min(max_surface).max(ATLAS);
        let renderer = Self {
            instance,
            adapter,
            device,
            queue,
            pipeline,
            format,
            bind_group,
            screen,
            vertices,
            atlas,
            atlas_size: ATLAS,
            max_atlas,
            max_surface,
            shelf: Shelf { x: 0, y: 0, height: 0 },
            atlas_full: false,
            glyphs: HashMap::new(),
            rasterizer: Rasterizer::new().map_err(|e| e.to_string())?,
            fonts: HashMap::new(),
            font,
        };
        let target = renderer.target(surface, &window);
        Ok((renderer, target))
    }

    pub fn add_window(&self, window: &Arc<Window>) -> Result<Target, String> {
        let surface = self.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        Ok(self.target(surface, window))
    }

    fn target(&self, surface: wgpu::Surface<'static>, window: &Window) -> Target {
        let size = window.inner_size();
        let (width, height) = surface_extent(size.width, size.height, self.max_surface);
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
        (target.config.width, target.config.height) = surface_extent(width, height, self.max_surface);
        target.failures = 0;
        target.surface.configure(&self.device, &target.config);
    }

    /// The largest width or height a window can be drawn at.
    pub fn max_surface(&self) -> u32 {
        self.max_surface
    }

    pub fn set_font(&mut self, font: Font) {
        if font != self.font {
            self.font = font;
            self.fonts.clear();
            self.reset_atlas();
        }
    }

    /// Load (or look up) the font for a point size on a display.
    pub fn metrics(&mut self, points: f32, scale: f64) -> Result<Metrics, String> {
        let size = Size::new(points).scale(scale as f32);
        if let Some(metrics) = self.fonts.get(&size) {
            return Ok(*metrics);
        }
        let family = self.font.family.clone();
        let mut load = |bold, italic| {
            // By name first: with every weight of a family installed, CoreText may list Thin
            // before Regular, and that is not bold either.
            #[cfg(target_os = "macos")]
            {
                let name = ["Regular", "Bold", "Italic", "Bold Italic"][bold as usize + 2 * italic as usize];
                if let Ok(key) = self.rasterizer.load_font(&FontDesc::new(family.clone(), Style::Specific(name.into())), size) {
                    return Ok(key);
                }
            }
            let style = Style::Description {
                slant: if italic { Slant::Italic } else { Slant::Normal },
                weight: if bold { Weight::Bold } else { Weight::Normal },
            };
            self.rasterizer.load_font(&FontDesc::new(family.clone(), style), size)
        };
        let regular = load(false, false).map_err(|e| format!("font \"{family}\": {e}"))?;
        let keys = [
            regular,
            load(true, false).unwrap_or(regular),
            load(false, true).unwrap_or(regular),
            load(true, true).unwrap_or(regular),
        ];
        // Metrics are only available once a glyph has been loaded.
        let _ = self.rasterizer.get_glyph(GlyphKey { character: 'm', font_key: regular, size });
        let m = self.rasterizer.metrics(regular, size).map_err(|e| e.to_string())?;
        let metrics = Metrics {
            size,
            keys,
            cell_width: (m.average_advance as f32).floor().max(1.0),
            cell_height: (m.line_height as f32).ceil().max(1.0),
            descent: m.descent,
            underline: m.underline_position,
            strikeout: m.strikeout_position,
            stroke: m.underline_thickness.round().max(1.0),
        };
        self.fonts.insert(size, metrics);
        Ok(metrics)
    }

    #[allow(clippy::too_many_arguments)]
    /// Draw a character with its cell's top-left corner at (x, y).
    pub fn glyph(&mut self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, c: char, face: Face, color: Rgb, alpha: f32) {
        self.draw(frame, m, x, y, c, face, color, alpha, false);
    }

    #[allow(clippy::too_many_arguments)]
    /// Draw a combining character over its base. One the font lacks is left out: the
    /// stand-in box would cover the base character.
    pub fn mark(&mut self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, c: char, face: Face, color: Rgb, alpha: f32) {
        self.draw(frame, m, x, y, c, face, color, alpha, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, c: char, face: Face, color: Rgb, alpha: f32, skip_missing: bool) {
        if c == ' ' || block_element(frame, m, x, y, c, color, alpha) {
            return;
        }
        let key = (c, m.keys[face.bold as usize + 2 * face.italic as usize], m.size);
        let glyph = match self.glyphs.get(&key) {
            Some(glyph) => *glyph,
            None => {
                let glyph = self.rasterize(key);
                if !self.atlas_full {
                    self.glyphs.insert(key, glyph);
                }
                glyph
            },
        };
        let Some(g) = glyph.filter(|g| !(skip_missing && g.missing)) else { return };
        frame.quads.push(Quad {
            pos: [x + g.left, y + m.cell_height + m.descent - g.top],
            size: [g.width, g.height],
            uv: g.uv,
            color: [color[0], color[1], color[2], (alpha * 255.0) as u8],
            kind: if g.colored { 2 } else { 1 },
        });
    }

    #[allow(clippy::too_many_arguments)]
    /// Draw UI text on the cell grid, cut off at `columns`. Returns columns used.
    pub fn text(&mut self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, text: &str, columns: usize, color: Rgb) -> usize {
        let mut column = 0;
        for c in text.chars() {
            let c = if c.is_control() { ' ' } else { c };
            let width = c.width().unwrap_or(0);
            if column + width > columns {
                break;
            }
            self.glyph(frame, m, x + column as f32 * m.cell_width, y, c, Face::default(), color, 1.0);
            column += width;
        }
        column
    }

    pub fn underline(&self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, w: f32, color: Rgb) {
        let top = (y + m.cell_height + m.descent - m.underline).min(y + m.cell_height - m.stroke);
        frame.rect(x, top.round(), w, m.stroke, color, 1.0);
    }

    pub fn strikeout(&self, frame: &mut Frame, m: &Metrics, x: f32, y: f32, w: f32, color: Rgb) {
        frame.rect(x, (y + m.cell_height + m.descent - m.strikeout).round(), w, m.stroke, color, 1.0);
    }

    fn rasterize(&mut self, (character, font_key, size): (char, FontKey, Size)) -> Option<Glyph> {
        let (image, missing) = match self.rasterizer.get_glyph(GlyphKey { character, font_key, size }) {
            Ok(image) => (image, false),
            Err(FontError::MissingGlyph(image)) => (image, true),
            Err(_) => return None,
        };
        let (width, height) = (image.width.max(0) as u32, image.height.max(0) as u32);
        if width == 0 || height == 0 || width > self.atlas_size || height > self.atlas_size {
            return None;
        }
        let Some((x, y)) = self.allocate(width, height) else {
            self.atlas_full = true;
            return None;
        };
        let (pixels, colored) = rgba(&image);
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let at = |v: u32| v as f32 / self.atlas_size as f32;
        Some(Glyph {
            left: image.left as f32,
            top: image.top as f32,
            width: width as f32,
            height: height as f32,
            uv: [at(x), at(y), at(x + width), at(y + height)],
            colored,
            missing,
        })
    }

    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let shelf = &mut self.shelf;
        if shelf.x + width > self.atlas_size {
            *shelf = Shelf { x: 0, y: shelf.y + shelf.height, height: 0 };
        }
        if shelf.y + height > self.atlas_size {
            return None;
        }
        let spot = (shelf.x, shelf.y);
        shelf.x += width + 1;
        shelf.height = shelf.height.max(height + 1);
        Some(spot)
    }

    fn reset_atlas(&mut self) {
        self.glyphs.clear();
        self.shelf = Shelf { x: 0, y: 0, height: 0 };
        self.atlas_full = false;
    }

    /// True when the last frame ran out of glyph space and should be built again. Starts
    /// over with an empty atlas, which is enough when it had filled up over time. `grow`
    /// also doubles it, for a screen that does not fit even then.
    pub fn recover_atlas(&mut self, grow: bool) -> bool {
        let full = self.atlas_full && (!grow || self.atlas_size < self.max_atlas);
        if full {
            if grow {
                self.atlas_size = (self.atlas_size * 2).min(self.max_atlas);
                self.atlas = atlas_texture(&self.device, self.atlas_size);
                self.bind_group = make_bind_group(&self.device, &self.pipeline, &self.screen, &self.atlas);
            }
            self.reset_atlas();
        }
        full
    }

    /// Returns false when the frame could not be shown and should be tried again.
    pub fn present(&mut self, target: &mut Target, window: &Arc<Window>, frame: &Frame) -> bool {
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
                log::error!("could not acquire a frame");
                return true;
            },
        };
        target.failures = 0;

        if frame.quads.len() as u64 * size_of::<Quad>() as u64 > self.vertices.size() {
            self.vertices = vertex_buffer(&self.device, frame.quads.len().next_power_of_two());
        }
        let size = [target.config.width as f32, target.config.height as f32, 0.0, 0.0];
        self.queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&size));
        self.queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&frame.quads));

        let view = texture.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let clear = frame.background.map(|v| v as f64 / 255.0);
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
            pass.draw(0..4, 0..frame.quads.len() as u32);
        }
        self.queue.submit([encoder.finish()]);
        window.pre_present_notify();
        self.queue.present(texture);
        true
    }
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

/// How many times in a row a frame is tried again at once before waiting for the next event.
const MAX_RETRIES: u32 = 8;

/// Whether a frame that could not be shown should be tried again now. A surface that stays
/// unusable (a window beyond what the GPU takes, say) must not turn into a busy loop.
fn retry(failures: &mut u32) -> bool {
    *failures += 1;
    *failures <= MAX_RETRIES
}

/// The size to configure a surface with: not empty, and not beyond what the GPU can make.
fn surface_extent(width: u32, height: u32, max: u32) -> (u32, u32) {
    (width.clamp(1, max), height.clamp(1, max))
}

/// Masks go into the alpha channel; colour glyphs are already premultiplied.
fn rgba(image: &RasterizedGlyph) -> (Vec<u8>, bool) {
    match &image.buffer {
        BitmapBuffer::Rgb(rgb) => {
            let pixels = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [255, 255, 255, ((p[0] as u16 + p[1] as u16 + p[2] as u16) / 3) as u8])
                .collect();
            (pixels, false)
        },
        BitmapBuffer::Rgba(rgba) => (rgba.clone(), true),
    }
}

/// Block elements are drawn as rectangles so they join up without seams.
fn block_element(frame: &mut Frame, m: &Metrics, x: f32, y: f32, c: char, color: Rgb, alpha: f32) -> bool {
    let (w, h) = (m.cell_width, m.cell_height);
    let mut part = |l: f32, t: f32, r: f32, b: f32, a: f32| {
        let (l, t, r, b) = ((l * w).round(), (t * h).round(), (r * w).round(), (b * h).round());
        frame.rect(x + l, y + t, r - l, b - t, color, alpha * a);
    };
    match c {
        '▀' => part(0.0, 0.0, 1.0, 0.5, 1.0),
        '▁'..='█' => part(0.0, 1.0 - (c as u32 - 0x2580) as f32 / 8.0, 1.0, 1.0, 1.0),
        '▉'..='▏' => part(0.0, 0.0, (0x2590 - c as u32) as f32 / 8.0, 1.0, 1.0),
        '▐' => part(0.5, 0.0, 1.0, 1.0, 1.0),
        '░' => part(0.0, 0.0, 1.0, 1.0, 0.25),
        '▒' => part(0.0, 0.0, 1.0, 1.0, 0.5),
        '▓' => part(0.0, 0.0, 1.0, 1.0, 0.75),
        '▔' => part(0.0, 0.0, 1.0, 0.125, 1.0),
        '▕' => part(0.875, 0.0, 1.0, 1.0, 1.0),
        '▖'..='▟' => {
            // Which quadrants are filled: upper left, upper right, lower left, lower right.
            let filled = [
                0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111u8,
            ][(c as u32 - 0x2596) as usize];
            for (bit, l, t) in [(8, 0.0, 0.0), (4, 0.5, 0.0), (2, 0.0, 0.5), (1, 0.5, 0.5)] {
                if filled & bit != 0 {
                    part(l, t, l + 0.5, t + 0.5, 1.0);
                }
            }
        },
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_that_stays_broken_is_not_retried_for_ever() {
        let mut failures = 0;
        assert_eq!((0..100).take_while(|_| retry(&mut failures)).count(), MAX_RETRIES as usize);
    }

    #[test]
    fn surface_stays_within_the_gpu_limit() {
        assert_eq!(surface_extent(8820, 5012, 8192), (8192, 5012));
        assert_eq!(surface_extent(100, 20000, 8192), (100, 8192));
        assert_eq!(surface_extent(0, 0, 8192), (1, 1));
        assert_eq!(surface_extent(800, 600, 8192), (800, 600));
    }
}
