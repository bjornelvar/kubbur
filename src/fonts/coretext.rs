//! What this does follows crossfont's CoreText backend, which it replaced.

use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};

use super::{Face, Image, Measures};
use crate::objc::{Point, Rect, Size, string};

type Raw = *const c_void;

/// White with the average of three bytes a pixel as its alpha.
fn mask(r: u8, g: u8, b: u8) -> [u8; 4] {
    [255, 255, 255, ((r as u16 + g as u16 + b as u16) / 3) as u8]
}

/// Something of CoreFoundation's, CoreText's or CoreGraphics', let go of when this is dropped.
/// What those with Create or Copy in their name return is ours.
struct Object(NonNull<c_void>);

impl Object {
    fn own(raw: Raw) -> Option<Self> {
        NonNull::new(raw.cast_mut()).map(Self)
    }

    fn raw(&self) -> Raw {
        self.0.as_ptr()
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { CFRelease(self.raw()) }
    }
}

/// Traits of a font.
const ITALIC: u32 = 1 << 0;
const BOLD: u32 = 1 << 1;
const COLOR: u32 = 1 << 13;

const UTF_8: u32 = 0x0800_0100;
/// kCFNumberSInt64Type
const INT_64: isize = 4;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    // Tables that say how to hold what is put in. Only their address counts.
    static kCFTypeSetCallBacks: [usize; 6];
    static kCFTypeArrayCallBacks: [usize; 5];
    static kCFTypeDictionaryKeyCallBacks: [usize; 6];
    static kCFTypeDictionaryValueCallBacks: [usize; 5];
    static kCFPreferencesCurrentApplication: Raw;
    fn CFRetain(object: Raw) -> Raw;
    fn CFRelease(object: Raw);
    fn CFGetTypeID(object: Raw) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(string: Raw, buffer: *mut u8, size: isize, encoding: u32) -> u8;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: Raw, kind: isize, value: *mut c_void) -> u8;
    fn CFArrayCreate(allocator: Raw, values: *const Raw, count: isize, callbacks: *const [usize; 5]) -> Raw;
    fn CFArrayGetCount(array: Raw) -> isize;
    fn CFArrayGetValueAtIndex(array: Raw, index: isize) -> Raw;
    fn CFSetCreate(allocator: Raw, values: *const Raw, count: isize, callbacks: *const [usize; 6]) -> Raw;
    fn CFDictionaryCreate(
        allocator: Raw, keys: *const Raw, values: *const Raw, count: isize, for_keys: *const [usize; 6], for_values: *const [usize; 5],
    ) -> Raw;
    fn CFPreferencesCopyAppValue(key: Raw, app: Raw) -> Raw;
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontFamilyNameAttribute: Raw;
    static kCTFontStyleNameAttribute: Raw;
    static kCTFontURLAttribute: Raw;
    static kCTFontEnabledAttribute: Raw;
    fn CTFontDescriptorCreateWithAttributes(attributes: Raw) -> Raw;
    fn CTFontDescriptorCreateMatchingFontDescriptors(descriptor: Raw, mandatory: Raw) -> Raw;
    fn CTFontDescriptorCopyAttribute(descriptor: Raw, attribute: Raw) -> Raw;
    fn CTFontCreateWithFontDescriptor(descriptor: Raw, size: f64, matrix: Raw) -> Raw;
    fn CTFontCreateWithName(name: Raw, size: f64, matrix: Raw) -> Raw;
    fn CTFontCopyDefaultCascadeListForLanguages(font: Raw, languages: Raw) -> Raw;
    fn CTFontGetSymbolicTraits(font: Raw) -> u32;
    fn CTFontGetAscent(font: Raw) -> f64;
    fn CTFontGetDescent(font: Raw) -> f64;
    fn CTFontGetLeading(font: Raw) -> f64;
    fn CTFontGetUnderlinePosition(font: Raw) -> f64;
    fn CTFontGetUnderlineThickness(font: Raw) -> f64;
    fn CTFontGetGlyphsForCharacters(font: Raw, characters: *const u16, glyphs: *mut u16, count: isize) -> bool;
    fn CTFontGetAdvancesForGlyphs(font: Raw, orientation: u32, glyphs: *const u16, advances: *mut Size, count: isize) -> f64;
    fn CTFontGetBoundingRectsForGlyphs(font: Raw, orientation: u32, glyphs: *const u16, rects: *mut Rect, count: isize) -> Rect;
    fn CTFontDrawGlyphs(font: Raw, glyphs: *const u16, positions: *const Point, count: usize, context: Raw);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Raw;
    fn CGBitmapContextCreate(data: *mut c_void, width: usize, height: usize, bits: usize, row: usize, space: Raw, layout: u32) -> Raw;
    fn CGContextSetRGBFillColor(context: Raw, red: f64, green: f64, blue: f64, alpha: f64);
    fn CGContextFillRect(context: Raw, rect: Rect);
    fn CGContextSetAllowsFontSmoothing(context: Raw, on: bool);
    fn CGContextSetShouldSmoothFonts(context: Raw, on: bool);
    fn CGContextSetAllowsFontSubpixelQuantization(context: Raw, on: bool);
    fn CGContextSetShouldSubpixelQuantizeFonts(context: Raw, on: bool);
    fn CGContextSetAllowsFontSubpixelPositioning(context: Raw, on: bool);
    fn CGContextSetShouldSubpixelPositionFonts(context: Raw, on: bool);
    fn CGContextSetAllowsAntialiasing(context: Raw, on: bool);
    fn CGContextSetShouldAntialias(context: Raw, on: bool);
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
        // SAFETY: a constant, and what it names is a string.
        let named = descriptors.iter().find(|d| unsafe {
            attribute(d, kCTFontStyleNameAttribute).and_then(|style| text(&style)).is_some_and(|style| style == name)
        });
        let font = match named {
            Some(descriptor) => create(descriptor, size),
            None => descriptors.iter().filter_map(|d| create(d, size)).find(|font| {
                // SAFETY: a font.
                let traits = unsafe { CTFontGetSymbolicTraits(font.raw()) };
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
        let font = font.raw();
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

/// What a string says, if it is one and no longer than a name.
fn text(object: &Object) -> Option<String> {
    let mut buffer = [0; 256];
    // SAFETY: the buffer is as long as it says, and ends in a zero if there was room.
    let fits = unsafe {
        CFGetTypeID(object.raw()) == CFStringGetTypeID()
            && CFStringGetCString(object.raw(), buffer.as_mut_ptr(), buffer.len() as isize, UTF_8) != 0
    };
    let end = buffer.iter().position(|b| *b == 0).filter(|_| fits)?;
    String::from_utf8(buffer[..end].to_vec()).ok()
}

fn number(object: &Object) -> Option<i64> {
    let mut value = 0i64;
    // SAFETY: there is room for what is asked for.
    let read = unsafe {
        CFGetTypeID(object.raw()) == CFNumberGetTypeID() && CFNumberGetValue(object.raw(), INT_64, (&raw mut value).cast()) != 0
    };
    read.then_some(value)
}

fn list(array: &Object) -> Vec<Object> {
    // SAFETY: an array, indices below its count, and each is kept.
    unsafe { (0..CFArrayGetCount(array.raw())).filter_map(|i| Object::own(CFRetain(CFArrayGetValueAtIndex(array.raw(), i)))).collect() }
}

/// Every font of a family, or None if there is no such family.
fn descriptors(family: &str) -> Option<Vec<Object>> {
    let family = string(family);
    // SAFETY: the dictionary and the set hold what they are given themselves.
    let found = unsafe {
        let key = kCTFontFamilyNameAttribute;
        let attributes =
            CFDictionaryCreate(null(), &key, &family.id().cast_const(), 1, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks);
        let attributes = Object::own(attributes)?;
        let mandatory = Object::own(CFSetCreate(null(), &key, 1, &raw const kCFTypeSetCallBacks))?;
        let wanted = Object::own(CTFontDescriptorCreateWithAttributes(attributes.raw()))?;
        Object::own(CTFontDescriptorCreateMatchingFontDescriptors(wanted.raw(), mandatory.raw()))?
    };
    Some(list(&found)).filter(|found| !found.is_empty())
}

fn attribute(descriptor: &Object, name: Raw) -> Option<Object> {
    // SAFETY: a descriptor, and the copy is ours.
    Object::own(unsafe { CTFontDescriptorCopyAttribute(descriptor.raw(), name) })
}

fn create(descriptor: &Object, size: f32) -> Option<Object> {
    // SAFETY: a descriptor, no matrix, and the font is ours.
    Object::own(unsafe { CTFontCreateWithFontDescriptor(descriptor.raw(), size as f64, null()) })
}

/// The system's own list, less the fonts that are turned off and those without a file, which
/// cannot be used. That takes many symbols with it, so Apple Symbols goes last.
fn fallbacks(font: &Object, size: f32) -> Vec<Object> {
    let (english, symbols) = (string("en"), string("Apple Symbols"));
    // SAFETY: a font and a list of strings; the results are ours.
    let (found, symbols) = unsafe {
        let languages = Object::own(CFArrayCreate(null(), &english.id().cast_const(), 1, &raw const kCFTypeArrayCallBacks));
        let languages = languages.as_ref().map_or(null(), Object::raw);
        (
            Object::own(CTFontCopyDefaultCascadeListForLanguages(font.raw(), languages)),
            Object::own(CTFontCreateWithName(symbols.id(), size as f64, null())),
        )
    };
    let usable = |descriptor: &Object| {
        // SAFETY: constants.
        let (enabled, url) = unsafe { (kCTFontEnabledAttribute, kCTFontURLAttribute) };
        attribute(descriptor, enabled).is_some_and(|on| number(&on) != Some(0)) && attribute(descriptor, url).is_some()
    };
    let found = found.map(|found| list(&found)).unwrap_or_default();
    found.iter().filter(|d| usable(d)).filter_map(|d| create(d, size)).chain(symbols).collect()
}

fn glyph(font: &Object, character: char) -> Option<u16> {
    let mut text = [0; 2];
    let text = character.encode_utf16(&mut text);
    // Room for as many as there are units, though a pair has one glyph.
    let mut glyphs = [0; 2];
    // SAFETY: both are as long as it says.
    let found = unsafe { CTFontGetGlyphsForCharacters(font.raw(), text.as_ptr(), glyphs.as_mut_ptr(), text.len() as isize) };
    (found && glyphs[0] != 0).then_some(glyphs[0])
}

fn draw(font: &Object, glyph: u16, smooth: bool) -> Option<Image> {
    // SAFETY: a font, and one glyph with no place for its own rectangle.
    let (bounds, colored) = unsafe {
        (CTFontGetBoundingRectsForGlyphs(font.raw(), 0, &glyph, null_mut(), 1), CTFontGetSymbolicTraits(font.raw()) & COLOR != 0)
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
    // Blue, green, red, alpha in memory: kCGImageAlphaPremultipliedFirst | kCGImageByteOrder32Little.
    let layout = 2 | 2 << 12;
    // SAFETY: the pixels are as many as it says, and outlive the context. One glyph and its place.
    unsafe {
        let space = Object::own(CGColorSpaceCreateDeviceRGB())?;
        let context = Object::own(CGBitmapContextCreate(pixels.as_mut_ptr().cast(), width, height, 8, width * 4, space.raw(), layout))?;
        let c = context.raw();
        if !colored {
            CGContextSetRGBFillColor(c, 0.0, 0.0, 0.0, 1.0);
            CGContextFillRect(c, Rect { origin: Point::default(), size: Size { width: width as f64, height: height as f64 } });
        }
        CGContextSetAllowsFontSmoothing(c, true);
        CGContextSetShouldSmoothFonts(c, smooth);
        CGContextSetAllowsFontSubpixelQuantization(c, true);
        CGContextSetShouldSubpixelQuantizeFonts(c, true);
        CGContextSetAllowsFontSubpixelPositioning(c, true);
        CGContextSetShouldSubpixelPositionFonts(c, true);
        CGContextSetAllowsAntialiasing(c, true);
        CGContextSetShouldAntialias(c, true);
        CGContextSetRGBFillColor(c, 1.0, 1.0, 1.0, 1.0);
        CTFontDrawGlyphs(font.raw(), &glyph, &Point { x: -left, y: below }, 1, c);
    }

    for pixel in pixels.as_chunks_mut::<4>().0 {
        let [b, g, r, a] = *pixel;
        *pixel = if colored { [r, g, b, a] } else { mask(r, g, b) };
    }
    Some(Image { left: left as i32, top: top as i32, width: width as u32, height: height as u32, pixels, colored, missing: false })
}

/// `defaults write -g AppleFontSmoothing 0` turns off the thicker strokes, as a number or as
/// text. Other levels cannot be told apart here, and anything else is no setting.
fn smoothing() -> bool {
    let name = string("AppleFontSmoothing");
    // SAFETY: a string, and the copy is ours.
    let value = Object::own(unsafe { CFPreferencesCopyAppValue(name.id(), kCFPreferencesCurrentApplication) });
    let Some(value) = value else { return true };
    match text(&value) {
        Some(text) => text.trim().parse::<i64>().is_ok_and(|level| level != 0),
        None => number(&value) != Some(0),
    }
}
