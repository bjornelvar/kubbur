//! The part of drawing that talks to a GPU API. Two backends with the same methods, chosen
//! by target: Metal directly on the Mac, wgpu elsewhere (so the app can be tested on Linux).
//!
//! - `Gpu::new(window, atlas) -> (Gpu, Target)`: the device and the first window's target.
//! - `add_window(window) -> Target`, `resize(target, w, h)`.
//! - `max_atlas() -> u32`: the largest glyph atlas side to ask for.
//! - `atlas(size)`: replace the atlas with an empty one. The old one stays alive for frames
//!   still using it, so a reset never rewrites pixels the GPU may be reading.
//! - `upload(x, y, w, h, rgba)`: pixels of one glyph, always into space not used since `atlas`.
//! - `present(target, window, quads, clear) -> bool`: false when it should be tried again.

#[cfg(target_os = "macos")]
mod metal;
#[cfg(target_os = "macos")]
pub use metal::{Gpu, Target};

#[cfg(not(target_os = "macos"))]
mod wgpu;
#[cfg(not(target_os = "macos"))]
pub use self::wgpu::{Gpu, Target};

/// One rectangle, the shader's instance data. Its layout is the vertex layout of both backends.
#[repr(C)]
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "macos"), derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct Quad {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv: [f32; 4],
    pub color: [u8; 4],
    pub kind: u32,
}

const _: () = assert!(size_of::<Quad>() == 40);
