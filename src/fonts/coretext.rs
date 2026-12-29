//! What this does follows crossfont's CoreText backend, which it replaced.

use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};

use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFPreferencesCopyAppValue, CFRetained, CFSet, CFString, CFType, CGPoint, CGRect,
    CGSize, kCFPreferencesCurrentApplication, kCFTypeSetCallBacks,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};

use super::{Face, Image, Measures, mask};

/// A CTFont or CTFontDescriptor.
type Object = CFRetained<CFType>;

/// Traits of a font.
const ITALIC: u32 = 1 << 0;
const BOLD: u32 = 1 << 1;
const COLOR: u32 = 1 << 13;

// What those with Create or Copy in their name return is ours to release.
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontFamilyNameAttribute: &'static CFString;
    static kCTFontStyleNameAttribute: &'static CFString;
    static kCTFontURLAttribute: &'static CFString;
    static kCTFontEnabledAttribute: &'static CFString;
    fn CTFontDescriptorCreateWithAttributes(attributes: &CFDictionary) -> Option<NonNull<CFType>>;
    fn CTFontDescriptorCreateMatchingFontDescriptors(descriptor: &CFType, mandatory: Option<&CFSet>) -> Option<NonNull<CFArray<CFType>>>;
    fn CTFontDescriptorCopyAttribute(descriptor: &CFType, attribute: &CFString) -> Option<NonNull<CFType>>;
    fn CTFontCreateWithFontDescriptor(descriptor: &CFType, size: f64, matrix: *const c_void) -> Option<NonNull<CFType>>;
    fn CTFontCreateWithName(name: &CFString, size: f64, matrix: *const c_void) -> Option<NonNull<CFType>>;
    fn CTFontCopyDefaultCascadeListForLanguages(font: &CFType, languages: Option<&CFArray<CFString>>) -> Option<NonNull<CFArray<CFType>>>;
    fn CTFontGetSymbolicTraits(font: &CFType) -> u32;
    fn CTFontGetAscent(font: &CFType) -> f64;
    fn CTFontGetDescent(font: &CFType) -> f64;
    fn CTFontGetLeading(font: &CFType) -> f64;
    fn CTFontGetUnderlinePosition(font: &CFType) -> f64;
    fn CTFontGetUnderlineThickness(font: &CFType) -> f64;
    fn CTFontGetGlyphsForCharacters(font: &CFType, characters: *const u16, glyphs: *mut u16, count: isize) -> bool;
    fn CTFontGetAdvancesForGlyphs(font: &CFType, orientation: u32, glyphs: *const u16, advances: *mut CGSize, count: isize) -> f64;
    fn CTFontGetBoundingRectsForGlyphs(font: &CFType, orientation: u32, glyphs: *const u16, rects: *mut CGRect, count: isize) -> CGRect;
    fn CTFontDrawGlyphs(font: &CFType, glyphs: *const u16, positions: *const CGPoint, count: usize, context: &CGContext);
}

/// Which of the loaded fonts.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontId(usize);

struct Loaded {
    family: String,
    face: Face,
    size: f32,
    /// The font, then those to look in for what it does not have.
    fonts: Vec<Object>,
}

pub struct Fonts {
    loaded: Vec<Loaded>,
    smooth: bool,
}

impl Fonts {
    pub fn new() -> Result<Self, String> {
        Ok(Self { loaded: Vec::new(), smooth: smoothing() })
    }

    pub fn load(&mut self, family: &str, face: Face, size: f32) -> Result<FontId, String> {
        if let Some(at) = self.loaded.iter().position(|l| l.family == family && l.face == face && l.size == size) {
            return Ok(FontId(at));
        }
        let descriptors = descriptors(family).or_else(|| descriptors("Menlo")).ok_or("not found")?;
        // By name first: with every weight of a family installed, CoreText may list Thin before
        // Regular, and that is not bold either.
        let name = ["Regular", "Bold", "Italic", "Bold Italic"][face.bold as usize + 2 * face.italic as usize];
        let named = descriptors.iter().find(|d| {
            attribute(d, unsafe { kCTFontStyleNameAttribute })
                .and_then(|style| style.downcast::<CFString>().ok())
                .is_some_and(|style| style.to_string() == name)
        });
        let font = match named {
            Some(descriptor) => create(&descriptor, size),
            None => descriptors.iter().filter_map(|d| create(&d, size)).find(|font| {
                let traits = unsafe { CTFontGetSymbolicTraits(font) };
                (traits & BOLD != 0, traits & ITALIC != 0) == (face.bold, face.italic)
            }),
        };
        let font = font.ok_or_else(|| format!("has no {name}"))?;
        let mut fonts = vec![font];
        fonts.extend(fallbacks(&fonts[0], size));
        self.loaded.push(Loaded { family: family.into(), face, size, fonts });
        Ok(FontId(self.loaded.len() - 1))
    }

