//! A transparent, per-pixel-alpha surface drawn with Direct2D.
use crate::themes::{self, Theme};
use std::cell::RefCell;
use std::collections::HashMap;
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
use windows_numerics::{Matrix3x2, Vector2};

pub const TEXT: &str = "Segoe UI Variable Text";
pub const ICONS: &str = "Segoe Fluent Icons";

/// The size of a picture from elsewhere. A small file can claim to be enormous, and unpacking that
/// would use up the memory.
pub fn reasonable(frame: &IWICBitmapFrameDecode) -> Result<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe { frame.GetSize(&mut w, &mut h)? };
    if w == 0 || h == 0 || w > 12_000 || h > 12_000 || w * h > 64_000_000 {
        return Err(Error::empty());
    }
    Ok((w, h))
}

pub struct Factories {
    pub d2d: ID2D1Factory,
    pub write: IDWriteFactory,
    pub wic: IWICImagingFactory,
    /// Text styles are reused instead of being rebuilt for every frame.
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
}

type FormatKey = (u32, bool, u8, &'static str, bool);

impl Factories {
    pub fn new() -> Result<Factories> {
        unsafe {
            Ok(Factories {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                formats: Default::default(),
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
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

/// Is a light theme on?
pub fn light() -> bool {
    themes::now().light
}

pub fn pick(dark: u32, bright: u32) -> u32 {
    if light() { bright } else { dark }
}

/// Everything is written for the plain dark look, with white text. Here it gets the theme's colours.
/// White that has to stay white, on a coloured button for example, is ALWAYS_WHITE.
pub const ALWAYS_WHITE: u32 = 0xfefefe;

fn tone(c: D2D1_COLOR_F, t: &Theme) -> D2D1_COLOR_F {
    let part = |v: f32| (v * 255.0).round() as u32;
    let rgb = part(c.r) << 16 | part(c.g) << 8 | part(c.b);
    match rgb {
        0xffffff => rgba(t.text, if t.strong && c.a > 0.4 { c.a.max(0.92) } else { c.a }),
        0x8e8e93 => rgba(t.soft, c.a),
        0xffd60a if t.light => rgba(0x8f6b00, c.a),
        0xff9f0a if t.light => rgba(0xb25a00, c.a),
        _ => c,
    }
}

fn brightness(c: D2D1_COLOR_F) -> f32 {
    0.3 * c.r + 0.59 * c.g + 0.11 * c.b
}

/// Black or white, whichever can be read on this colour.
pub fn on(c: D2D1_COLOR_F) -> D2D1_COLOR_F {
    rgba(if brightness(c) > 0.45 { 0x000000 } else { ALWAYS_WHITE }, 1.0)
}

/// An accent colour moved just far enough to be seen on the background.
pub fn readable(rgb: u32, light: bool) -> u32 {
    let (c, mut moved) = (rgba(rgb, 1.0), rgb);
    let (now, limit) = (brightness(c), if light { 0.38 } else { 0.3 });
    let each = |change: &dyn Fn(f32) -> f32| [c.r, c.g, c.b].iter().fold(0, |sum, v| sum << 8 | (change(*v) * 255.0).round() as u32);
    if light && now > limit {
        moved = each(&|v| v * limit / now);
    } else if !light && now < limit {
        let t = (limit - now) / (1.0 - now);
        moved = each(&|v| v + (1.0 - v) * t);
    }
    moved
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
    /// Multiplies every colour, for fading content in.
    pub opacity: std::cell::Cell<f32>,
}

impl Painter<'_> {
    fn brush(&self, c: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
        let c = tone(c, themes::now());
        let c = D2D1_COLOR_F { a: c.a * self.opacity.get(), ..c };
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

    fn format(&self, size: f32, bold: bool, align: Align, font: &'static str, wrap: bool) -> Option<IDWriteTextFormat> {
        let key = (size.to_bits(), bold, align as u8, font, wrap);
        if let Some(found) = self.f.formats.borrow().get(&key) {
            return Some(found.clone());
        }
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let format = self
                .f
                .write
                .CreateTextFormat(&HSTRING::from(font), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))
                .ok()?;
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
            self.f.formats.borrow_mut().insert(key, format.clone());
            Some(format)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, s: &str, r: Rect, size: f32, bold: bool, color: D2D1_COLOR_F, align: Align, font: &'static str, wrap: bool) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        if let (Some(format), Some(brush)) = (self.format(size, bold, align, font, wrap), self.brush(color)) {
            unsafe { self.rt.DrawText(&wide, &format, &r.d2d(), &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL) };
        }
    }

    /// A colour picture character, centred.
    pub fn emoji(&self, s: &str, r: Rect, size: f32) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        if let (Some(format), Some(brush)) = (self.format(size, false, Align::Center, "Segoe UI Emoji", false), self.brush(rgba(0xffffff, 1.0))) {
            unsafe { self.rt.DrawText(&wide, &format, &r.d2d(), &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL) };
        }
    }

    /// Width of one line of text.
    pub fn measure(&self, s: &str, size: f32, bold: bool) -> f32 {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let Some(format) = self.format(size, bold, Align::Left, TEXT, false) else { return 0.0 };
        unsafe {
            let Ok(layout) = self.f.write.CreateTextLayout(&wide, &format, 4000.0, 100.0) else { return 0.0 };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            match layout.GetMetrics(&mut metrics) {
                Ok(()) => metrics.width,
                Err(_) => 0.0,
            }
        }
    }

    /// A line that slides back and forth when it is too long to fit.
    #[allow(clippy::too_many_arguments)]
    pub fn marquee(&self, s: &str, r: Rect, size: f32, bold: bool, color: D2D1_COLOR_F, seconds: f32) {
        let width = self.measure(s, size, bold);
        if width <= r.w {
            return self.text(s, r, size, bold, color, Align::Left, TEXT, false);
        }
        let travel = width - r.w + 2.0;
        let (hold, slide) = (1.6, travel / 28.0);
        let t = seconds % (2.0 * (hold + slide));
        let offset = if t < hold {
            0.0
        } else if t < hold + slide {
            (t - hold) * 28.0
        } else if t < 2.0 * hold + slide {
            travel
        } else {
            travel - (t - 2.0 * hold - slide) * 28.0
        };
        self.clip(r);
        self.text(s, Rect::new(r.x - offset, r.y, width + 4.0, r.h), size, bold, color, Align::Left, TEXT, false);
        self.unclip();
    }

    /// Moves the origin, so a card can be drawn with room around it for its shadow.
    pub fn offset(&self, x: f32, y: f32) {
        unsafe { self.rt.SetTransform(&Matrix3x2::translation(x, y)) };
    }

    /// A soft shadow made of stacked, faint rounded rectangles.
    pub fn shadow(&self, r: Rect, radius: f32, spread: i32) {
        for i in (1..=spread).rev() {
            let g = i as f32;
            let grown = Rect::new(r.x - g, r.y - g + 3.0, r.w + g * 2.0, r.h + g * 2.0);
            self.round(grown, radius + g, rgba(0x000000, 0.022));
        }
    }

    /// A rounded rectangle shaded from top to bottom.
    pub fn gradient(&self, r: Rect, radius: f32, top: D2D1_COLOR_F, bottom: D2D1_COLOR_F) {
        let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: top }, D2D1_GRADIENT_STOP { position: 1.0, color: bottom }];
        unsafe {
            let Ok(list) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: r.x, Y: r.y },
                endPoint: Vector2 { X: r.x, Y: r.y + r.h },
            };
            if let Ok(brush) = self.rt.CreateLinearGradientBrush(&line, None, &list) {
                brush.SetOpacity(self.opacity.get());
                let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
                self.rt.FillRoundedRectangle(&rr, &brush);
            }
        }
    }

    /// A ring gauge, filled clockwise from the top.
    pub fn ring(&self, x: f32, y: f32, radius: f32, width: f32, fraction: f32, color: D2D1_COLOR_F) {
        let point = |turn: f32| {
            let a = (turn - 0.25) * std::f32::consts::TAU;
            Vector2 { X: x + radius * a.cos(), Y: y + radius * a.sin() }
        };
        let fraction = fraction.clamp(0.01, 0.999);
        unsafe {
            if let Some(track) = self.brush(rgba(0xffffff, 0.10)) {
                let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
                self.rt.DrawEllipse(&e, &track, width, None);
            }
            let Ok(path) = self.f.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(point(0.0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: point(fraction),
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if fraction > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            let caps = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                miterLimit: 1.0,
                ..Default::default()
            };
            if let (Ok(style), Some(brush)) = (self.f.d2d.CreateStrokeStyle(&caps, None), self.brush(color)) {
                self.rt.DrawGeometry(&path, &brush, width, &style);
            }
        }
    }

    /// A progress or level bar.
    pub fn bar(&self, r: Rect, fraction: f32, color: D2D1_COLOR_F) {
        self.round(r, r.h / 2.0, rgba(0xffffff, 0.14));
        let w = (r.w * fraction.clamp(0.0, 1.0)).max(r.h);
        self.round(Rect { w, ..r }, r.h / 2.0, color);
    }

    /// One bar per sound band, bass on the left.
    pub fn equalizer(&self, x: f32, middle: f32, height: f32, levels: [f32; 4], color: D2D1_COLOR_F) {
        for (i, level) in levels.into_iter().enumerate() {
            let h = 3.0 + (height - 3.0) * level.clamp(0.0, 1.0);
            self.round(Rect::new(x + i as f32 * 5.0, middle - h / 2.0, 3.0, h), 1.5, color);
        }
    }

    /// Stretches a tiny picture across a rounded rectangle, giving a soft wash of its colours.
    pub fn wash(&self, source: &IWICBitmapSource, r: Rect, radius: f32, strength: f32) {
        unsafe {
            let Ok(bitmap) = self.rt.CreateBitmapFromWicBitmap(source, None) else { return };
            let Ok(brush) = self.rt.CreateBitmapBrush(&bitmap, None, None) else { return };
            let size = bitmap.GetSize();
            // Reach from the centre of the first pixel to the centre of the last.
            let (sx, sy) = (r.w / (size.width - 1.0).max(1.0), r.h / (size.height - 1.0).max(1.0));
            brush.SetTransform(&Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: r.x - sx / 2.0, M32: r.y - sy / 2.0 });
            brush.SetOpacity(strength * self.opacity.get());
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// A plain picture, such as a file icon.
    pub fn picture(&self, source: &IWICBitmapSource, r: Rect) {
        unsafe {
            if let Ok(bitmap) = self.rt.CreateBitmapFromWicBitmap(source, None) {
                self.rt.DrawBitmap(&bitmap, Some(&r.d2d()), self.opacity.get(), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
    }

    /// Album art with rounded corners, or a placeholder.
    pub fn art(&self, art: Option<&IWICBitmapSource>, r: Rect, radius: f32) {
        self.round(r, radius, rgba(pick(0x2c2c2e, 0xd9d9de), 1.0));
        let Some(source) = art else {
            self.text("\u{E8D6}", r, r.w * 0.4, false, rgba(0x8e8e93, 1.0), Align::Center, ICONS, false);
            return;
        };
        unsafe {
            let Ok(bitmap) = self.rt.CreateBitmapFromWicBitmap(source, None) else { return };
            let Ok(brush) = self.rt.CreateBitmapBrush(&bitmap, None, None) else { return };
            let size = bitmap.GetSize();
            brush.SetTransform(&Matrix3x2 { M11: r.w / size.width, M12: 0.0, M21: 0.0, M22: r.h / size.height, M31: r.x, M32: r.y });
            brush.SetOpacity(self.opacity.get());
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }
}

/// The picture behind the music bars.
pub struct Behind {
    pub area: Rect,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pixels: Vec<u32>,
}

/// Memory bitmap that is pushed to a layered window.
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
    target: RefCell<ID2D1DCRenderTarget>,
    props: D2D1_RENDER_TARGET_PROPERTIES,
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
                // These pictures are small. Drawing them on the processor avoids loading the whole
                // graphics driver, and copying every frame back from the graphics card.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            };
            let target = RefCell::new(Surface::target(f, &props, dc, w, h)?);
            Ok(Surface { dc, bitmap, old, bits: bits.cast(), w, h, target, props })
        }
    }

    fn target(f: &Factories, props: &D2D1_RENDER_TARGET_PROPERTIES, dc: HDC, w: i32, h: i32) -> Result<ID2D1DCRenderTarget> {
        unsafe {
            let target = f.d2d.CreateDCRenderTarget(props)?;
            target.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            Ok(target)
        }
    }

    pub fn paint(&self, f: &Factories, draw: impl FnOnce(&Painter)) {
        unsafe {
            let Ok(rt) = self.target.borrow().cast::<ID2D1RenderTarget>() else { return };
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0, 0.0)));
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            draw(&Painter { rt: rt.clone(), f, opacity: 1.0.into() });
            if let Err(e) = rt.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    if let Ok(fresh) = Surface::target(f, &self.props, self.dc, self.w, self.h) {
                        *self.target.borrow_mut() = fresh;
                    }
                } else {
                    crate::config::log(&format!("draw failed: {e}"));
                }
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

    /// The pixels, once Windows has finished drawing them. Not to be kept while painting.
    #[allow(clippy::mut_from_ref)]
    fn raw(&self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits.cast::<u32>(), (self.w * self.h) as usize)
        }
    }

    /// Remembers the picture behind the music bars.
    pub fn behind(&self, area: Rect) -> Behind {
        let px = |v: f32| (v * self.props.dpiX / 96.0).round() as i32;
        let (x, y) = (px(area.x).clamp(0, self.w), px(area.y).clamp(0, self.h));
        let (w, h) = (px(area.w).min(self.w - x), px(area.h).min(self.h - y));
        let all = self.raw();
        let pixels = (y..y + h).flat_map(|row| &all[(row * self.w + x) as usize..][..w as usize]).copied().collect();
        Behind { area, x, y, w, h, pixels }
    }

    /// Draws the music bars over what was behind them. Done by hand: for something this small,
    /// starting up Direct2D takes far longer than the drawing.
    pub fn bars(&self, b: &Behind, levels: [f32; 4], color: u32) {
        let scale = self.props.dpiX / 96.0;
        let all = self.raw();
        for row in 0..b.h {
            for col in 0..b.w {
                let i = (row * b.w + col) as usize;
                let (x, y) = ((b.x + col) as f32 + 0.5, (b.y + row) as f32 + 0.5);
                // How much of this pixel a bar covers: bars are lines with round ends.
                let cover = levels.iter().enumerate().fold(0.0f32, |most, (n, level)| {
                    let half = (3.0 + 17.0 * level.clamp(0.0, 1.0)) / 2.0 * scale;
                    let (cx, cy) = ((b.area.x + 2.0 + n as f32 * 5.0 + 1.5) * scale, (b.area.y + b.area.h / 2.0) * scale);
                    let up = ((y - cy).abs() - (half - 1.5 * scale)).max(0.0);
                    most.max((1.5 * scale - (x - cx).hypot(up) + 0.5).clamp(0.0, 1.0))
                });
                let under = b.pixels[i];
                let mixed = (0..3).fold(0xff00_0000, |sum, c| {
                    let (a, z) = ((under >> (8 * c) & 255) as f32, (color >> (8 * c) & 255) as f32);
                    sum | ((a + (z - a) * cover + 0.5) as u32) << (8 * c)
                });
                all[((b.y + row) * self.w + b.x + col) as usize] = mixed;
            }
        }
    }

    /// Shows only the part with the bars.
    pub fn present_part(&self, hwnd: HWND, b: &Behind) {
        unsafe {
            let (size, source) = (SIZE { cx: self.w, cy: self.h }, POINT::default());
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let dirty = RECT { left: b.x, top: b.y, right: b.x + b.w, bottom: b.y + b.h };
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                psize: &size,
                hdcSrc: self.dc,
                pptSrc: &source,
                pblend: &blend,
                dwFlags: ULW_ALPHA,
                prcDirty: &dirty,
                ..Default::default()
            };
            let _ = UpdateLayeredWindowIndirect(hwnd, &info);
        }
    }

    pub fn pixels(&self) -> Vec<u32> {
        self.raw().to_vec()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_looks_can_be_read() {
        let same = |c: D2D1_COLOR_F, rgb: u32| (c.r, c.g, c.b) == (rgba(rgb, 1.0).r, rgba(rgb, 1.0).g, rgba(rgb, 1.0).b);
        let (dark, light) = (&themes::THEMES[0], &themes::THEMES[1]);
        let t = tone(rgba(0xffffff, 0.5), light);
        assert!(same(t, 0x1c1c1e) && t.a == 0.5);
        assert!(same(tone(rgba(ALWAYS_WHITE, 1.0), light), ALWAYS_WHITE) && same(tone(rgba(0xffffff, 1.0), dark), 0xffffff));
        for rgb in [0x000000, 0xffffff, 0x0a84ff, 0xffff00, 0x200040, 0xdd99ee] {
            assert!(brightness(rgba(readable(rgb, true), 1.0)) < 0.39, "{rgb:06x}");
            assert!(brightness(rgba(readable(rgb, false), 1.0)) > 0.29, "{rgb:06x}");
        }
        assert_eq!(readable(0xdd99ee, false), 0xdd99ee);
        assert!(same(on(rgba(0xffffff, 1.0)), 0) && same(on(rgba(0x200040, 1.0)), ALWAYS_WHITE));
    }
}
