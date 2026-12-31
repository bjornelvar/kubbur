//! Pictures of characters: CoreText on the Mac, FreeType on Linux, which is only for testing.

#[cfg(target_os = "macos")]
mod coretext;
#[cfg(target_os = "macos")]
pub use coretext::{FontId, Fonts};
#[cfg(not(target_os = "macos"))]
mod freetype;
#[cfg(not(target_os = "macos"))]
pub use freetype::{FontId, Fonts};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Face {
    pub bold: bool,
    pub italic: bool,
}

/// In pixels, up from the baseline.
pub struct Measures {
    pub advance: f32,
    pub line_height: f32,
    pub descent: f32,
    pub underline: f32,
    pub strikeout: f32,
    pub stroke: f32,
}

#[derive(Clone, Default, PartialEq)]
pub struct Image {
    /// From the start of the cell, and up from the baseline.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// RGBA. Only the alpha of a plain character counts; colours are premultiplied.
    pub pixels: Vec<u8>,
    pub colored: bool,
    /// The font's stand-in box, not the character.
    pub missing: bool,
}

/// White with the average of three bytes a pixel as its alpha.
fn mask(r: u8, g: u8, b: u8) -> [u8; 4] {
    [255, 255, 255, ((r as u16 + g as u16 + b as u16) / 3) as u8]
}

#[cfg(test)]
pub mod tests {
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

    /// With the fonts that come along.
    pub fn fonts() -> Fonts {
        #[cfg(target_os = "macos")]
        for font in ["JetBrainsMono-Regular.ttf", "JetBrainsMono-Bold.ttf", "KubburSymbols-Regular.ttf"] {
            register(font);
        }
        Fonts::new().unwrap()
    }

    #[test]
    fn characters_come_out_as_their_font_has_them() {
        let mut fonts = fonts();
        let text = fonts.load("JetBrains Mono", Face::default(), 26.0).unwrap();
        assert!(fonts.load("JetBrains Mono", Face::default(), 26.0).unwrap() == text);
        let measures = fonts.measures(text).unwrap();
        // FreeType takes 96 pixels for 72 points, as Linux does.
        let em = if cfg!(target_os = "macos") { 26.0 } else { 26.0 * 96.0 / 72.0 };
        let (advance, line) = (measures.advance / em, measures.line_height / em);
        assert!((0.55..0.65).contains(&advance) && (1.25..1.45).contains(&line), "{advance} {line}");
        assert!(measures.descent < -4.0 && measures.underline < 0.0 && measures.strikeout > 4.0 && measures.stroke > 0.5);

        // A full stop sits on the baseline, or a quarter of a pixel below it where that is not rounded
        // away (on a Mac), an apostrophe is high above it, and a bar goes below.
        let mut image = |c| fonts.image(text, c).unwrap();
        let (stop, quote, bar) = (image('.'), image('\''), image('|'));
        assert!((2..8).contains(&stop.width) && (2..8).contains(&stop.height) && (0..2).contains(&(stop.height as i32 - stop.top)));
        assert!(quote.top > 15 && quote.top - quote.height as i32 > 5 && (bar.height as i32) > bar.top);
        for image in [&stop, &quote, &bar] {
            assert!(!image.missing && !image.colored && image.left > 3);
            assert_eq!(image.pixels.len() as u32, image.width * image.height * 4);
            let alphas = || image.pixels.as_chunks::<4>().0.iter().map(|p| p[3]);
            assert!(alphas().max() > Some(200) && image.pixels.as_chunks::<4>().0.iter().all(|p| p[..3] == [255; 3]));
        }
        // Not in the font, but in one the system has: a colour emoji.
        let emoji = image('🦀');
        assert!(emoji.colored && !emoji.missing && emoji.pixels.as_chunks::<4>().0.iter().any(|p| p[0] > p[2] && p[3] == 255));
        assert_eq!(image(' ').pixels.iter().max().copied().unwrap_or(0), 0);
        assert!(image('\u{378}').missing);
        // The other faces are fonts of their own.
        let bold = fonts.load("JetBrains Mono", Face { bold: true, italic: false }, 26.0).unwrap();
        assert!(bold != text && fonts.image(bold, '.').unwrap().pixels != stop.pixels);
    }
}
