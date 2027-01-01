//! Dibujo con Direct2D sobre una ventana en capas. Se usa el modo por software: el dock es pequeño, solo se dibuja
//! cuando algo cambia, y así no hace falta reservar memoria de la tarjeta gráfica ni despertarla.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindow, UpdateLayeredWindowIndirect};
use windows::core::{Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::apps::dib_header;
use crate::gifs::Picture;


#[derive(Clone, Copy)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub fn alpha(self, a: f32) -> Self {
        Self(self.0, self.1, self.2, self.3 * a)
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Time,
    Date,
    Label,
    Body,
    Big,
    Title,
    Field,
    /// La hora en el dock.
    Clock,
    /// Letras pequeñas y firmes.
    Tiny,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Cómo llega el dibujo a la pantalla.
pub enum Present {
    /// Ventana sin marco, con transparencia y colocada en ese punto.
    Layered { at: POINT, alpha: f32 },
    /// Ventana normal.
    Window,
}

struct Surface {
    dc: HDC,
    dib: HBITMAP,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Surface {
    fn new(width: i32, height: i32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &dib_header(width, height), DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(dib) => {
                    SelectObject(dc, dib.into());
                    Ok(Self { dc, dib, bits: bits as *mut u8, width, height })
                }
                Err(e) => {
                    let _ = DeleteDC(dc);
                    Err(e)
                }
            }
        }
    }
}

impl Surface {
    /// Direct2D puede mezclar sobre lo que ya había en vez de sustituirlo: sin esto quedarían rastros.
    /// `area` tiene que estar dentro de la superficie.
    fn clear(&mut self, area: &RECT) {
        for y in area.top..area.bottom {
            let from = (y * self.width + area.left) as usize * 4;
            // SAFETY: `bits` es la memoria de `dib` (4 bytes por píxel), viva mientras exista esta superficie.
            unsafe { std::ptr::write_bytes(self.bits.add(from), 0, (area.right - area.left).max(0) as usize * 4) };
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.dib.into());
        }
    }
}

pub struct Canvas {
    factory: ID2D1Factory,
    round: ID2D1StrokeStyle,
    bitmaps: RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
    /// Los degradados del vidrio, ya preparados: se repiten en cada dibujo.
    ramps: RefCell<HashMap<(u8, u32), ID2D1GradientStopCollection>>,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    fonts: [IDWriteTextFormat; 9],
    surface: RefCell<Surface>,
}

