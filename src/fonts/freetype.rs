//! What this does follows crossfont's FreeType backend, which it replaced: fontconfig finds the
//! fonts, FreeType draws them. Always smooth and lightly hinted, whatever fontconfig is set to.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr::{NonNull, null, null_mut};

use super::{Face, Image, Measures};

// FreeType's own structs, as far as they are read.
#[repr(C)]
struct FaceRec {
    counts: [c_long; 2],
    flags: c_long,
    style: c_long,
    glyphs: c_long,
    names: [*const c_char; 2],
    sizes: [usize; 2],
    charmaps: [usize; 2],
    generic: [usize; 2],
    bounds: [c_long; 4],
    units: u16,
    vertical: [i16; 3],
    max_advance: [i16; 2],
    underline: i16,
    underline_thickness: i16,
    glyph: *mut GlyphSlot,
    size: *const SizeRec,
}

#[repr(C)]
struct SizeRec {
    face: usize,
    generic: [usize; 2],
    /// Pixels in an em.
    x_ppem: u16,
    y_ppem: u16,
    x_scale: c_long,
    y_scale: c_long,
    ascender: c_long,
    descender: c_long,
    height: c_long,
    max_advance: c_long,
}

#[repr(C)]
struct GlyphSlot {
    owners: [usize; 3],
    index: c_uint,
    generic: [usize; 2],
    box_and_bearing: [c_long; 4],
    advance: c_long,
    vertical: [c_long; 3],
    linear: [c_long; 2],
    next: [c_long; 2],
    format: c_uint,
    bitmap: Bitmap,
    left: c_int,
    top: c_int,
    /// More of it follows; only its address is used.
    outline: usize,
}

#[repr(C)]
struct Bitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *const u8,
    grays: u16,
    mode: u8,
    palette_mode: u8,
    palette: usize,
}

#[repr(C)]
struct FontSet {
    count: c_int,
    capacity: c_int,
    fonts: *const *mut c_void,
}

/// In 65536ths for FreeType.
#[repr(C)]
struct Matrix<T>([T; 4]);

const SCALABLE: c_long = 1 << 0;
const HAS_COLOR: c_long = 1 << 14;
/// FT_LOAD_COLOR | FT_LOAD_TARGET_LIGHT
const LOAD: i32 = 1 << 20 | 1 << 16;
/// FT_GLYPH_FORMAT_OUTLINE and FT_GLYPH_FORMAT_BITMAP
const OUTLINE: c_uint = u32::from_be_bytes(*b"outl");
const BITMAP: c_uint = u32::from_be_bytes(*b"bits");
/// FT_PIXEL_MODE_*
const MONO: u8 = 1;
const GRAY: u8 = 2;
const BGRA: u8 = 7;
/// FT_SFNT_OS2, and where in it the strikeout's position is, in 16-bit numbers.
const OS2: c_int = 2;
const STRIKEOUT: usize = 14;

#[link(name = "freetype")]
unsafe extern "C" {
    fn FT_Init_FreeType(library: *mut *mut c_void) -> c_int;
    fn FT_Done_FreeType(library: *mut c_void) -> c_int;
    fn FT_New_Face(library: *mut c_void, path: *const c_char, index: c_long, face: *mut *mut FaceRec) -> c_int;
    fn FT_Set_Char_Size(face: *mut FaceRec, width: c_long, height: c_long, x_dpi: c_uint, y_dpi: c_uint) -> c_int;
    fn FT_Select_Size(face: *mut FaceRec, index: c_int) -> c_int;
    fn FT_Get_Char_Index(face: *mut FaceRec, character: c_ulong) -> c_uint;
    fn FT_Load_Glyph(face: *mut FaceRec, index: c_uint, flags: i32) -> c_int;
    fn FT_Render_Glyph(glyph: *mut GlyphSlot, mode: c_uint) -> c_int;
    fn FT_GlyphSlot_Embolden(glyph: *mut GlyphSlot);
    fn FT_Outline_Transform(outline: *const usize, matrix: *const Matrix<c_long>);
    fn FT_Get_Sfnt_Table(face: *mut FaceRec, table: c_int) -> *const i16;
}