    pub fn measures(&mut self, FontId(id): FontId) -> Result<Measures, String> {
        let font = &self.loaded[id].fonts[0];
        let zero = glyph(font, '0').unwrap_or(0);
        // SAFETY: a font, and one glyph with no place for its own advance.
        unsafe {
            let descent = CTFontGetDescent(font).round();
            let line_height = CTFontGetAscent(font).round() + descent + CTFontGetLeading(font).round();
            Ok(Measures {
                advance: CTFontGetAdvancesForGlyphs(font, 0, &zero, null_mut(), 1) as f32,
                line_height: line_height as f32,
                descent: -descent as f32,
                underline: CTFontGetUnderlinePosition(font) as f32,
                // CoreText has none.
                strikeout: (line_height / 2.0 - descent) as f32,
                stroke: CTFontGetUnderlineThickness(font) as f32,
            })
        }
    }

    pub fn image(&mut self, FontId(id): FontId, character: char) -> Option<Image> {
        let fonts = &self.loaded[id].fonts;
        let found = fonts.iter().find_map(|font| Some((font, glyph(font, character)?)));
        // Glyph 0 is the stand-in.
        let (font, glyph) = found.unwrap_or((&fonts[0], 0));
        Some(Image { missing: found.is_none(), ..draw(font, glyph, self.smooth)? })
    }
}

/// Every font of a family, or None if there is no such family.
fn descriptors(family: &str) -> Option<CFRetained<CFArray<CFType>>> {
    // SAFETY: the set holds one string, which it keeps itself.
    unsafe {
        let key = kCTFontFamilyNameAttribute;
        let attributes = CFDictionary::<CFString, CFString>::from_slices(&[key], &[&*CFString::from_str(family)]);
        let mandatory = CFSet::new(None, &mut (key as *const CFString).cast(), 1, &kCFTypeSetCallBacks)?;
        let wanted = Object::from_raw(CTFontDescriptorCreateWithAttributes(attributes.as_ref())?);
        let found = CTFontDescriptorCreateMatchingFontDescriptors(&wanted, Some(&mandatory))?;
        Some(CFRetained::from_raw(found)).filter(|found| !found.is_empty())
    }
}

fn attribute(descriptor: &CFType, name: &CFString) -> Option<Object> {
    // SAFETY: a descriptor, and the copy is ours.
    unsafe { CTFontDescriptorCopyAttribute(descriptor, name).map(|value| Object::from_raw(value)) }
}

fn create(descriptor: &CFType, size: f32) -> Option<Object> {
    // SAFETY: a descriptor, no matrix, and the font is ours.
    unsafe { CTFontCreateWithFontDescriptor(descriptor, size as f64, null()).map(|font| Object::from_raw(font)) }
}

/// The system's own list, less the fonts that are turned off and those without a file, which
/// cannot be used. That takes many symbols with it, so Apple Symbols goes last.
fn fallbacks(font: &CFType, size: f32) -> Vec<Object> {
    let languages = CFArray::from_retained_objects(&[CFString::from_str("en")]);
    // SAFETY: a font and a list of strings; both results are ours.
    let (list, symbols) = unsafe {
        (
            CTFontCopyDefaultCascadeListForLanguages(font, Some(&languages)).map(|list| CFRetained::from_raw(list)),
            CTFontCreateWithName(&CFString::from_str("Apple Symbols"), size as f64, null()).map(|font| Object::from_raw(font)),
        )
    };
    let usable = |descriptor: &Object| {
        let on = attribute(descriptor, unsafe { kCTFontEnabledAttribute });
        let off = |on: Object| on.downcast::<CFNumber>().is_ok_and(|on| on.as_i32() == Some(0));
        on.is_some_and(|on| !off(on)) && attribute(descriptor, unsafe { kCTFontURLAttribute }).is_some()
    };
    let list = list.iter().flat_map(|list| list.iter()).filter(usable);
    list.filter_map(|descriptor| create(&descriptor, size)).chain(symbols).collect()
}