impl Canvas {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&Color(0.0, 0.0, 0.0, 1.0).d2d(), None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = |size: f32, weight| -> Result<IDWriteTextFormat> {
                let f = write.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))?;
                let dots = write.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let fonts = [
                font(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                font(11.5, DWRITE_FONT_WEIGHT_NORMAL)?,
                font(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                font(13.5, DWRITE_FONT_WEIGHT_NORMAL)?,
                font(38.0, DWRITE_FONT_WEIGHT_LIGHT)?,
                font(20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                font(21.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                font(20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                font(10.5, DWRITE_FONT_WEIGHT_BOLD)?,
            ];
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default() },
                None,
            )?;
            Ok(Self { factory, round, bitmaps: Default::default(), ramps: Default::default(), target, brush, write, fonts, surface: RefCell::new(Surface::new(1, 1)?) })
        }
    }

    pub fn bitmap(&self, p: &Picture) -> Result<ID2D1Bitmap> {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe { self.target.CreateBitmap(D2D_SIZE_U { width: p.width, height: p.height }, Some(p.pixels.as_ptr() as *const _), p.width * 4, &props) }
    }

    /// Imagen guardada por nombre: se carga una sola vez.
    pub fn cached(&self, key: &str, load: impl FnOnce() -> Option<Picture>) -> Option<ID2D1Bitmap> {
        if let Some(b) = self.bitmaps.borrow().get(key) {
            return b.clone();
        }
        let b = load().and_then(|p| self.bitmap(&p).ok());
        self.bitmaps.borrow_mut().insert(key.into(), b.clone());
        b
    }

    pub fn forget_pictures(&self) {
        self.bitmaps.borrow_mut().clear();
        self.ramps.borrow_mut().clear();
    }

    /// Dibuja un fotograma y lo entrega a la ventana.
    pub fn frame<T>(&self, hwnd: HWND, present: Present, width: i32, height: i32, scale: f32, paint: impl FnOnce(&Self) -> T) -> Result<T> {
        let mut surface = self.surface.borrow_mut();
        if (surface.width, surface.height) != (width, height) {
            *surface = Surface::new(width, height)?;
        }
        let all = RECT { left: 0, top: 0, right: width, bottom: height };
        surface.clear(&all);
        unsafe {
            self.target.BindDC(surface.dc, &all)?;
            self.target.BeginDraw();
            self.target.Clear(Some(&Color(0.0, 0.0, 0.0, 0.0).d2d()));
            self.target.SetTransform(&Matrix3x2::scale(scale, scale));
            let painted = paint(self);
            self.target.EndDraw(None, None)?;
            match present {
                Present::Layered { at, alpha } => {
                    let alpha = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
                    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
                    let size = SIZE { cx: width, cy: height };
                    let source = Some(&POINT { x: 0, y: 0 } as *const _);
                    UpdateLayeredWindow(hwnd, None, Some(&at), Some(&size), Some(surface.dc), source, COLORREF(0), Some(&blend), ULW_ALPHA)?;
                }
                Present::Window => {
                    let dc = GetDC(Some(hwnd));
                    let copied = BitBlt(dc, 0, 0, width, height, Some(surface.dc), 0, 0, SRCCOPY);
                    ReleaseDC(Some(hwnd), dc);
                    copied?;
                }
            }
            Ok(painted)
        }
    }

    /// Vuelve a dibujar solo un trozo del último fotograma de una ventana en capas. `false` si no hay fotograma de ese
    /// tamaño. Lo que se anima sin parar (un GIF, la música) no obliga así a rehacer todo lo demás.
    pub fn patch(&self, hwnd: HWND, width: i32, height: i32, scale: f32, area: D2D_RECT_F, paint: impl FnOnce(&Self)) -> Result<bool> {
        let mut surface = self.surface.borrow_mut();
        let area = RECT {
            left: ((area.left * scale).floor() as i32).max(0),
            top: ((area.top * scale).floor() as i32).max(0),
            right: ((area.right * scale).ceil() as i32).min(width),
            bottom: ((area.bottom * scale).ceil() as i32).min(height),
        };
        if (surface.width, surface.height) != (width, height) || area.left >= area.right || area.top >= area.bottom {
            return Ok(false);
        }
        surface.clear(&area);
        unsafe {
            self.target.BindDC(surface.dc, &area)?;
            self.target.BeginDraw();
            self.target.Clear(Some(&Color(0.0, 0.0, 0.0, 0.0).d2d()));
            self.target.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: -area.left as f32, M32: -area.top as f32 });
            paint(self);
            self.target.EndDraw(None, None)?;
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let (size, source) = (SIZE { cx: width, cy: height }, POINT::default());
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                psize: &size,
                hdcSrc: surface.dc,
                pptSrc: &source,
                pblend: &blend,
                dwFlags: ULW_ALPHA,
                prcDirty: &area,
                ..Default::default()
            };
            UpdateLayeredWindowIndirect(hwnd, &info).ok()?;
        }
        Ok(true)
    }

    /// Imagen que cambia de vez en cuando: solo se guarda la última.
    pub fn cached_last(&self, name: &str, id: u32, load: impl FnOnce() -> Option<Picture>) -> Option<ID2D1Bitmap> {
        let key = format!("{name}{id}");
        if !self.bitmaps.borrow().contains_key(&key) {
            self.bitmaps.borrow_mut().retain(|k, _| !k.starts_with(name));
        }
        self.cached(&key, load)
    }

    fn color(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2d()) };
        &self.brush
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f32, c: Color) {
        unsafe { self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, self.color(c)) };
    }

    pub fn outline(&self, r: D2D_RECT_F, radius: f32, width: f32, c: Color) {
        unsafe { self.target.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, self.color(c), width, None) };
    }

    /// El borde del vidrio: la luz viene de arriba y se apaga hacia el centro.
    pub fn rim(&self, r: D2D_RECT_F, radius: f32, strength: f32) {
        let light = |a: f32| {
            let a = a * strength;
            // Como en `fill_gradient`: Wine olvida premultiplicar.
            let v = if cfg!(feature = "wine") { a } else { 1.0 };
            D2D1_COLOR_F { r: v, g: v, b: v, a }
        };
        let paint = || -> Result<()> { unsafe {
            let stops = [(0.0, 0.62), (0.3, 0.14), (0.75, 0.10), (1.0, 0.3)].map(|(position, a)| D2D1_GRADIENT_STOP { position, color: light(a) });
            let stops = self.ramp((0, strength.to_bits()), &stops)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.left, Y: r.top }, endPoint: Vector2 { X: r.left, Y: r.bottom } };
            let brush = self.target.CreateLinearGradientBrush(&line, None, &stops)?;
            self.target.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush, 1.2, None);
            Ok(())
        } };
        if paint().is_err() {
            self.outline(r, radius, 1.0, Color(1.0, 1.0, 1.0, 0.2 * strength));
        }
    }

    fn ramp(&self, key: (u8, u32), stops: &[D2D1_GRADIENT_STOP]) -> Result<ID2D1GradientStopCollection> {
        if let Some(r) = self.ramps.borrow().get(&key) {
            return Ok(r.clone());
        }
        let made = unsafe { self.target.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)? };
        self.ramps.borrow_mut().insert(key, made.clone());
        Ok(made)
    }

    /// El reflejo del vidrio `whole`, solo en el trozo `r`.
    pub fn sheen(&self, r: D2D_RECT_F, radius: f32, whole: D2D_RECT_F, strength: f32) {
        let light = |a: f32| D2D1_COLOR_F { r: if cfg!(feature = "wine") { a } else { 1.0 }, g: if cfg!(feature = "wine") { a } else { 1.0 }, b: if cfg!(feature = "wine") { a } else { 1.0 }, a };
        // La mitad de abajo es transparente del todo: no se pinta.
        let half = (whole.top + whole.bottom) / 2.0;
        let paint = || -> Result<()> { unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: light(0.1 * strength) }, D2D1_GRADIENT_STOP { position: 1.0, color: light(0.0) }];
            let stops = self.ramp((1, strength.to_bits()), &stops)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: whole.left, Y: whole.top }, endPoint: Vector2 { X: whole.left, Y: half } };
            let brush = self.target.CreateLinearGradientBrush(&line, None, &stops)?;
            self.target.PushAxisAlignedClip(&D2D_RECT_F { bottom: r.bottom.min(half), ..r }, D2D1_ANTIALIAS_MODE_ALIASED);
            if radius > 0.0 {
                self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
            } else {
                self.target.FillRectangle(&r, &brush);
            }
            self.target.PopAxisAlignedClip();
            Ok(())
        } };
        let _ = paint();
    }

    /// Degradado vertical, para el brillo del vidrio.
    pub fn fill_gradient(&self, r: D2D_RECT_F, radius: f32, top: Color, bottom: Color) {
        // Wine (solo en pruebas) olvida premultiplicar los degradados.
        let fix = |c: Color| if cfg!(feature = "wine") { Color(c.0 * c.3, c.1 * c.3, c.2 * c.3, c.3) } else { c };
        let (top, bottom) = (fix(top), fix(bottom));
        let paint = || -> Result<()> { unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: top.d2d() }, D2D1_GRADIENT_STOP { position: 1.0, color: bottom.d2d() }];
            let stops = self.target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.left, Y: r.top }, endPoint: Vector2 { X: r.left, Y: r.bottom } };
            let brush = self.target.CreateLinearGradientBrush(&line, None, &stops)?;
            self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
            Ok(())
        } };
        if paint().is_err() {
            self.fill(r, radius, bottom);
        }
    }

    pub fn image(&self, bitmap: &ID2D1Bitmap, r: D2D_RECT_F, opacity: f32) {
        unsafe { self.target.DrawBitmap(bitmap, Some(&r), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    }

    /// Recorta la imagen a un rectángulo redondeado, llenándolo sin deformarla.
    pub fn image_rounded(&self, bitmap: &ID2D1Bitmap, r: D2D_RECT_F, radius: f32, opacity: f32) {
        unsafe {
            let size = bitmap.GetSize();
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let k = (w / size.width).max(h / size.height);
            let (x, y) = (r.left + (w - size.width * k) / 2.0, r.top + (h - size.height * k) / 2.0);
            let props = D2D1_BRUSH_PROPERTIES { opacity, transform: Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y } };
            if let Ok(brush) = self.target.CreateBitmapBrush(bitmap, None, Some(&props)) {
                self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
            }
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
        unsafe { self.target.DrawLine(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 }, self.color(c), width, &self.round) };
    }

    pub fn disc(&self, x: f32, y: f32, radius: f32, c: Color) {
        unsafe { self.target.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius }, self.color(c)) };
    }

    pub fn ring(&self, x: f32, y: f32, radius: f32, width: f32, c: Color) {
        unsafe { self.target.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius }, self.color(c), width, None) };
    }

    /// Une los puntos; cerrado se rellena, abierto se traza con `width`.
    pub fn path(&self, points: &[(f32, f32)], fill: bool, width: f32, c: Color) {
        let Some((first, rest)) = points.split_first() else { return };
        let _ = || -> Result<()> {
            unsafe {
                let g = self.factory.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(Vector2 { X: first.0, Y: first.1 }, if fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
                for p in rest {
                    sink.AddLine(Vector2 { X: p.0, Y: p.1 });
                }
                sink.EndFigure(if fill { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                sink.Close()?;
                if fill {
                    self.target.FillGeometry(&g, self.color(c), None);
                } else {
                    self.target.DrawGeometry(&g, self.color(c), width, &self.round);
                }
            }
            Ok(())
        }();
    }

    pub fn clip(&self, r: D2D_RECT_F, paint: impl FnOnce()) {
        unsafe { self.target.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        paint();
        unsafe { self.target.PopAxisAlignedClip() };
    }

    pub fn text(&self, text: &str, font: Font, align: Align, r: D2D_RECT_F, c: Color) {
        let text: Vec<u16> = text.encode_utf16().collect();
        let format = &self.fonts[font as usize];
        let align = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let _ = format.SetTextAlignment(align);
            self.target.DrawText(&text, format, &r, self.color(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn text_width(&self, text: &str, font: Font) -> f32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let measured = self.write.CreateTextLayout(&text, &self.fonts[font as usize], 2000.0, 100.0).and_then(|l| l.GetMetrics(&mut m));
            if measured.is_ok() { m.widthIncludingTrailingWhitespace } else { text.len() as f32 * 7.0 }
        }
    }
}

pub fn rect(left: f32, top: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right: left + width, bottom: top + height }
}

pub fn grow(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}
