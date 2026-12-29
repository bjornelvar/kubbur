//! Drawing: fonts, the glyph atlas and the quads of a frame. The GPU itself is in `gpu`.

use std::collections::HashMap;
use std::sync::Arc;

use crossfont::{
    BitmapBuffer, Error as FontError, FontDesc, FontKey, GlyphKey, Rasterize, RasterizedGlyph,
    Rasterizer, Size, Slant, Style, Weight,
};
use unicode_width::UnicodeWidthChar;
use winit::window::Window;

use crate::config::{Font, Rgb};
use crate::gpu::{Gpu, Quad};
pub use crate::gpu::Target;

const ATLAS: u32 = 1024;
/// The atlas doubles when a screenful does not fit, up to this or what the GPU allows.
const MAX_ATLAS: u32 = 4096;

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

pub struct Renderer {
    gpu: Gpu,
    atlas_size: u32,
    max_atlas: u32,
    shelf: Shelf,
    atlas_full: bool,
    glyphs: HashMap<(char, FontKey, Size), Option<Glyph>>,
    rasterizer: Rasterizer,
    fonts: HashMap<Size, Metrics>,
    font: Font,
}

impl Renderer {
    pub fn new(window: &Arc<Window>, font: Font) -> Result<(Self, Target), String> {
        let (gpu, target) = Gpu::new(window, ATLAS)?;
        let max_atlas = MAX_ATLAS.min(gpu.max_texture()).max(ATLAS);
        let renderer = Self {
            gpu,
            atlas_size: ATLAS,
            max_atlas,
            shelf: Shelf { x: 0, y: 0, height: 0 },
            atlas_full: false,
            glyphs: HashMap::new(),
            rasterizer: Rasterizer::new().map_err(|e| e.to_string())?,
            fonts: HashMap::new(),
            font,
        };
        Ok((renderer, target))
    }

    pub fn add_window(&self, window: &Arc<Window>) -> Result<Target, String> {
        self.gpu.add_window(window)
    }

    pub fn resize(&self, target: &mut Target, width: u32, height: u32) {
        self.gpu.resize(target, width, height);
    }

    /// The largest width or height a window can be drawn at.
    pub fn max_surface(&self) -> u32 {
        self.gpu.max_texture()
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
        let (image, missing) = image(&mut self.rasterizer, character, font_key, size)?;
        let (width, height) = (image.width.max(0) as u32, image.height.max(0) as u32);
        if width == 0 || height == 0 || width > self.atlas_size || height > self.atlas_size {
            return None;
        }
        let Some((x, y)) = self.allocate(width, height) else {
            self.atlas_full = true;
            return None;
        };
        let (pixels, colored) = rgba(&image);
        self.gpu.upload(x, y, width, height, &pixels);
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
        // A new texture, so pixels a frame in flight may still read are never overwritten.
        self.gpu.atlas(self.atlas_size);
    }

    /// True when the last frame ran out of glyph space and should be built again. Starts
    /// over with an empty atlas, which is enough when it had filled up over time. `grow`
    /// also doubles it, for a screen that does not fit even then.
    pub fn recover_atlas(&mut self, grow: bool) -> bool {
        let full = self.atlas_full && (!grow || self.atlas_size < self.max_atlas);
        if full {
            if grow {
                self.atlas_size = (self.atlas_size * 2).min(self.max_atlas);
            }
            self.reset_atlas();
        }
        full
    }

    /// Returns false when the frame could not be shown and should be tried again.
    pub fn present(&mut self, target: &mut Target, window: &Arc<Window>, frame: &Frame) -> bool {
        self.gpu.present(target, window, &frame.quads, frame.background)
    }
}

