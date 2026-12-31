//! The Metal backend: a CAMetalLayer per window, one pipeline, one atlas texture.
//! What it does around the layer follows wgpu-hal's Metal backend, which this replaced.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;

use winit::window::Window;

use super::{Quad, surface_extent};
use crate::config::Rgb;
use crate::objc::{Arg, Id, Obj, Point, Rect, Size, class, list, msg, pool, selector, string, text};

// What the constants of Metal's are.
const BGRA8_UNORM: usize = 80;
const RGBA8_UNORM: usize = 70;
const ONE: usize = 1;
const ONE_MINUS_SOURCE_ALPHA: usize = 5;
const ADD: usize = 0;
const CLEAR: usize = 2;
const STORE: usize = 1;
const TRIANGLE_STRIP: usize = 4;
const PER_INSTANCE: usize = 2;
const FLOAT2: usize = 29;
const FLOAT4: usize = 31;
const UCHAR4_NORMALIZED: usize = 9;
const UINT: usize = 36;
const SHADER_READ: usize = 1;
const STORAGE_MANAGED: usize = 1;
/// MTLResourceStorageModeShared, which is 0, and MTLResourceCPUCacheModeWriteCombined.
const SHARED_WRITE_COMBINED: usize = 1;
const COMPLETED: usize = 4;
const FAILED: usize = 5;
/// NSWindowOcclusionStateVisible
const VISIBLE: usize = 1 << 1;

/// Where in a texture, and how much of it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Region {
    origin: [usize; 3],
    size: [usize; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClearColor {
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
}

impl Arg for Region {
    type Raw = Self;
    fn raw(&self) -> Self {
        *self
    }
}

impl Arg for ClearColor {
    type Raw = Self;
    fn raw(&self) -> Self {
        *self
    }
}

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCopyAllDevices() -> Id;
    fn MTLCreateSystemDefaultDevice() -> Id;
}

// CAMetalLayer and CATransaction are looked up by name.
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: Id;
    fn CGColorSpaceCreateWithName(name: Id) -> Id;
}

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
    buffer: Obj,
    /// The last frame that read the buffer.
    last: Option<Obj>,
}

pub struct Target {
    layer: Obj,
    /// Kept for its window's occlusion state.
    view: Obj,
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
    device: Obj,
    queue: Obj,
    pipeline: Obj,
    atlas: Obj,
    slots: Vec<Slot>,
    next: usize,
}

