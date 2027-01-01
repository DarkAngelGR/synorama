//! A transparent, per-pixel-alpha surface drawn with Direct2D.
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

pub const TEXT: &str = "Segoe UI Variable Text";
pub const ICONS: &str = "Segoe Fluent Icons";

pub struct Factories {
    pub d2d: ID2D1Factory,
    pub write: IDWriteFactory,
    pub wic: IWICImagingFactory,
}

impl Factories {
    pub fn new() -> Result<Factories> {
        unsafe {
            Ok(Factories {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
            })
        }
    }
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

pub fn rgba(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Drawing commands, in device independent pixels.
pub struct Painter<'a> {
    pub rt: ID2D1RenderTarget,
    pub f: &'a Factories,
}

impl Painter<'_> {
    fn brush(&self, c: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&c, None).ok() }
    }

    pub fn round(&self, r: Rect, radius: f32, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.rt.FillRoundedRectangle(&rr, &b) };
        }
    }

    pub fn outline(&self, r: Rect, radius: f32, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.rt.DrawRoundedRectangle(&rr, &b, 1.0, None) };
        }
    }

    pub fn circle(&self, x: f32, y: f32, radius: f32, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
            unsafe { self.rt.FillEllipse(&e, &b) };
        }
    }

    pub fn clip(&self, r: Rect) {
        unsafe { self.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    pub fn unclip(&self) {
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, s: &str, r: Rect, size: f32, bold: bool, color: D2D1_COLOR_F, align: Align, font: &str, wrap: bool) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let Ok(format) = self.f.write.CreateTextFormat(
                &HSTRING::from(font),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            ) else {
                return;
            };
            let _ = format.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if wrap {
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.f.write.CreateEllipsisTrimmingSign(&format) {
                    let _ = format.SetTrimming(&trim, &sign);
                }
            }
            if let Some(b) = self.brush(color) {
                self.rt.DrawText(&wide, &format, &r.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }

    /// Album art with a placeholder behind it.
    pub fn art(&self, art: Option<&IWICBitmapSource>, r: Rect) {
        self.round(r, 8.0, rgba(0x2c2c2e, 1.0));
        if let Some(source) = art {
            unsafe {
                if let Ok(bitmap) = self.rt.CreateBitmapFromWicBitmap(source, None) {
                    self.rt.DrawBitmap(&bitmap, Some(&r.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
            }
        }
    }
}

/// Memory bitmap that is pushed to a layered window.
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
    target: ID2D1DCRenderTarget,
}

impl Surface {
    pub fn new(f: &Factories, w: i32, h: i32, scale: f32) -> Result<Surface> {
        unsafe {
            let dc = CreateCompatibleDC(None);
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
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, bitmap.into());
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            };
            let target = f.d2d.CreateDCRenderTarget(&props)?;
            target.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            Ok(Surface { dc, bitmap, old, bits: bits.cast(), w, h, target })
        }
    }

    pub fn paint(&self, f: &Factories, draw: impl FnOnce(&Painter)) {
        unsafe {
            let Ok(rt) = self.target.cast::<ID2D1RenderTarget>() else { return };
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0, 0.0)));
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            draw(&Painter { rt: rt.clone(), f });
            if let Err(e) = rt.EndDraw(None, None) {
                crate::config::log(&format!("draw failed: {e}"));
            }
        }
    }

    pub fn present(&self, hwnd: HWND) {
        unsafe {
            let size = SIZE { cx: self.w, cy: self.h };
            let source = POINT::default();
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd, None, None, Some(&size), Some(self.dc), Some(&source), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }

    /// Writes the picture as a BMP file (used by --snapshot).
    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        let len = (self.w * self.h * 4) as usize;
        let pixels = unsafe { std::slice::from_raw_parts(self.bits, len) };
        let mut out = Vec::with_capacity(len + 54);
        out.extend_from_slice(b"BM");
        for v in [(len + 54) as u32, 0, 54, 40, self.w as u32, (-self.h) as u32, 1 | (32 << 16), 0, len as u32, 0, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(pixels);
        std::fs::write(path, out)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
