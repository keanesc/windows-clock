use std::{
    collections::{BTreeMap, btree_map::Entry},
    mem::size_of,
    ptr::NonNull,
};

use windows::{
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, POINT, SIZE},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, AddFontMemResourceEx, BI_RGB,
            BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC,
            CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, FF_SWISS, FIXED, FW_BOLD, GDI_ERROR, GGO_GRAY8_BITMAP,
            GLYPHMETRICS, GetGlyphOutlineW, GetTextFaceW, HDC, HGDIOBJ, MAT2, OUT_TT_ONLY_PRECIS,
            RemoveFontMemResourceEx, SelectObject,
        },
        UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
    },
    core::{Error, PCWSTR, Result, w},
};

use crate::{
    clock::{Date, Face, LocalTime, MONTHS, WEEKDAYS},
    pixels::Rgb,
};

const GOOGLE_SANS: &[u8] = include_bytes!("../assets/GoogleSans-Bold.ttf");
const GLYPHS: &[u8; 11] = b"0123456789:";

pub struct PrivateFont(HANDLE);

impl PrivateFont {
    pub fn register() -> Option<Self> {
        let mut loaded = 0_u32;
        // SAFETY: GDI copies the static font data and writes the count to a live out pointer.
        let handle = unsafe {
            AddFontMemResourceEx(
                GOOGLE_SANS.as_ptr().cast(),
                GOOGLE_SANS.len() as u32,
                None,
                &raw mut loaded,
            )
        };
        (!handle.0.is_null()).then(|| Self(handle))
    }
}