impl Gpu {
    pub fn new(window: &Arc<Window>, atlas: u32) -> Result<(Self, Target), String> {
        let device = pick_device().ok_or("this Mac has no Metal device")?;
        // SAFETY: as documented. What fails says so with an error and no result.
        let (queue, pipeline) = unsafe {
            let queue = Obj::own(msg![&device, c"newCommandQueue"]).ok_or("could not create a Metal command queue")?;

            let source = string(include_str!("../shader.metal"));
            let mut error: Id = null_mut();
            let library = msg![&device, c"newLibraryWithSource:options:error:", &source, None::<&Obj>, &raw mut error];
            let library = Obj::own(library).ok_or_else(|| format!("shader: {}", reason(error)))?;
            let function = |name: &str| {
                Obj::own(msg![&library, c"newFunctionWithName:", string(name)]).ok_or(format!("shader has no {name}"))
            };

            let wanted = Obj::own(msg![class(c"MTLRenderPipelineDescriptor"), c"new"]);
            let wanted = wanted.as_ref();
            let _: () = msg![wanted, c"setVertexFunction:", function("quad_vertex")?];
            let _: () = msg![wanted, c"setFragmentFunction:", function("quad_fragment")?];
            let _: () = msg![wanted, c"setVertexDescriptor:", vertex_descriptor().as_ref()];
            let color = first(wanted, c"colorAttachments");
            let color = color.as_ref();
            let _: () = msg![color, c"setPixelFormat:", BGRA8_UNORM];
            // Premultiplied alpha.
            let _: () = msg![color, c"setBlendingEnabled:", true];
            let _: () = msg![color, c"setSourceRGBBlendFactor:", ONE];
            let _: () = msg![color, c"setDestinationRGBBlendFactor:", ONE_MINUS_SOURCE_ALPHA];
            let _: () = msg![color, c"setRgbBlendOperation:", ADD];
            let _: () = msg![color, c"setSourceAlphaBlendFactor:", ONE];
            let _: () = msg![color, c"setDestinationAlphaBlendFactor:", ONE_MINUS_SOURCE_ALPHA];
            let _: () = msg![color, c"setAlphaBlendOperation:", ADD];
            let mut error: Id = null_mut();
            let pipeline = msg![&device, c"newRenderPipelineStateWithDescriptor:error:", wanted, &raw mut error];
            (queue, Obj::own(pipeline).ok_or_else(|| format!("pipeline: {}", reason(error)))?)
        };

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
        // SAFETY: as documented. The view lives as long as its window, and is kept besides.
        let (view, layer) = unsafe {
            let view = Obj::keep(crate::mac::view(window)).ok_or("the window has no view")?;
            let _: () = msg![&view, c"setWantsLayer:", true];
            let root: Option<Obj> = msg![&view, c"layer"];
            let root = root.ok_or("the window's view has no layer")?;

            // A sublayer: the view's own layer is not ours to turn into a Metal layer.
            let layer = Obj::own(msg![class(c"CAMetalLayer"), c"new"]).ok_or("could not create a Metal layer")?;
            let _: () = msg![&layer, c"setDevice:", &self.device];
            let _: () = msg![&layer, c"setPixelFormat:", BGRA8_UNORM];
            let _: () = msg![&layer, c"setFramebufferOnly:", true];
            let _: () = msg![&layer, c"setOpaque:", true];
            // Colours are meant as sRGB and converted for the display, as wgpu had it.
            let srgb = Obj::own(CGColorSpaceCreateWithName(kCGColorSpaceSRGB));
            let _: () = msg![&layer, c"setColorspace:", srgb.as_ref()];
            let _: () = msg![&layer, c"setMaximumDrawableCount:", 2usize];
            let _: () = msg![&layer, c"setDisplaySyncEnabled:", true];
            let _: () = msg![&root, c"addSublayer:", &layer];
            (view, layer)
        };

        let size = window.inner_size();
        let (width, height) = surface_extent(size.width, size.height, self.max_texture());
        Ok(Target {
            layer,
            view,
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
            None => crate::error!("could not create the glyph atlas"),
        }
    }

    pub fn upload(&self, x: u32, y: u32, width: u32, height: u32, pixels: &[u8]) {
        if pixels.len() < (width * height * 4) as usize {
            return;
        }
        let region = Region { origin: [x as usize, y as usize, 0], size: [width as usize, height as usize, 1] };
        let row = width as usize * 4;
        // SAFETY: the pointer is valid for width * height * 4 bytes, checked above.
        unsafe {
            msg![&self.atlas, c"replaceRegion:mipmapLevel:withBytes:bytesPerRow:", region, 0usize, pixels.as_ptr().cast::<c_void>(), row]
        }
    }

    /// Returns false when the frame could not be shown and should be tried again.
    pub fn present(&mut self, target: &mut Target, _window: &Arc<Window>, quads: &[Quad], background: Rgb) -> bool {
        // Drawables and encoders are autoreleased; without a pool they pile up.
        pool(|| self.frame(target, quads, background))
    }

    fn frame(&mut self, target: &mut Target, quads: &[Quad], background: Rgb) -> bool {
        // A hidden window's drawables can stall for a second each. Nothing to see: the window
        // asks for a redraw when it becomes visible.
        // SAFETY: as documented.
        let state: Option<usize> = unsafe {
            let window: Option<Obj> = msg![&target.view, c"window"];
            window.map(|window| msg![&window, c"occlusionState"])
        };
        if let Some(state) = state {
            if state & VISIBLE != 0 {
                target.seen = true;
            } else if target.seen || target.blind >= BLIND {
                return true;
            } else {
                target.blind += 1;
            }
        }
        // A finished frame may still hold its drawable, and there are only two: let go first.
        for slot in &mut self.slots {
            if slot.last.as_ref().is_some_and(finished) {
                slot.last = None;
            }
        }
        target.sync();
        // SAFETY: as documented.
        let drawable: Option<Obj> = unsafe { msg![&target.layer, c"nextDrawable"] };
        let Some(drawable) = drawable else {
            target.misses += 1;
            if target.misses < MISSES {
                return false;
            }
            target.misses = 0;
            return true;
        };
        target.misses = 0;

        // The buffer is free once the frame that last read it is done.
        let slot = &mut self.slots[self.next];
        self.next = (self.next + 1) % SLOTS;
        if let Some(last) = slot.last.take() {
            // SAFETY: as documented.
            unsafe { msg![&last, c"waitUntilCompleted"] }
        }
        let bytes = size_of_val(quads);
        // SAFETY: as documented.
        let room: usize = unsafe { msg![&slot.buffer, c"length"] };
        if bytes > room {
            match quad_buffer(&self.device, quads.len().next_power_of_two()) {
                Some(buffer) => slot.buffer = buffer,
                None => {
                    crate::error!("could not grow the quad buffer");
                    return true;
                },
            }
        }
        // SAFETY: the buffer holds at least `bytes`, and no frame reads it now.
        unsafe {
            let contents: Id = msg![&slot.buffer, c"contents"];
            std::ptr::copy_nonoverlapping(quads.as_ptr().cast::<u8>(), contents.cast(), bytes)
        };

        let [red, green, blue] = background.map(|v| v as f64 / 255.0);
        // SAFETY: as documented. The instances drawn are all in the buffer.
        unsafe {
            let texture: Option<Obj> = msg![&drawable, c"texture"];
            let texture = texture.as_ref();
            let pass: Option<Obj> = msg![class(c"MTLRenderPassDescriptor"), c"renderPassDescriptor"];
            let color = first(pass.as_ref(), c"colorAttachments");
            let color = color.as_ref();
            let _: () = msg![color, c"setTexture:", texture];
            let _: () = msg![color, c"setLoadAction:", CLEAR];
            let _: () = msg![color, c"setStoreAction:", STORE];
            let _: () = msg![color, c"setClearColor:", ClearColor { red, green, blue, alpha: 1.0 }];

            let commands: Option<Obj> = msg![&self.queue, c"commandBuffer"];
            let Some(commands) = commands else {
                crate::error!("could not create a Metal command buffer");
                return true;
            };
            let encoder: Option<Obj> = msg![&commands, c"renderCommandEncoderWithDescriptor:", pass.as_ref()];
            let Some(encoder) = encoder else {
                crate::error!("could not create a Metal encoder");
                return true;
            };
            // The size of what is drawn into, whatever the window says.
            let (width, height): (usize, usize) = (msg![texture, c"width"], msg![texture, c"height"]);
            let screen = [width as f32, height as f32];
            let _: () = msg![&encoder, c"setRenderPipelineState:", &self.pipeline];
            // Buffer 0 is the quads and 1 the size, which is copied. Texture 0 is the atlas.
            let _: () = msg![&encoder, c"setVertexBuffer:offset:atIndex:", &slot.buffer, 0usize, 0usize];
            let _: () = msg![&encoder, c"setVertexBytes:length:atIndex:", screen.as_ptr().cast::<c_void>(), size_of_val(&screen), 1usize];
            let _: () = msg![&encoder, c"setFragmentTexture:atIndex:", &self.atlas, 0usize];
            if !quads.is_empty() {
                // A strip of four corners per quad, one instance each.
                let _: () =
                    msg![&encoder, c"drawPrimitives:vertexStart:vertexCount:instanceCount:", TRIANGLE_STRIP, 0usize, 4usize, quads.len()];
            }
            let _: () = msg![&encoder, c"endEncoding"];
            let _: () = msg![&commands, c"presentDrawable:", &drawable];
            let _: () = msg![&commands, c"commit"];
            slot.last = Some(commands);
        }
        true
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // SAFETY: as documented.
        unsafe { msg![&self.layer, c"removeFromSuperlayer"] }
    }
}

impl Target {
    /// Make the layer cover its view: the size of the view's layer (it tracks the window), its
    /// scale, and a drawable of exactly the pixels we draw. Not animated, or a resize would swim.
    fn sync(&mut self) {
        // SAFETY: as documented.
        unsafe {
            let Some(root): Option<Obj> = msg![&self.layer, c"superlayer"] else { return };
            let bounds: Rect = msg![&root, c"bounds"];
            let scale: f64 = msg![&root, c"contentsScale"];
            let now = [self.width as f64, self.height as f64, bounds.size.width, bounds.size.height, scale];
            if self.applied == Some(now) {
                return;
            }
            self.applied = Some(now);
            let transaction = class(c"CATransaction");
            let _: () = msg![transaction, c"begin"];
            let _: () = msg![transaction, c"setDisableActions:", true];
            let _: () = msg![&self.layer, c"setFrame:", Rect { origin: Point::default(), size: bounds.size }];
            let _: () = msg![&self.layer, c"setContentsScale:", scale];
            let _: () = msg![&self.layer, c"setDrawableSize:", Size { width: self.width as f64, height: self.height as f64 }];
            msg![transaction, c"commit"]
        }
    }
}

/// The first of the attachments, attributes or layouts of a descriptor, which has them all.
///
/// # Safety
/// `of` is a descriptor with an array of that name.
unsafe fn first(of: Option<&Obj>, array: &std::ffi::CStr) -> Option<Obj> {
    // SAFETY: says the caller.
    unsafe {
        let array: Option<Obj> = crate::objc::send(of, selector(array), ());
        msg![array.as_ref(), c"objectAtIndexedSubscript:", 0usize]
    }
}

/// What an NSError says.
///
/// # Safety
/// `error` is one, or nil.
unsafe fn reason(error: Id) -> String {
    // SAFETY: says the caller.
    let says: Option<Obj> = unsafe { msg![error, c"localizedDescription"] };
    // SAFETY: a string.
    says.map(|says| unsafe { text(&says) }).unwrap_or_default()
}

fn finished(commands: &Obj) -> bool {
    // SAFETY: as documented.
    let status: usize = unsafe { msg![commands, c"status"] };
    if status == FAILED {
        // SAFETY: as documented.
        let reason = unsafe { reason(msg![commands, c"error"]) };
        crate::error!("the GPU could not draw a frame: {reason}");
        return true;
    }
    status == COMPLETED
}

/// The GPU that wgpu took for LowPower: the integrated one if there are two, else the default.
fn pick_device() -> Option<Obj> {
    // SAFETY: as documented; what is copied or created is ours.
    unsafe {
        let devices = Obj::own(MTLCopyAllDevices()).map(|all| list(&all)).unwrap_or_default();
        let integrated = devices.into_iter().find(|device| msg![device, c"isLowPower"]);
        integrated.or_else(|| Obj::own(MTLCreateSystemDefaultDevice()))
    }
}

/// A quad, as in `Quad`, is one instance; its fields are the attributes of shader.metal.
fn vertex_descriptor() -> Option<Obj> {
    let fields = [(FLOAT2, 0usize), (FLOAT2, 8), (FLOAT4, 16), (UCHAR4_NORMALIZED, 32), (UINT, 36)];
    // SAFETY: as documented; there is room for 31 attributes, and the offsets are those of `Quad`.
    unsafe {
        let descriptor: Option<Obj> = msg![class(c"MTLVertexDescriptor"), c"vertexDescriptor"];
        let attributes: Option<Obj> = msg![descriptor.as_ref(), c"attributes"];
        for (index, (format, offset)) in fields.into_iter().enumerate() {
            let attribute: Option<Obj> = msg![attributes.as_ref(), c"objectAtIndexedSubscript:", index];
            let attribute = attribute.as_ref();
            let _: () = msg![attribute, c"setFormat:", format];
            let _: () = msg![attribute, c"setOffset:", offset];
            let _: () = msg![attribute, c"setBufferIndex:", 0usize];
        }
        let layout = first(descriptor.as_ref(), c"layouts");
        let _: () = msg![layout.as_ref(), c"setStride:", size_of::<Quad>()];
        let _: () = msg![layout.as_ref(), c"setStepFunction:", PER_INSTANCE];
        let _: () = msg![layout.as_ref(), c"setStepRate:", 1usize];
        descriptor
    }
}

fn atlas_texture(device: &Obj, size: u32) -> Option<Obj> {
    let size = size as usize;
    // SAFETY: as documented.
    unsafe {
        let descriptor: Option<Obj> = msg![
            class(c"MTLTextureDescriptor"),
            c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
            RGBA8_UNORM,
            size,
            size,
            false,
        ];
        let descriptor = descriptor.as_ref();
        let _: () = msg![descriptor, c"setUsage:", SHADER_READ];
        // Works on every Mac; Shared textures are not allowed on all Intel ones.
        let _: () = msg![descriptor, c"setStorageMode:", STORAGE_MANAGED];
        Obj::own(msg![device, c"newTextureWithDescriptor:", descriptor])
    }
}

fn quad_buffer(device: &Obj, quads: usize) -> Option<Obj> {
    // Written by the CPU only, a whole frame at a time: shared memory, write-combined.
    let options = SHARED_WRITE_COMBINED;
    // SAFETY: as documented.
    unsafe { Obj::own(msg![device, c"newBufferWithLength:options:", quads * size_of::<Quad>(), options]) }
}
