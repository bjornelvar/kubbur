//! The Metal backend: a CAMetalLayer per window, one pipeline, one atlas texture.
//! What it does around the layer follows wgpu-hal's Metal backend, which this replaced.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{Message, available, msg_send};
use objc2_app_kit::{NSView, NSWindowOcclusionState};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLBlendOperation, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandBufferStatus,
    MTLCommandEncoder, MTLCommandQueue, MTLCompileOptions, MTLCopyAllDevices, MTLCreateSystemDefaultDevice,
    MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion,
    MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLResourceOptions, MTLSize, MTLStorageMode, MTLStoreAction, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage, MTLVertexDescriptor, MTLVertexFormat, MTLVertexStepFunction,
};
use objc2_quartz_core::{CALayer, CAMetalDrawable, CAMetalLayer, CATransaction};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use super::{Quad, surface_extent};
use crate::config::Rgb;

type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Buffer = Retained<ProtocolObject<dyn MTLBuffer>>;
type Commands = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

/// Quad buffers in turn, so the CPU writes one the GPU is not reading. A frame is on the GPU
/// for about a vsync, and two drawables are all the layer gives out, so three is plenty.
const SLOTS: usize = 3;
/// Quads a buffer holds at first; it grows by doubling.
const QUADS: usize = 8192;
/// What `nextDrawable` gives up after one second with nothing to show; this many times in a
/// row and we stop asking until something else asks for a redraw.
const MISSES: u8 = 3;
/// Frames drawn for a window not seen visible yet. One that is just being shown needs its
/// first; a tab restored behind another may never be visible, and would stall as above.
const BLIND: u8 = 2;

struct Slot {
    buffer: Buffer,
    /// The last frame that read the buffer.
    last: Option<Commands>,
}

pub struct Target {
    layer: Retained<CAMetalLayer>,
    /// Kept for its window's occlusion state.
    view: Retained<NSView>,
    width: u32,
    height: u32,
    /// What the layer was last set to: pixels, then size in points and scale of the view's layer.
    applied: Option<[f64; 5]>,
    /// The window has been visible.
    seen: bool,
    /// Frames drawn before that.
    blind: u8,
    misses: u8,
}

pub struct Gpu {
    device: Device,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    atlas: Texture,
    slots: Vec<Slot>,
    next: usize,
}

impl Gpu {
    pub fn new(window: &Arc<Window>, atlas: u32) -> Result<(Self, Target), String> {
        let device = pick_device().ok_or("this Mac has no Metal device")?;
        let queue = device.newCommandQueue().ok_or("could not create a Metal command queue")?;

        let source = NSString::from_str(include_str!("../shader.metal"));
        let library = device
            .newLibraryWithSource_options_error(&source, Some(&MTLCompileOptions::new()))
            .map_err(|e| format!("shader: {}", e.localizedDescription()))?;
        let function = |name: &str| {
            library.newFunctionWithName(&NSString::from_str(name)).ok_or(format!("shader has no {name}"))
        };

        let pipeline = MTLRenderPipelineDescriptor::new();
        pipeline.setVertexFunction(Some(&*function("quad_vertex")?));
        pipeline.setFragmentFunction(Some(&*function("quad_fragment")?));
        pipeline.setVertexDescriptor(Some(&vertex_descriptor()));
        // SAFETY: attachment 0 always exists.
        let color = unsafe { pipeline.colorAttachments().objectAtIndexedSubscript(0) };
        color.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        // Premultiplied alpha.
        color.setBlendingEnabled(true);
        color.setSourceRGBBlendFactor(MTLBlendFactor::One);
        color.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        color.setRgbBlendOperation(MTLBlendOperation::Add);
        color.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        color.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        color.setAlphaBlendOperation(MTLBlendOperation::Add);
        let pipeline = device
            .newRenderPipelineStateWithDescriptor_error(&pipeline)
            .map_err(|e| format!("pipeline: {}", e.localizedDescription()))?;

        let atlas = atlas_texture(&device, atlas).ok_or("could not create the glyph atlas")?;
        let slots = (0..SLOTS)
            .map(|_| quad_buffer(&device, QUADS).map(|buffer| Slot { buffer, last: None }))
            .collect::<Option<Vec<_>>>()
            .ok_or("could not create the quad buffers")?;

        let gpu = Self { device, queue, pipeline, atlas, slots, next: 0 };
        let target = gpu.add_window(window)?;
        Ok((gpu, target))
    }

    pub fn add_window(&self, window: &Arc<Window>) -> Result<Target, String> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().map_err(|e| e.to_string())?.as_raw() else {
            return Err("not an AppKit window".into());
        };
        // SAFETY: winit keeps the view alive for as long as the window we borrow.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        view.setWantsLayer(true);
        // SAFETY: `-[NSView layer]` returns an optional CALayer.
        let root: Option<Retained<CALayer>> = unsafe { msg_send![view, layer] };
        let root = root.ok_or("the window's view has no layer")?;

