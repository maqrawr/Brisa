//! El vidrio: una ventana sin contenido, justo detrás de cada pieza de Brisa, que Windows rellena con lo que haya debajo,
//! desenfocado. Lo hace el compositor de Windows con la tarjeta gráfica; Brisa no captura la pantalla ni puede leer lo
//! que se ve a través. Encima, la pieza de siempre dibuja su tinte y su contenido.

use std::cell::Cell;

use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{Compositor, ContainerVisual, RectangleClip};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, Result, w};
use windows_numerics::Vector2;

use super::journal;

/// Lo que comparten todas las piezas de vidrio.
pub struct Engine {
    compositor: Compositor,
    _queue: DispatcherQueueController,
    broken: Cell<bool>,
}

impl Engine {
    /// `None` en versiones de Windows que no saben hacerlo: Brisa se ve entonces como siempre.
    pub fn start() -> Option<Self> {
        let options = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
        let start = || -> Result<Self> {
            let queue = unsafe { CreateDispatcherQueueController(options)? };
            let engine = Self { compositor: Compositor::new()?, _queue: queue, broken: Cell::new(false) };
            // Se prueba entera antes de contar con ella.
            Pane::new(&engine)?.cut(&engine, 1)?;
            Ok(engine)
        };
        start().inspect_err(|e| journal::note(&format!("Sin vidrio en este equipo: {} ({:#010x})", e.message(), e.code().0))).ok()
    }

    pub fn works(&self) -> bool {
        !self.broken.get()
    }
}

/// Dónde va el vidrio de una pieza.
#[derive(Clone, PartialEq)]
pub struct Spot {
    /// Esquina de la ventana de la pieza, en la pantalla.
    pub at: POINT,
    /// Las formas y el radio de sus esquinas, en unidades del dibujo de esa ventana.
    pub shapes: Vec<(D2D_RECT_F, f32)>,
    pub scale: f32,
    pub alpha: f32,
}

struct Pane {
    hwnd: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    /// Un recorte por cada trozo de vidrio.
    clips: Vec<RectangleClip>,
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Pane {
    fn new(engine: &Engine) -> Result<Self> {
        let c = &engine.compositor;
        let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        unsafe {
            // Una clase de Windows que no hace nada: el ratón lo atiende siempre la pieza de encima.
            let hwnd = CreateWindowExW(style, w!("Static"), w!("Brisa"), WS_POPUP | WS_DISABLED, 0, 0, 1, 1, None, None, Some(GetModuleHandleW(None)?.into()), None)?;
            let build = || -> Result<Self> {
                let on = BOOL(1);
                DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as *const _, 4)?;
                let target = c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?;
                let root = c.CreateContainerVisual()?;
                root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
                target.SetRoot(&root)?;
                Ok(Self { hwnd, _target: target, root, clips: Vec::new() })
            };
            build().inspect_err(|_| drop(DestroyWindow(hwnd)))
        }
    }

    /// Tantos trozos como haga falta, todos en la misma ventana.
    fn cut(&mut self, engine: &Engine, n: usize) -> Result<()> {
        if self.clips.len() == n {
            return Ok(());
        }
        let (c, all) = (&engine.compositor, self.root.Children()?);
        all.RemoveAll()?;
        self.clips.clear();
        for _ in 0..n {
            let clip = c.CreateRectangleClip()?;
            let back = c.CreateSpriteVisual()?;
            back.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            back.SetBrush(&c.CreateHostBackdropBrush()?)?;
            back.SetClip(&clip)?;
            all.InsertAtTop(&back)?;
            self.clips.push(clip);
        }
        Ok(())
    }

    fn place(&mut self, engine: &Engine, above: HWND, s: &Spot) -> Result<()> {
        self.cut(engine, s.shapes.len())?;
        let k = s.scale;
        let on_screen = |r: &D2D_RECT_F| {
            let (x, y) = (s.at.x as f32, s.at.y as f32);
            D2D_RECT_F { left: x + r.left * k, top: y + r.top * k, right: x + r.right * k, bottom: y + r.bottom * k }
        };
        let all: Vec<_> = s.shapes.iter().map(|(r, radius)| (on_screen(r), radius * k)).collect();
        let edge = |pick: fn(&D2D_RECT_F) -> f32, best: fn(f32, f32) -> f32| all.iter().map(|(r, _)| pick(r)).reduce(best).unwrap_or(0.0);
        let (x, y) = (edge(|r| r.left, f32::min).floor(), edge(|r| r.top, f32::min).floor());
        let (w, h) = ((edge(|r| r.right, f32::max).ceil() - x).max(1.0), (edge(|r| r.bottom, f32::max).ceil() - y).max(1.0));
        for (clip, (r, radius)) in self.clips.iter().zip(&all) {
            clip.SetLeft(r.left - x)?;
            clip.SetTop(r.top - y)?;
            clip.SetRight(r.right - x)?;
            clip.SetBottom(r.bottom - y)?;
            let round = Vector2 { X: *radius, Y: *radius };
            clip.SetTopLeftRadius(round)?;
            clip.SetTopRightRadius(round)?;
            clip.SetBottomLeftRadius(round)?;
            clip.SetBottomRightRadius(round)?;
        }
        self.root.SetOpacity(s.alpha.clamp(0.0, 1.0))?;
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER | SWP_NOREDRAW | SWP_NOCOPYBITS;
        unsafe { SetWindowPos(self.hwnd, Some(above), x as i32, y as i32, w as i32, h as i32, flags) }
    }
}

/// El vidrio de una pieza. Sin nada que mostrar no hay ventana: así no le cuesta nada a un juego o a un vídeo.
#[derive(Default)]
pub struct Glass {
    pane: Option<Pane>,
    spot: Option<Spot>,
}

impl Glass {
    /// Lo pone detrás de `above`, o lo quita con `None`.
    pub fn lay(&mut self, engine: Option<&Engine>, above: HWND, spot: Option<Spot>) {
        let (Some(engine), Some(spot)) = (engine.filter(|e| e.works()), spot) else {
            self.clear();
            return;
        };
        if self.spot.as_ref() == Some(&spot) && self.behind(above) {
            return;
        }
        let mut place = || -> Result<()> {
            let mut pane = match self.pane.take() {
                Some(p) => p,
                None => Pane::new(engine)?,
            };
            let placed = pane.place(engine, above, &spot);
            self.pane = Some(pane);
            placed
        };
        match place() {
            Ok(()) => self.spot = Some(spot),
            Err(e) => {
                journal::note(&format!("El vidrio falló y se apaga: {} ({:#010x})", e.message(), e.code().0));
                engine.broken.set(true);
                self.clear();
            }
        }
    }

    fn behind(&self, above: HWND) -> bool {
        self.pane.as_ref().is_some_and(|p| unsafe { GetWindow(above, GW_HWNDNEXT) }.is_ok_and(|h| h == p.hwnd))
    }

    /// Tras traer la pieza al frente, el vidrio la sigue.
    pub fn follow(&self, above: HWND) {
        if let Some(p) = &self.pane
            && !self.behind(above)
        {
            let _ = unsafe { SetWindowPos(p.hwnd, Some(above), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER) };
        }
    }

    pub fn clear(&mut self) {
        self.pane = None;
        self.spot = None;
    }
}
