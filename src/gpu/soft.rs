//! Drawing without a GPU, for Linux. The CPU does what shader.metal says, and Xlib shows it.

use super::{Quad, surface_extent};
use crate::config::Rgb;
use crate::window::{Picture, Window};

pub struct Target {
    picture: Picture,
    width: u32,
    height: u32,
    /// What is shown: blue, green, red and nothing, as X has them.
    pixels: Vec<[u8; 4]>,
}

pub struct Gpu {
    /// Red, green, blue, alpha.
    atlas: Vec<[u8; 4]>,
    size: usize,
}

impl Gpu {
    pub fn new(window: &Window, atlas: u32) -> Result<(Self, Target), String> {
        let mut gpu = Self { atlas: Vec::new(), size: 0 };
        gpu.atlas(atlas);
        let target = gpu.add_window(window)?;
        Ok((gpu, target))
    }

    pub fn add_window(&self, window: &Window) -> Result<Target, String> {
        let size = window.size();
        let mut target = Target { picture: window.picture(), width: 0, height: 0, pixels: Vec::new() };
        self.resize(&mut target, size.width, size.height);
        Ok(target)
    }

    pub fn resize(&self, target: &mut Target, width: u32, height: u32) {
        (target.width, target.height) = surface_extent(width, height, self.max_texture());
        target.pixels.resize((target.width * target.height) as usize, [0; 4]);
    }

    pub fn max_texture(&self) -> u32 {
        // Xlib's own limit is 32767.
        16384
    }

    pub fn atlas(&mut self, size: u32) {
        self.size = size as usize;
        self.atlas = vec![[0; 4]; self.size * self.size];
    }

    pub fn upload(&mut self, x: u32, y: u32, width: u32, _height: u32, pixels: &[u8]) {
        for (row, from) in pixels.as_chunks::<4>().0.chunks_exact(width.max(1) as usize).enumerate() {
            let at = (y as usize + row) * self.size + x as usize;
            self.atlas[at..at + from.len()].copy_from_slice(from);
        }
    }

    pub fn present(&mut self, target: &mut Target, quads: &[Quad], background: Rgb) -> bool {
        let [r, g, b] = background;
        target.pixels.fill([b, g, r, 0]);
        for quad in quads {
            self.paint(target, quad);
        }
        target.picture.show(&target.pixels, target.width, target.height);
        true
    }

    fn paint(&self, target: &mut Target, quad: &Quad) {
        // A pixel is in it if its middle is.
        let range = |start: f32, size: f32, max: u32| {
            let edge = |at: f32| (at - 0.5).ceil().clamp(0.0, max as f32) as usize;
            edge(start)..edge(start + size)
        };
        let (across, down) = (range(quad.pos[0], quad.size[0], target.width), range(quad.pos[1], quad.size[1], target.height));
        let [r, g, b, alpha] = quad.color;
        if quad.kind == 0 {
            let color = premultiplied([b, g, r], alpha);
            for y in down {
                let row = y * target.width as usize;
                for pixel in &mut target.pixels[row + across.start..row + across.end.max(across.start)] {
                    blend(pixel, color, alpha);
                }
            }
            return;
        }
        // The texel at a pixel's middle.
        let texel = |at: usize, axis: usize| {
            let along = (at as f32 + 0.5 - quad.pos[axis]) / quad.size[axis];
            let uv = quad.uv[axis] + (quad.uv[axis + 2] - quad.uv[axis]) * along;
            ((uv * self.size as f32) as usize).min(self.size - 1)
        };
        let columns: Vec<usize> = across.clone().map(|x| texel(x, 0)).collect();
        for y in down {
            let from = &self.atlas[texel(y, 1) * self.size..][..self.size];
            let row = &mut target.pixels[y * target.width as usize..][..target.width as usize];
            for (x, column) in across.clone().zip(&columns) {
                let [tr, tg, tb, ta] = from[*column];
                let a = times(alpha, ta);
                let color = if quad.kind == 1 { premultiplied([b, g, r], a) } else { premultiplied([tb, tg, tr], alpha) };
                blend(&mut row[x], color, a);
            }
        }
    }
}

/// Of two parts of 255.
fn times(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32 + 127) / 255) as u8
}

fn premultiplied(color: [u8; 3], alpha: u8) -> [u8; 3] {
    color.map(|c| times(c, alpha))
}

fn blend(pixel: &mut [u8; 4], color: [u8; 3], alpha: u8) {
    for (to, from) in pixel.iter_mut().zip(color) {
        *to = from.saturating_add(times(*to, 255 - alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quads_are_painted_over_each_other_and_cut_at_the_edges() {
        let mut gpu = Gpu { atlas: Vec::new(), size: 0 };
        gpu.atlas(4);
        // A letter two pixels wide, half there on the right, and a coloured pixel below it.
        gpu.upload(1, 1, 2, 1, &[255, 255, 255, 255, 255, 255, 255, 128]);
        gpu.upload(1, 2, 1, 1, &[10, 20, 30, 255]);
        let mut target = Target { picture: Picture::none(), width: 4, height: 2, pixels: vec![[0; 4]; 8] };
        let mut paint = |pos, size, uv: [f32; 4], color, kind| {
            gpu.paint(&mut target, &Quad { pos, size, uv: uv.map(|v| v / 4.0), color, kind });
            target.pixels.iter().map(|p| [p[2], p[1], p[0]]).collect::<Vec<_>>()
        };
        let (black, red, white) = ([0; 3], [255, 0, 0], [255; 3]);
        assert_eq!(paint([2.4, -5.0], [90.0, 6.0], [0.0; 4], [255, 0, 0, 255], 0), [black, black, red, red, black, black, black, black]);
        let half = [255, 128, 128];
        assert_eq!(paint([1.0, 0.0], [2.0, 1.0], [1.0, 1.0, 3.0, 2.0], [255; 4], 1)[..4], [black, white, half, red]);
        assert_eq!(paint([0.0, 1.0], [1.0, 1.0], [1.0, 2.0, 2.0, 3.0], [255; 4], 2)[4..], [[10, 20, 30], black, black, black]);
        // Nowhere near it.
        assert_eq!(paint([-9.0, 50.0], [3.0, 3.0], [0.0; 4], [255; 4], 0)[4], [10, 20, 30]);
    }
}