impl Drop for PrivateFont {
    fn drop(&mut self) {
        // SAFETY: This is the process-private registration owned by this guard.
        let _ = unsafe { RemoveFontMemResourceEx(self.0) };
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct LayoutRequest {
    pub font_pixels: i32,
    pub available_width: i32,
    pub available_height: i32,
    pub show_seconds: bool,
}

pub struct Renderer {
    request: LayoutRequest,
    layout: Layout,
    dib: Dib,
    palette: [u32; 65],
    prepared: Option<(LocalTime, Rgb, u8)>,
    needs_present: bool,
}

impl Renderer {
    pub fn new(request: LayoutRequest, font: Option<&PrivateFont>) -> Result<Self> {
        let dc = MemoryDc::new()?;
        let mut font_pixels = request.font_pixels.max(1);
        let layout = loop {
            let layout = Layout::new(dc.0, font_pixels, font, request.show_seconds)?;
            if layout.width <= request.available_width && layout.height <= request.available_height
            {
                break layout;
            }
            let width_fit = font_pixels * request.available_width / layout.width;
            let height_fit = font_pixels * request.available_height / layout.height;
            font_pixels = (font_pixels - 1).min(width_fit).min(height_fit);
            if font_pixels < 1 {
                return Err(failure("The monitor work area is too small for the clock."));
            }
        };
        let dib = Dib::new(layout.width, layout.height)?;
        Ok(Self {
            request,
            layout,
            dib,
            palette: [0; 65],
            prepared: None,
            needs_present: true,
        })
    }

    pub fn matches(&self, request: LayoutRequest) -> bool {
        self.request == request
    }

    pub fn size(&self) -> SIZE {
        self.dib.size
    }

    pub fn update(
        &mut self,
        hwnd: HWND,
        time: LocalTime,
        color: Rgb,
        opacity: u8,
        position: Option<POINT>,
    ) -> Result<()> {
        let previous = self.prepared;
        let same_palette = previous.is_some_and(|(_, rgb, alpha)| (rgb, alpha) == (color, opacity));
        if !same_palette {
            self.palette = color.palette(opacity);
        }
        let glyphs = time.face.glyphs(self.request.show_seconds);
        let previous_glyphs = previous
            .as_ref()
            .map(|(old, _, _)| old.face.glyphs(self.request.show_seconds));
        let date_changed =
            !same_palette || previous.is_none_or(|(old, _, _)| old.date != time.date);
        if !same_palette || previous_glyphs != Some(glyphs) {
            let pixels = self.dib.pixels();
            for (index, (&glyph, cell)) in glyphs.iter().zip(&self.layout.cells).enumerate() {
                if same_palette && previous_glyphs.is_some_and(|old| old[index] == glyph) {
                    continue;
                }
                self.layout
                    .draw_cell(pixels, cell, usize::from(glyph), &self.palette);
            }
            self.needs_present = true;
        }
        if date_changed {
            self.layout.date.draw(
                self.dib.pixels(),
                self.layout.width as usize,
                time.date,
                &self.palette,
            );
            self.needs_present = true;
        }
        self.prepared = Some((time, color, opacity));
        if self.needs_present || position.is_some() {
            self.dib.present(hwnd, position)?;
            self.needs_present = false;
        }
        Ok(())
    }
}

struct Glyph {
    coverage: Vec<u8>,
    metrics: GLYPHMETRICS,
    stride: usize,
}

impl Glyph {
    fn new(dc: HDC, character: u8) -> Result<Self> {
        let mut metrics = GLYPHMETRICS::default();
        let one = FIXED { fract: 0, value: 1 };
        let identity = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };

        // SAFETY: The DC contains a selected TrueType font. A null buffer queries its size.
        let bytes = unsafe {
            GetGlyphOutlineW(
                dc,
                u32::from(character),
                GGO_GRAY8_BITMAP,
                &mut metrics,
                0,
                None,
                &identity,
            )
        };
        if bytes == GDI_ERROR as u32 || (bytes == 0 && character != b' ') {
            return Err(failure("GDI could not size a clock glyph."));
        }
        if bytes == 0 {
            return Ok(Self {
                coverage: Vec::new(),
                metrics,
                stride: 0,
            });
        }
        let mut coverage = vec![0_u8; bytes as usize];
        // SAFETY: The writable buffer has exactly the byte count returned by the same query.
        let written = unsafe {
            GetGlyphOutlineW(
                dc,
                u32::from(character),
                GGO_GRAY8_BITMAP,
                &mut metrics,
                bytes,
                Some(coverage.as_mut_ptr().cast()),
                &identity,
            )
        };
        let stride = (metrics.gmBlackBoxX as usize).next_multiple_of(4);
        if written > bytes || (written as usize) < stride * metrics.gmBlackBoxY as usize {
            return Err(failure("GDI returned an incomplete clock glyph."));
        }
        Ok(Self {
            coverage,
            metrics,
            stride,
        })
    }

    fn draw(
        &self,
        pixels: &mut [u32],
        stride: usize,
        left: usize,
        baseline: i32,
        palette: &[u32; 65],
    ) {
        if self.coverage.is_empty() {
            return;
        }
        let width = self.metrics.gmBlackBoxX as usize;
        let top = (baseline - self.metrics.gmptGlyphOrigin.y) as usize;
        for (y, coverage) in self
            .coverage
            .chunks_exact(self.stride)
            .take(self.metrics.gmBlackBoxY as usize)
            .enumerate()
        {
            let start = (top + y) * stride + left;
            for (pixel, &level) in pixels[start..start + width].iter_mut().zip(coverage) {
                *pixel = palette[usize::from(level.min(64))];
            }
        }
    }
}

struct Cell {
    left: usize,
    width: usize,
}

struct Layout {
    glyphs: [Glyph; 11],
    cells: Vec<Cell>,
    width: i32,
    height: i32,
    baseline: i32,
    date: DateLayout,
}

impl Layout {
    fn new(dc: HDC, pixels: i32, font: Option<&PrivateFont>, show_seconds: bool) -> Result<Self> {
        let glyphs: [Glyph; 11] = with_clock_font(dc, pixels, font, || {
            GLYPHS
                .iter()
                .map(|&character| Glyph::new(dc, character))
                .collect::<Result<Vec<_>>>()?
                .try_into()
                .map_err(|_| failure("A clock glyph is missing."))
        })?;
        let padding = (pixels / 24).max(2);
        let digit_width = glyphs[..10].iter().map(Self::cell_width).max().unwrap_or(1);
        let colon_width = Self::cell_width(&glyphs[usize::from(Face::COLON)]);
        let mut left = padding as usize;
        let glyph_count = Face::glyph_count(show_seconds);
        let mut cells = Vec::with_capacity(glyph_count);
        for index in 0..glyph_count {
            let width = if index == 2 || index == 5 {
                colon_width
            } else {
                digit_width
            };
            cells.push(Cell { left, width });
            left += width;
        }
        let above = glyphs
            .iter()
            .map(|glyph| glyph.metrics.gmptGlyphOrigin.y)
            .max()
            .unwrap_or(0);
        let below = glyphs
            .iter()
            .map(|glyph| glyph.metrics.gmBlackBoxY as i32 - glyph.metrics.gmptGlyphOrigin.y)
            .max()
            .unwrap_or(0);
        let time_width = left as i32 + padding;
        // The minimal Waffles Shell clock uses 44 px time, 13 px date and 2 px spacing.
        let date_pixels = ((pixels * 13 + 22) / 44).max(1);
        let gap = ((pixels * 2 + 22) / 44).max(1);
        let date = DateLayout::new(dc, font, date_pixels, above + below + padding + gap)?;
        let width = time_width.max(date.width as i32 + 2 * padding);
        for cell in &mut cells {
            cell.left += ((width - time_width) / 2) as usize;
        }
        Ok(Self {
            glyphs,
            cells,
            width,
            height: date.baseline + date.below + padding,
            baseline: above + padding,
            date,
        })
    }