        // A sublayer: the view's own layer is not ours to turn into a Metal layer.
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&self.device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        // Colours are meant as sRGB and converted for the display, as wgpu had it.
        // SAFETY: the constant is a valid colour space name.
        let srgb = unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) };
        layer.setColorspace(srgb.as_deref());
        layer.setMaximumDrawableCount(2);
        if available!(macos = 10.13) {
            layer.setDisplaySyncEnabled(true);
        }
        root.addSublayer(&layer);

        let size = window.inner_size();
        let (width, height) = surface_extent(size.width, size.height, self.max_texture());
        Ok(Target {
            layer,
            view: view.retain(),
            width,
            height,
            applied: None,
            seen: false,
            blind: 0,
            misses: 0,
        })
    }

    /// The layer follows at the next frame, which a resize always asks for.
    pub fn resize(&self, target: &mut Target, width: u32, height: u32) {
        (target.width, target.height) = surface_extent(width, height, self.max_texture());
    }

    pub fn max_texture(&self) -> u32 {
        // Every M-series GPU, by Apple's Metal feature set tables; the newest do more.
        16384
    }

    /// A new texture: the old one may still be read by frames in flight, and it stays alive
    /// for them. Glyphs are only ever written to space nothing has used since.
    pub fn atlas(&mut self, size: u32) {
        match atlas_texture(&self.device, size) {
            Some(atlas) => self.atlas = atlas,
            None => log::error!("could not create the glyph atlas"),
        }
    }

    pub fn upload(&self, x: u32, y: u32, width: u32, height: u32, pixels: &[u8]) {
        if pixels.len() < (width * height * 4) as usize {
            return;
        }
        let region = MTLRegion {
            origin: MTLOrigin { x: x as usize, y: y as usize, z: 0 },
            size: MTLSize { width: width as usize, height: height as usize, depth: 1 },
        };
        // SAFETY: the pointer is valid for width * height * 4 bytes, checked above.
        unsafe {
            self.atlas.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region,
                0,
                NonNull::new_unchecked(pixels.as_ptr() as *mut c_void),
                width as usize * 4,
            );
        }
    }

    /// Returns false when the frame could not be shown and should be tried again.
    pub fn present(&mut self, target: &mut Target, window: &Arc<Window>, quads: &[Quad], background: Rgb) -> bool {
        // Drawables and encoders are autoreleased; without a pool they pile up.
        autoreleasepool(|_| self.frame(target, window, quads, background))
    }

    fn frame(&mut self, target: &mut Target, window: &Window, quads: &[Quad], background: Rgb) -> bool {
        // A hidden window's drawables can stall for a second each. Nothing to see: the window
        // asks for a redraw when it becomes visible.
        if let Some(ns_window) = target.view.window() {
            if ns_window.occlusionState().contains(NSWindowOcclusionState::Visible) {
                target.seen = true;
            } else if target.seen || target.blind >= BLIND {
                return true;
            } else {
                target.blind += 1;
            }
        }
        // A finished frame may still hold its drawable, and there are only two: let go first.
        for slot in &mut self.slots {
            if slot.last.as_ref().is_some_and(|last| finished(last)) {
                slot.last = None;
            }
        }
        target.sync();
        let Some(drawable) = target.layer.nextDrawable() else {
            target.misses += 1;
            if target.misses < MISSES {
                return false;
            }
            target.misses = 0;
            log::warn!("no drawable for a window");
            return true;
        };
        target.misses = 0;
        let texture = drawable.texture();

        // The buffer is free once the frame that last read it is done.
        let slot = &mut self.slots[self.next];
        self.next = (self.next + 1) % SLOTS;
        if let Some(last) = slot.last.take() {
            last.waitUntilCompleted();
        }
        let bytes = size_of_val(quads);
        if bytes > slot.buffer.length() {
            match quad_buffer(&self.device, quads.len().next_power_of_two()) {
                Some(buffer) => slot.buffer = buffer,
                None => {
                    log::error!("could not grow the quad buffer");
                    return true;
                },
            }
        }
        // SAFETY: the buffer holds at least `bytes`, and no frame reads it now.
        unsafe {
            std::ptr::copy_nonoverlapping(quads.as_ptr().cast::<u8>(), slot.buffer.contents().as_ptr().cast(), bytes)
        };

        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: attachment 0 always exists.
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(&texture));
        color.setLoadAction(MTLLoadAction::Clear);
        color.setStoreAction(MTLStoreAction::Store);
        let [red, green, blue] = background.map(|v| v as f64 / 255.0);
        color.setClearColor(MTLClearColor { red, green, blue, alpha: 1.0 });

        let Some(commands) = self.queue.commandBuffer() else {
            log::error!("could not create a Metal command buffer");
            return true;
        };
        let Some(encoder) = commands.renderCommandEncoderWithDescriptor(&pass) else {
            log::error!("could not create a Metal encoder");
            return true;
        };
        // The size of what is drawn into, whatever the window says.
        let screen = [texture.width() as f32, texture.height() as f32];
        encoder.setRenderPipelineState(&self.pipeline);
        // SAFETY: the bytes are copied by the call; the buffer index 0 is the quads, 1 the size.
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(Some(&slot.buffer), 0, 0);
            encoder.setVertexBytes_length_atIndex(NonNull::from(&screen).cast(), size_of_val(&screen), 1);
        }
        // SAFETY: texture index 0 is the atlas, set before any draw.
        unsafe { encoder.setFragmentTexture_atIndex(Some(&self.atlas), 0) };
        if !quads.is_empty() {
            // SAFETY: a strip of four vertices per quad, one instance each, within the buffer.
            unsafe {
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    quads.len(),
                )
            };
        }
        encoder.endEncoding();
        window.pre_present_notify();
        commands.presentDrawable(ProtocolObject::from_ref(&*drawable));
        commands.commit();
        slot.last = Some(commands);
        true
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