fn glyph(font: &CFType, character: char) -> Option<u16> {
    let mut text = [0; 2];
    let text = character.encode_utf16(&mut text);
    // Room for as many as there are units, though a pair has one glyph.
    let mut glyphs = [0; 2];
    // SAFETY: both are as long as it says.
    let found = unsafe { CTFontGetGlyphsForCharacters(font, text.as_ptr(), glyphs.as_mut_ptr(), text.len() as isize) };
    (found && glyphs[0] != 0).then_some(glyphs[0])
}

fn draw(font: &CFType, glyph: u16, smooth: bool) -> Option<Image> {
    // SAFETY: a font, and one glyph with no place for its own rectangle.
    let (bounds, colored) = unsafe {
        (CTFontGetBoundingRectsForGlyphs(font, 0, &glyph, null_mut(), 1), CTFontGetSymbolicTraits(font) & COLOR != 0)
    };
    let left = bounds.origin.x.floor();
    let below = (-bounds.origin.y).ceil();
    let top = (bounds.size.height + bounds.origin.y).ceil();
    let width = (bounds.origin.x - left + bounds.size.width).ceil() as usize;
    let height = (below + top) as usize;
    if width == 0 || height == 0 {
        return Some(Image::default());
    }

    let mut pixels = vec![0u8; width * height * 4];
    let space = CGColorSpace::new_device_rgb()?;
    // Blue, green, red, alpha in memory.
    let layout = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: the pixels are as many as it says, and outlive the context.
    let context = unsafe { CGBitmapContextCreate(pixels.as_mut_ptr().cast(), width, height, 8, width * 4, Some(&space), layout)? };
    let c = Some(&*context);
    if !colored {
        CGContext::set_rgb_fill_color(c, 0.0, 0.0, 0.0, 1.0);
        CGContext::fill_rect(c, CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64)));
    }
    CGContext::set_allows_font_smoothing(c, true);
    CGContext::set_should_smooth_fonts(c, smooth);
    CGContext::set_allows_font_subpixel_quantization(c, true);
    CGContext::set_should_subpixel_quantize_fonts(c, true);
    CGContext::set_allows_font_subpixel_positioning(c, true);
    CGContext::set_should_subpixel_position_fonts(c, true);
    CGContext::set_allows_antialiasing(c, true);
    CGContext::set_should_antialias(c, true);
    CGContext::set_rgb_fill_color(c, 1.0, 1.0, 1.0, 1.0);
    // SAFETY: one glyph and its place.
    unsafe { CTFontDrawGlyphs(font, &glyph, &CGPoint::new(-left, below), 1, &context) };
    drop(context);

    for pixel in pixels.as_chunks_mut::<4>().0 {
        let [b, g, r, a] = *pixel;
        *pixel = if colored { [r, g, b, a] } else { mask(r, g, b) };
    }
    Some(Image { left: left as i32, top: top as i32, width: width as u32, height: height as u32, pixels, colored, missing: false })
}

/// `defaults write -g AppleFontSmoothing 0` turns off the thicker strokes, as a number or as
/// text. Other levels cannot be told apart here, and anything else is no setting.
fn smoothing() -> bool {
    let name = CFString::from_str("AppleFontSmoothing");
    let Some(value) = CFPreferencesCopyAppValue(&name, unsafe { kCFPreferencesCurrentApplication }) else { return true };
    match value.downcast_ref::<CFString>() {
        Some(text) => text.to_string().trim().parse::<i64>().is_ok_and(|level| level != 0),
        None => value.downcast_ref::<CFNumber>().is_none_or(|level| level.as_i64() != Some(0)),
    }
}
