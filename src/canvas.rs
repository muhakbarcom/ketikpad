//! Direct2D + DirectWrite drawing into an off-screen bitmap.

use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
            Imaging::IWICBitmapSource,
        },
    },
};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn grow(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + by * 2.0, self.h + by * 2.0)
    }

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn hex(rgb: u32, a: f32) -> Self {
        Self((rgb >> 16 & 255) as f32 / 255.0, (rgb >> 8 & 255) as f32 / 255.0, (rgb & 255) as f32 / 255.0, a)
    }

    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    size: SIZE,
}

impl Canvas {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            Ok(Self {
                brush: target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?,
                target,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                dc: CreateCompatibleDC(None),
                bitmap: HBITMAP::default(),
                bits: std::ptr::null_mut(),
                size: SIZE::default(),
            })
        }
    }

    /// A text format with a fixed line height, text centred within each line.
    pub fn font(&self, name: PCWSTR, size: f32, line: f32, weight: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
        unsafe {
            let f = self.write.CreateTextFormat(
                name,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-US"),
            )?;
            // Segoe UI's ascent and full height, in ems.
            let baseline = (line - size * 1.33) / 2.0 + size * 1.079;
            f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, baseline)?;
            Ok(f)
        }
    }

    /// A one-line format that ends in "…" when it does not fit.
    pub fn label_font(&self, name: PCWSTR, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
        unsafe {
            let f = self.write.CreateTextFormat(
                name,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-US"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let sign = self.write.CreateEllipsisTrimmingSign(&f)?;
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            f.SetTrimming(&trim, &sign)?;
            Ok(f)
        }
    }

    pub fn layout(&self, text: &[u16], font: &IDWriteTextFormat, width: f32) -> Result<IDWriteTextLayout> {
        unsafe { self.write.CreateTextLayout(text, font, width.max(1.0), f32::MAX) }
    }

    pub fn new_brush(&self, color: Color) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&color.d2d(), None) }
    }

    /// Prepares a frame of `w` × `h` pixels.
    pub fn begin(&mut self, w: i32, h: i32, scale: f32, background: Color) -> Result<()> {
        unsafe {
            if (self.size.cx, self.size.cy) != (w, h) {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let b = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
                SelectObject(self.dc, b.into());
                if !self.bitmap.0.is_null() {
                    let _ = DeleteObject(self.bitmap.into());
                }
                self.bitmap = b;
                self.bits = bits.cast();
                self.size = SIZE { cx: w, cy: h };
            }
            self.target.SetDpi(96.0 * scale, 96.0 * scale);
            self.target.BindDC(self.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.target.BeginDraw();
            self.target.Clear(Some(&background.d2d()));
        }
        Ok(())
    }

    pub fn end(&self) -> Result<()> {
        unsafe { self.target.EndDraw(None, None) }
    }

    /// Copies the finished frame to a window.
    pub fn blit(&self, to: HDC) {
        unsafe {
            let _ = BitBlt(to, 0, 0, self.size.cx, self.size.cy, Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    /// The finished frame as width, height and BGRX bytes.
    #[cfg(test)]
    pub fn pixels(&self) -> (i32, i32, &[u8]) {
        let (w, h) = (self.size.cx, self.size.cy);
        unsafe {
            let _ = GdiFlush();
            (w, h, std::slice::from_raw_parts(self.bits, (w * h * 4) as usize))
        }
    }

    fn ink(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color.d2d()) };
        &self.brush
    }

    pub fn fill(&self, r: Rect, color: Color) {
        unsafe { self.target.FillRectangle(&r.d2d(), self.ink(color)) }
    }

    pub fn fill_round(&self, r: Rect, radius: f32, color: Color) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.target.FillRoundedRectangle(&rr, self.ink(color)) }
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, width: f32, color: Color) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.target.DrawRoundedRectangle(&rr, self.ink(color), width, None) }
    }

    /// A floating panel: soft shadow, fill and hairline border.
    pub fn panel(&self, r: Rect, fill: Color, border: Color) {
        for i in 1..=6 {
            let mut s = r.grow(i as f32 * 1.5);
            s.y += 3.0;
            self.fill_round(s, 8.0 + i as f32 * 1.5, Color(0.0, 0.0, 0.0, 0.022));
        }
        self.fill_round(r, 8.0, fill);
        self.stroke_round(r, 8.0, 1.0, border);
    }

    pub fn text(&self, text: &str, font: &IDWriteTextFormat, r: Rect, color: Color, align: Align) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let _ = font.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            self.target.DrawText(
                &wide,
                font,
                &r.d2d(),
                self.ink(color),
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_layout(&self, layout: &IDWriteTextLayout, x: f32, y: f32, color: Color) {
        unsafe {
            self.target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                layout,
                self.ink(color),
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            )
        }
    }

    pub fn bitmap(&self, source: &IWICBitmapSource) -> Result<ID2D1Bitmap> {
        unsafe { self.target.CreateBitmapFromWicBitmap(source, None) }
    }

    pub fn draw_bitmap(&self, bitmap: &ID2D1Bitmap, r: Rect) {
        unsafe { self.target.DrawBitmap(bitmap, Some(&r.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
    }

    pub fn clip(&self, r: Rect) {
        unsafe { self.target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) }
    }

    pub fn unclip(&self) {
        unsafe { self.target.PopAxisAlignedClip() }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(self.bitmap.into());
            }
        }
    }
}
