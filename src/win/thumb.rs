//! Miniaturas en vivo de otras ventanas. Las pinta Windows, como las de su barra de tareas: Brisa solo dice dónde y no
//! recibe la imagen.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const CLASS: PCWSTR = w!("BrisaMiniatura");

/// El ratón la atraviesa: lo atiende la ventana de Brisa que tiene debajo.
pub unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub struct Thumb {
    /// Una ventana del tamaño justo por miniatura: así Windows le redondea las esquinas.
    host: HWND,
    id: isize,
    /// Ancho entre alto.
    pub shape: f32,
    shown: bool,
}

impl Drop for Thumb {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.id);
            let _ = DestroyWindow(self.host);
        }
    }
}

impl Thumb {
    /// `None` con las minimizadas: Windows no guarda su imagen.
    pub fn new(of: HWND) -> Option<Self> {
        unsafe {
            if IsIconic(of).as_bool() {
                return None;
            }
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let host = CreateWindowExW(style, CLASS, w!("Brisa"), WS_POPUP, 0, 0, 1, 1, None, None, Some(GetModuleHandleW(None).ok()?.into()), None).ok()?;
            let Ok(id) = DwmRegisterThumbnail(host, of) else {
                let _ = DestroyWindow(host);
                return None;
            };
            let mut thumb = Self { host, id, shape: 1.6, shown: false };
            let size = DwmQueryThumbnailSourceSize(id).ok().filter(|s| s.cx > 0 && s.cy > 0)?;
            thumb.shape = size.cx as f32 / size.cy as f32;
            let round = DWMWCP_ROUNDSMALL;
            let _ = DwmSetWindowAttribute(host, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4);
            Some(thumb)
        }
    }

    pub fn place(&mut self, r: RECT) {
        let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: 0, top: 0, right: w, bottom: h },
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.id, &props);
            let flags = if self.shown { SWP_NOACTIVATE | SWP_NOZORDER } else { SWP_NOACTIVATE | SWP_SHOWWINDOW };
            let _ = SetWindowPos(self.host, Some(HWND_TOPMOST), r.left, r.top, w, h, flags);
        }
        self.shown = true;
    }
}

pub fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