    fn cell_width(glyph: &Glyph) -> usize {
        (glyph.metrics.gmBlackBoxX + 2).max(glyph.metrics.gmCellIncX.max(0) as u32) as usize
    }

    fn draw_cell(&self, pixels: &mut [u32], cell: &Cell, glyph_index: usize, palette: &[u32; 65]) {
        let glyph = &self.glyphs[glyph_index];
        let width = glyph.metrics.gmBlackBoxX as usize;
        let stride = self.width as usize;
        for row in pixels.chunks_exact_mut(stride).take(self.date.top as usize) {
            row[cell.left..cell.left + cell.width].fill(0);
        }
        let left = cell.left + (cell.width - width) / 2;
        glyph.draw(pixels, stride, left, self.baseline, palette);
    }
}

fn with_clock_font<T>(
    dc: HDC,
    pixels: i32,
    font: Option<&PrivateFont>,
    load: impl Fn() -> Result<T>,
) -> Result<T> {
    let select_and_load = |family: PCWSTR, check_family: bool| {
        // SAFETY: This requests a TrueType font by a static, NUL-terminated family name.
        let font = unsafe {
            CreateFontW(
                -pixels,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_ONLY_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                u32::from(FF_SWISS.0 | DEFAULT_PITCH.0),
                family,
            )
        };
        let font = GdiObject::new(HGDIOBJ(font.0))?;
        let _selection = Selection::new(dc, &font)?;
        if check_family {
            let mut selected = [0; 64];
            // SAFETY: The DC has a selected font and the slice is a valid writable buffer.
            let size = unsafe { GetTextFaceW(dc, Some(&mut selected)) };
            let name = selected.split(|unit| *unit == 0).next().unwrap_or_default();
            let name = String::from_utf16_lossy(name);
            if size <= 0 || !matches!(name.as_str(), "Google Sans" | "Google Sans Bold") {
                return Err(failure("GDI did not select Google Sans."));
            }
        }
        load()
    };
    font.and_then(|_| select_and_load(w!("Google Sans"), true).ok())
        .map(Ok)
        .unwrap_or_else(|| select_and_load(w!("Segoe UI"), false))
}

struct DateLayout {
    glyphs: BTreeMap<u8, Glyph>,
    width: usize,
    top: i32,
    baseline: i32,
    below: i32,
}

impl DateLayout {
    fn new(dc: HDC, font: Option<&PrivateFont>, pixels: i32, top: i32) -> Result<Self> {
        let glyphs = with_clock_font(dc, pixels, font, || {
            let characters = b"0123456789, "
                .iter()
                .copied()
                .chain(WEEKDAYS.into_iter().chain(MONTHS).flat_map(str::bytes));
            let mut glyphs = BTreeMap::new();
            for ch in characters {
                if let Entry::Vacant(entry) = glyphs.entry(ch) {
                    entry.insert(Glyph::new(dc, ch)?);
                }
            }
            Ok(glyphs)
        })?;
        let label_width = |text: &str| {
            text.bytes()
                .map(|ch| Self::advance(&glyphs[&ch]))
                .sum::<usize>()
        };
        // Reserve space for the widest date so midnight never moves the widget.
        let width = WEEKDAYS.into_iter().map(label_width).max().unwrap_or(0)
            + MONTHS.into_iter().map(label_width).max().unwrap_or(0)
            + 2 * (b'0'..=b'9')
                .map(|ch| Self::advance(&glyphs[&ch]))
                .max()
                .unwrap_or(0)
            + label_width(",  ");
        let above = glyphs
            .values()
            .map(|glyph| glyph.metrics.gmptGlyphOrigin.y)
            .max()
            .unwrap_or(0);
        let below = glyphs
            .values()
            .map(|glyph| glyph.metrics.gmBlackBoxY as i32 - glyph.metrics.gmptGlyphOrigin.y)
            .max()
            .unwrap_or(0);
        Ok(Self {
            glyphs,
            width,
            top,
            baseline: top + above,
            below,
        })
    }