/// The picture of a character, and whether it is only the font's stand-in box.
fn image(rasterizer: &mut Rasterizer, character: char, font_key: FontKey, size: Size) -> Option<(RasterizedGlyph, bool)> {
    let mut symbols = || rasterizer.load_font(&FontDesc::new("Kubbur Symbols", Style::Specific("Regular".into())), size).ok();
    // Nerd Fonts keep their icons among the private characters, where some of the Mac's own fonts
    // have other signs: those would show up for any that are asked for and missing.
    let (character, font_key) = match character {
        // Prompt separators that a text font can have, and then fits to the cell.
        '\u{e0a0}'..='\u{e0b3}' => (character, font_key),
        // The other shapes prompts are built from.
        '\u{e0b4}'..='\u{e0d7}' => (character, symbols()?),
        // What `eza` prints for a folder, some by their name, and for nothing else.
        '\u{e5fa}'..='\u{e5fd}' | '\u{e5ff}' | '\u{ebe5}' | '\u{f108}' | '\u{f115}' | '\u{f1f8}' | '\u{f01f0}'
        | '\u{f024c}' | '\u{f024d}' | '\u{f024f}' | '\u{f069d}' | '\u{f08ac}' | '\u{f08de}' | '\u{f0c82}'
        | '\u{f0fce}' | '\u{f10b5}' | '\u{f1359}' | '\u{f179e}' | '\u{f19fc}' => ('\u{e5ff}', symbols()?),
        // No other icons: they stay blank.
        '\u{e000}'..='\u{f5ff}' | '\u{f0000}'..='\u{f1fff}' => return None,
        _ => (character, font_key),
    };
    match rasterizer.get_glyph(GlyphKey { character, font_key, size }) {
        Ok(image) => Some((image, false)),
        Err(FontError::MissingGlyph(image)) => Some((image, true)),
        Err(_) => None,
    }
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

    /// The app bundle does this for the real thing.
    #[cfg(target_os = "macos")]
    fn register(font: &str) {
        use std::ffi::c_void;
        #[link(name = "CoreText", kind = "framework")]
        unsafe extern "C" {
            fn CFURLCreateFromFileSystemRepresentation(allocator: *const c_void, path: *const u8, len: isize, directory: u8) -> *const c_void;
            fn CTFontManagerRegisterFontsForURL(url: *const c_void, scope: u32, error: *mut c_void) -> bool;
        }
        let path = format!("{}/assets/fonts/{font}", env!("CARGO_MANIFEST_DIR"));
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), path.as_ptr(), path.len() as isize, 0);
            // 1: for this process only.
            CTFontManagerRegisterFontsForURL(url, 1, std::ptr::null_mut());
        }
    }

    #[test]
    fn folders_are_drawn_and_no_other_icons() {
        #[cfg(target_os = "macos")]
        {
            register("JetBrainsMono-Regular.ttf");
            register("KubburSymbols-Regular.ttf");
        }
        let mut rasterizer = Rasterizer::new().unwrap();
        let size = Size::new(26.0);
        let mut load = |family: &str| rasterizer.load_font(&FontDesc::new(family, Style::Specific("Regular".into())), size).unwrap();
        let (text, symbols) = (load("JetBrains Mono"), load("Kubbur Symbols"));
        let mut own = |character, font_key| rgba(&rasterizer.get_glyph(GlyphKey { character, font_key, size }).unwrap());
        let folder = own('\u{e5ff}', symbols);
        // `src`, an empty folder, two shapes for prompts of which the text font has the second, and
        // on a Mac its own apple.
        let expected = [('\u{e5ff}', folder.clone()), ('\u{f08de}', folder.clone()), ('\u{f115}', folder)]
            .into_iter()
            .chain([('\u{e0b4}', symbols), ('\u{e0b0}', text), ('a', text), (if cfg!(target_os = "macos") { '\u{f8ff}' } else { 'b' }, text)].map(|(c, font)| (c, own(c, font))));
        for (c, pixels) in expected {
            let (image, missing) = image(&mut rasterizer, c, text, size).unwrap();
            assert!(!missing && rgba(&image) == pixels, "{c:?}, missing: {missing}");
        }
        // .gitignore, a lock file, and a sign that the Mac's Hiragino Sans has something else for.
        for c in ['\u{f02a2}', '\u{e672}', '\u{e76c}'] {
            assert!(image(&mut rasterizer, c, text, size).is_none(), "{c:?}");
        }
    }
}