impl Target {
    /// Make the layer cover its view: the size of the view's layer (it tracks the window), its
    /// scale, and a drawable of exactly the pixels we draw. Not animated, or a resize would swim.
    fn sync(&mut self) {
        let Some(root) = self.layer.superlayer() else { return };
        let bounds = root.bounds();
        let scale = root.contentsScale();
        let now = [self.width as f64, self.height as f64, bounds.size.width, bounds.size.height, scale];
        if self.applied == Some(now) {
            return;
        }
        self.applied = Some(now);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), bounds.size));
        self.layer.setContentsScale(scale);
        self.layer.setDrawableSize(CGSize::new(self.width as f64, self.height as f64));
        CATransaction::commit();
    }
}

fn finished(commands: &ProtocolObject<dyn MTLCommandBuffer>) -> bool {
    if commands.status() == MTLCommandBufferStatus::Error {
        let reason = commands.error().map(|e| e.localizedDescription().to_string());
        log::error!("the GPU could not draw a frame: {}", reason.unwrap_or_default());
        return true;
    }
    commands.status() == MTLCommandBufferStatus::Completed
}

/// The GPU that wgpu took for LowPower: the integrated one if there are two, else the default.
fn pick_device() -> Option<Device> {
    MTLCopyAllDevices().iter().find(|device| device.isLowPower()).or_else(|| MTLCreateSystemDefaultDevice())
}

/// A quad, as in `Quad`, is one instance; its fields are the attributes of shader.metal.
fn vertex_descriptor() -> Retained<MTLVertexDescriptor> {
    let descriptor = MTLVertexDescriptor::vertexDescriptor();
    let attributes = descriptor.attributes();
    let fields = [
        (MTLVertexFormat::Float2, 0),
        (MTLVertexFormat::Float2, 8),
        (MTLVertexFormat::Float4, 16),
        (MTLVertexFormat::UChar4Normalized, 32),
        (MTLVertexFormat::UInt, 36),
    ];
    for (index, (format, offset)) in fields.into_iter().enumerate() {
        // SAFETY: indices 0 to 4 are within the 31 attributes a descriptor has.
        unsafe {
            let attribute = attributes.objectAtIndexedSubscript(index);
            attribute.setFormat(format);
            attribute.setOffset(offset);
            attribute.setBufferIndex(0);
        }
    }
    // SAFETY: buffer layout 0 exists; stride and offsets are those of `Quad`.
    unsafe {
        let layout = descriptor.layouts().objectAtIndexedSubscript(0);
        layout.setStride(size_of::<Quad>());
        layout.setStepFunction(MTLVertexStepFunction::PerInstance);
        layout.setStepRate(1);
    }
    descriptor
}

fn atlas_texture(device: &Device, size: u32) -> Option<Texture> {
    // SAFETY: plain descriptor settings.
    let descriptor = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::RGBA8Unorm,
            size as usize,
            size as usize,
            false,
        )
    };
    descriptor.setUsage(MTLTextureUsage::ShaderRead);
    // Works on every Mac; Shared textures are not allowed on all Intel ones.
    descriptor.setStorageMode(MTLStorageMode::Managed);
    device.newTextureWithDescriptor(&descriptor)
}

fn quad_buffer(device: &Device, quads: usize) -> Option<Buffer> {
    // Written by the CPU only, a whole frame at a time: shared memory, write-combined.
    let options = MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined;
    device.newBufferWithLength_options(quads * size_of::<Quad>(), options)
}