    fn advance(glyph: &Glyph) -> usize {
        glyph
            .metrics
            .gmBlackBoxX
            .max(glyph.metrics.gmCellIncX.max(0) as u32) as usize
    }

    fn draw(&self, pixels: &mut [u32], stride: usize, date: Date, palette: &[u32; 65]) {
        pixels[self.top as usize * stride..].fill(0);
        let label = date.label();
        let glyphs = label.bytes().map(|ch| &self.glyphs[&ch]);
        let width = glyphs.clone().map(Self::advance).sum::<usize>();
        let mut left = (stride - width) / 2;
        for glyph in glyphs {
            glyph.draw(pixels, stride, left, self.baseline, palette);
            left += Self::advance(glyph);
        }
    }
}

struct Dib {
    dc: MemoryDc,
    _bitmap: GdiObject,
    previous: HGDIOBJ,
    bits: NonNull<u32>,
    size: SIZE,
}

impl Dib {
    fn new(width: i32, height: i32) -> Result<Self> {
        let dc = MemoryDc::new()?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: The initialized header describes a top-down 32-bit bitmap and bits is writable.
        let handle = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }?;
        let bitmap = GdiObject::new(HGDIOBJ(handle.0))?;
        let bits: NonNull<u32> =
            NonNull::new(bits.cast()).ok_or_else(|| failure("GDI did not allocate pixels."))?;
        // SAFETY: The DIB owns width × height aligned 32-bit pixels. Initialize before borrowing.
        unsafe {
            bits.as_ptr()
                .write_bytes(0, width as usize * height as usize)
        };
        let previous = select(dc.0, bitmap.0)?;
        Ok(Self {
            dc,
            _bitmap: bitmap,
            previous,
            bits,
            size: SIZE {
                cx: width,
                cy: height,
            },
        })
    }

    fn pixels(&mut self) -> &mut [u32] {
        let len = self.size.cx as usize * self.size.cy as usize;
        // SAFETY: The selected DIB owns this initialized, aligned buffer for self's lifetime.
        // Rendering and submission are serialized on the UI thread, with no GDI writes to the DIB.
        unsafe { std::slice::from_raw_parts_mut(self.bits.as_ptr(), len) }
    }

    fn present(&self, hwnd: HWND, position: Option<POINT>) -> Result<()> {
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: The layered HWND and selected 32-bit DIB are live. All structs outlive this call.
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                position.as_ref().map(std::ptr::from_ref),
                Some(&self.size),
                Some(self.dc.0),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: Restore the default bitmap before deleting our bitmap or its DC.
        let _ = unsafe { SelectObject(self.dc.0, self.previous) };
    }
}

struct MemoryDc(HDC);

impl MemoryDc {
    fn new() -> Result<Self> {
        // SAFETY: A null source requests a fresh screen-compatible memory DC.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.0.is_null() {
            Err(failure("GDI could not create a memory DC."))
        } else {
            Ok(Self(dc))
        }
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: This DC came from CreateCompatibleDC and is owned by this guard.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct GdiObject(HGDIOBJ);

impl GdiObject {
    fn new(handle: HGDIOBJ) -> Result<Self> {
        if handle.0.is_null() {
            Err(failure("GDI could not create a font or bitmap."))
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for GdiObject {
    fn drop(&mut self) {
        // SAFETY: This object is owned by this guard and has been deselected from its DC.
        let _ = unsafe { DeleteObject(self.0) };
    }
}

struct Selection<'a> {
    dc: HDC,
    previous: HGDIOBJ,
    _object: &'a GdiObject,
}

impl<'a> Selection<'a> {
    fn new(dc: HDC, object: &'a GdiObject) -> Result<Self> {
        Ok(Self {
            dc,
            previous: select(dc, object.0)?,
            _object: object,
        })
    }
}

impl Drop for Selection<'_> {
    fn drop(&mut self) {
        // SAFETY: The DC and both objects are still live. Reinstall the prior selection.
        let _ = unsafe { SelectObject(self.dc, self.previous) };
    }
}

fn select(dc: HDC, object: HGDIOBJ) -> Result<HGDIOBJ> {
    // SAFETY: Callers supply live memory DC and bitmap or font handles.
    let previous = unsafe { SelectObject(dc, object) };
    if previous.0.is_null() {
        Err(failure("GDI could not select the clock font or bitmap."))
    } else {
        Ok(previous)
    }
}

fn failure(message: &str) -> Error {
    use windows::Win32::Foundation::E_FAIL;
    Error::new(E_FAIL, message)
}