// All of these take null for the user's own settings.
#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcPatternCreate() -> *mut c_void;
    fn FcPatternDestroy(pattern: *mut c_void);
    fn FcPatternAddString(pattern: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn FcPatternAddInteger(pattern: *mut c_void, name: *const c_char, value: c_int) -> c_int;
    fn FcPatternAddDouble(pattern: *mut c_void, name: *const c_char, value: f64) -> c_int;
    fn FcPatternGetString(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut *const c_char) -> c_int;
    fn FcPatternGetInteger(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut c_int) -> c_int;
    fn FcPatternGetDouble(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut f64) -> c_int;
    fn FcPatternGetBool(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut c_int) -> c_int;
    fn FcPatternGetMatrix(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut *const Matrix<f64>) -> c_int;
    fn FcPatternGetCharSet(pattern: *mut c_void, name: *const c_char, n: c_int, value: *mut *const c_void) -> c_int;
    fn FcCharSetHasChar(set: *const c_void, character: u32) -> c_int;
    fn FcConfigSubstitute(config: *const c_void, pattern: *mut c_void, kind: c_int) -> c_int;
    fn FcDefaultSubstitute(pattern: *mut c_void);
    fn FcFontSort(config: *const c_void, pattern: *mut c_void, trim: c_int, all: *mut c_void, result: *mut c_int) -> *mut FontSet;
    fn FcFontRenderPrepare(config: *const c_void, wanted: *mut c_void, font: *mut c_void) -> *mut c_void;
    fn FcFontSetDestroy(set: *mut FontSet);
}

/// A fontconfig pattern: what is wanted, or a font that was found.
struct Pattern(NonNull<c_void>);

impl Pattern {
    fn own(raw: *mut c_void) -> Option<Self> {
        NonNull::new(raw).map(Self)
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { FcPatternDestroy(self.0.as_ptr()) }
    }
}

/// A font file open at one size. Closed together with the library.
struct Open {
    face: NonNull<FaceRec>,
    /// To lean a font that has no italics of its own.
    matrix: Option<Matrix<c_long>>,
    embolden: bool,
    /// How much smaller than its pictures the size is, for a font of colour pictures.
    scale: Option<f64>,
}

/// A font as it was asked for, and what to look in, in order, for characters it does not have.
struct Font {
    asked: (String, Face, u32),
    wanted: Pattern,
    /// The first is the font itself.
    found: NonNull<FontSet>,
    open: HashMap<usize, Option<Open>>,
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { FcFontSetDestroy(self.found.as_ptr()) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(usize);

pub struct Fonts {
    library: *mut c_void,
    fonts: Vec<Font>,
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { FT_Done_FreeType(self.library) };
    }
}

impl Font {
    fn find(asked: (String, Face, u32)) -> Option<Self> {
        let (family, face, size) = &asked;
        let family = CString::new(family.as_str()).ok()?;
        // SAFETY: the strings outlive the calls, and fontconfig copies them.
        unsafe {
            let wanted = Pattern::own(FcPatternCreate())?;
            let raw = wanted.0.as_ptr();
            FcPatternAddString(raw, c"family".as_ptr(), family.as_ptr());
            FcPatternAddDouble(raw, c"pixelsize".as_ptr(), f32::from_bits(*size) as f64);
            FcPatternAddInteger(raw, c"weight".as_ptr(), if face.bold { 200 } else { 80 });
            FcPatternAddInteger(raw, c"slant".as_ptr(), if face.italic { 100 } else { 0 });
            FcConfigSubstitute(null(), raw, 0);
            FcDefaultSubstitute(raw);
            // Without the fonts that add no characters to those before them.
            let found = NonNull::new(FcFontSort(null(), raw, 1, null_mut(), &mut 0))?;
            Some(Self { asked, wanted, found, open: HashMap::new() })
        }
    }

    fn found(&self) -> &[*mut c_void] {
        // SAFETY: fontconfig's list, which stays as it is while this has it.
        unsafe {
            let set = self.found.as_ref();
            if set.fonts.is_null() { &[] } else { std::slice::from_raw_parts(set.fonts, set.count.max(0) as usize) }
        }
    }

    /// The font at `index` of those found.
    fn open(&mut self, library: *mut c_void, index: usize) -> Option<&Open> {
        if !self.open.contains_key(&index) {
            let size = f32::from_bits(self.asked.2);
            let open = self.found().get(index).and_then(|&font| Open::new(library, &self.wanted, font, size));
            self.open.insert(index, open);
        }
        self.open[&index].as_ref()
    }

