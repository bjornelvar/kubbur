//! crossfont, which finds fonts with fontconfig.

use crossfont::{
    BitmapBuffer, Error, FontDesc, FontKey, GlyphKey, Rasterize, Rasterizer, Size, Slant, Style, Weight,
};

use super::{Face, Image, Measures, mask};

pub type FontId = (FontKey, Size);

pub struct Fonts(Rasterizer);

impl Fonts {
    pub fn new() -> Result<Self, String> {
        Rasterizer::new().map(Self).map_err(|e| e.to_string())
    }

    pub fn load(&mut self, family: &str, face: Face, size: f32) -> Result<FontId, String> {
        let style = Style::Description {
            slant: if face.italic { Slant::Italic } else { Slant::Normal },
            weight: if face.bold { Weight::Bold } else { Weight::Normal },
        };
        let size = Size::new(size);
        let key = self.0.load_font(&FontDesc::new(family, style), size).map_err(|e| e.to_string())?;
        Ok((key, size))
    }

    pub fn measures(&mut self, (font_key, size): FontId) -> Result<Measures, String> {
        // Only available once a glyph has been loaded.
        let _ = self.0.get_glyph(GlyphKey { character: 'm', font_key, size });
        let m = self.0.metrics(font_key, size).map_err(|e| e.to_string())?;
        Ok(Measures {
            advance: m.average_advance as f32,
            line_height: m.line_height as f32,
            descent: m.descent,
            underline: m.underline_position,
            strikeout: m.strikeout_position,
            stroke: m.underline_thickness,
        })
    }

    pub fn image(&mut self, (font_key, size): FontId, character: char) -> Option<Image> {
        let (glyph, missing) = match self.0.get_glyph(GlyphKey { character, font_key, size }) {
            Ok(glyph) => (glyph, false),
            Err(Error::MissingGlyph(glyph)) => (glyph, true),
            Err(_) => return None,
        };
        let (pixels, colored) = match glyph.buffer {
            BitmapBuffer::Rgb(rgb) => (rgb.as_chunks::<3>().0.iter().flat_map(|p| mask(p[0], p[1], p[2])).collect(), false),
            BitmapBuffer::Rgba(rgba) => (rgba, true),
        };
        let (width, height) = (glyph.width.max(0) as u32, glyph.height.max(0) as u32);
        Some(Image { left: glyph.left, top: glyph.top, width, height, pixels, colored, missing })
    }
}