    /// Where in those found the character is, with its number there.
    fn holding(&mut self, library: *mut c_void, character: char) -> (usize, c_uint) {
        for index in 0..self.found().len() {
            if index > 0 {
                let mut set = null();
                // SAFETY: the set is the font's, and only read here.
                let has = unsafe {
                    FcPatternGetCharSet(self.found()[index], c"charset".as_ptr(), 0, &mut set) == 0
                        && FcCharSetHasChar(set, character as u32) != 0
                };
                if !has {
                    continue;
                }
            }
            let Some(open) = self.open(library, index) else { continue };
            // SAFETY: an open face.
            let glyph = unsafe { FT_Get_Char_Index(open.face.as_ptr(), character as c_ulong) };
            if glyph != 0 {
                return (index, glyph);
            }
        }
        (0, 0)
    }
}

impl Open {
    fn new(library: *mut c_void, wanted: &Pattern, font: *mut c_void, size: f32) -> Option<Self> {
        // SAFETY: what is read from the pattern is used while there is one, and the face is checked.
        unsafe {
            // With what the user's settings say about this font.
            let font = Pattern::own(FcFontRenderPrepare(null(), wanted.0.as_ptr(), font))?;
            let raw = font.0.as_ptr();
            let (mut path, mut index, mut embolden, mut matrix) = (null(), 0, 0, null());
            if FcPatternGetString(raw, c"file".as_ptr(), 0, &mut path) != 0 {
                return None;
            }
            FcPatternGetInteger(raw, c"index".as_ptr(), 0, &mut index);
            FcPatternGetBool(raw, c"embolden".as_ptr(), 0, &mut embolden);
            FcPatternGetMatrix(raw, c"matrix".as_ptr(), 0, &mut matrix);
            let mut face = null_mut();
            if FT_New_Face(library, path, index as c_long, &mut face) != 0 {
                return None;
            }
            let face = NonNull::new(face)?;
            let flags = face.as_ref().flags;
            let mut scale = None;
            if flags & SCALABLE != 0 {
                FT_Set_Char_Size(face.as_ptr(), (size * 64.0).round() as c_long, 0, 0, 0);
            } else {
                FT_Select_Size(face.as_ptr(), 0);
                if flags & HAS_COLOR != 0 {
                    let mut factor = 0.0;
                    if FcPatternGetDouble(raw, c"pixelsizefixupfactor".as_ptr(), 0, &mut factor) != 0 {
                        factor = size as f64 / (*face.as_ref().size).y_ppem.max(1) as f64;
                    }
                    scale = Some(factor);
                }
            }
            let matrix = matrix.as_ref().map(|m| Matrix(m.0.map(|part| (part * 65536.0) as c_long)));
            Some(Self { face, matrix, embolden: embolden != 0, scale })
        }
    }

    fn image(&self, glyph: c_uint) -> Option<Image> {
        // SAFETY: an open face, whose slot has the glyph once it is loaded, and the picture as long as
        // nothing else is.
        unsafe {
            if FT_Load_Glyph(self.face.as_ptr(), glyph, LOAD) != 0 {
                return None;
            }
            let slot = self.face.as_ref().glyph;
            if self.embolden {
                FT_GlyphSlot_Embolden(slot);
            }
            if let (Some(matrix), OUTLINE) = (&self.matrix, (*slot).format) {
                FT_Outline_Transform(&raw const (*slot).outline, matrix);
            }
            if (*slot).format != BITMAP && FT_Render_Glyph(slot, 0) != 0 {
                return None;
            }
            let slot = &*slot;
            let (width, height) = (slot.bitmap.width, slot.bitmap.rows);
            let colored = slot.bitmap.mode == BGRA;
            let pixels = slot.bitmap.pixels()?;
            let image = Image { left: slot.left, top: slot.top, width, height, pixels, colored, missing: glyph == 0 };
            Some(match self.scale {
                Some(scale) if colored && scale > 0.0 && scale < 1.0 => shrink(image, scale),
                _ => image,
            })
        }
    }
}

impl Bitmap {
    /// # Safety
    /// It has to be one FreeType filled in and has not let go of.
    unsafe fn pixels(&self) -> Option<Vec<u8>> {
        let (rows, width, pitch) = (self.rows as usize, self.width as usize, self.pitch.unsigned_abs() as usize);
        if rows == 0 || width == 0 || self.buffer.is_null() {
            return (rows * width == 0).then(Vec::new);
        }
        // SAFETY: that many rows of that many bytes are there.
        let bytes = unsafe { std::slice::from_raw_parts(self.buffer, rows * pitch) };
        let mut pixels = Vec::with_capacity(rows * width * 4);
        for row in bytes.chunks_exact(pitch) {
            match self.mode {
                GRAY => pixels.extend(row[..width].iter().flat_map(|&a| [255, 255, 255, a])),
                MONO => pixels.extend((0..width).flat_map(|x| [255, 255, 255, (row[x / 8] >> (7 - x % 8) & 1) * 255])),
                BGRA => pixels.extend(row[..width * 4].as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]])),
                _ => return None,
            }
        }
        Some(pixels)
    }
}

/// Every pixel becomes the average of those it covers. `scale` is less than 1.
fn shrink(image: Image, scale: f64) -> Image {
    let (from_width, from_height) = (image.width as usize, image.height as usize);
    let small = |length: i32| (length as f64 * scale) as i32;
    let (width, height) = (small(image.width as i32) as usize, small(image.height as i32) as usize);
    let covered = |at: usize, length: usize| {
        let edge = |at: usize| (at as f64 * (1.0 / scale)).round() as usize;
        edge(at).min(length - 1)..edge(at + 1).min(length)
    };
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (mut sum, mut count) = ([0u32; 4], 0);
            for y in covered(y, from_height) {
                for x in covered(x, from_width) {
                    let at = (y * from_width + x) * 4;
                    for (sum, part) in sum.iter_mut().zip(&image.pixels[at..at + 4]) {
                        *sum += *part as u32;
                    }
                    count += 1;
                }
            }
            pixels.extend(sum.map(|sum| (sum / count.max(1)) as u8));
        }
    }
    Image { left: small(image.left), top: small(image.top), width: width as u32, height: height as u32, pixels, ..image }
}

impl Fonts {
    pub fn new() -> Result<Self, String> {
        let mut library = null_mut();
        // SAFETY: fills in the library when it goes well.
        match unsafe { FT_Init_FreeType(&mut library) } {
            0 => Ok(Self { library, fonts: Vec::new() }),
            error => Err(format!("FreeType does not start: error {error}")),
        }
    }

    pub fn load(&mut self, family: &str, face: Face, size: f32) -> Result<FontId, String> {
        // 96 pixels to 72 points.
        let asked = (family.to_owned(), face, (size * 96.0 / 72.0).to_bits());
        if let Some(index) = self.fonts.iter().position(|font| font.asked == asked) {
            return Ok(FontId(index));
        }
        let mut font = Font::find(asked).ok_or_else(|| format!("no font for {family}"))?;
        font.open(self.library, 0).ok_or_else(|| format!("the font for {family} does not open"))?;
        self.fonts.push(font);
        Ok(FontId(self.fonts.len() - 1))
    }

    pub fn measures(&mut self, FontId(id): FontId) -> Result<Measures, String> {
        let open = self.fonts[id].open(self.library, 0).ok_or("the font does not open")?;
        // SAFETY: an open face always has a size and a slot.
        unsafe {
            let face = open.face.as_ref();
            let size = &*face.size;
            let pixels = |length: c_long| length as f32 / 64.0;
            let digit = FT_Get_Char_Index(open.face.as_ptr(), '0' as c_ulong);
            let loaded = FT_Load_Glyph(open.face.as_ptr(), digit, LOAD) == 0;
            let advance = pixels(if loaded { (*face.glyph).advance } else { size.max_advance });
            let descent = pixels(size.descender);
            let line_height = pixels(size.height).max(pixels(size.ascender) - descent);

            // In the font's own units.
            let own = |length: i16| length as f32 * (size.x_scale as f32 / 65536.0) / 64.0;
            let (mut underline, mut stroke) = (own(face.underline), own(face.underline_thickness));
            if underline == 0.0 {
                // A font of pictures does not say.
                (underline, stroke) = (descent / 2.0, (descent.abs() / 5.0).round());
            }
            let os2 = FT_Get_Sfnt_Table(open.face.as_ptr(), OS2);
            let strikeout = if os2.is_null() { line_height / 2.0 + descent } else { own(*os2.add(STRIKEOUT)) };
            Ok(Measures { advance, line_height, descent, underline, strikeout, stroke })
        }
    }

    pub fn image(&mut self, FontId(id): FontId, character: char) -> Option<Image> {
        let font = &mut self.fonts[id];
        let (index, glyph) = font.holding(self.library, character);
        font.open(self.library, index)?.image(glyph)
    }
}
