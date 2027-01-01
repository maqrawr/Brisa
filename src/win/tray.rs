//! Los iconos de la bandeja, los de la "flechita".
//!
//! Un programa entrega su icono a la primera ventana de clase `Shell_TrayWnd` que encuentra. Brisa pone una delante de la
//! de Windows, toma nota y le pasa a Windows el mismo mensaje sin cambiarlo: la bandeja original sigue al día, y al cerrar
//! Brisa no falta nada. Es como lo hacen desde siempre los escritorios alternativos. No se lee ni se toca la memoria de
//! ningún programa.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

use super::{Event, TASKBAR_CREATED, apps, main_window, push, taskbar};
use crate::gifs::Picture;
use crate::tray::{Item, Notice, apply, parse};

pub type Icon = Item<Picture>;

const NIN_SELECT: u32 = WM_USER;
/// Marca de los avisos de `Shell_NotifyIcon` dentro de `WM_COPYDATA`.
const NOTIFY: usize = 1;

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
    static ANNOUNCED: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_CLICK: Cell<Option<(u32, u32, Instant)>> = const { Cell::new(None) };
}

/// Cuando Brisa pide a los programas que repitan sus iconos, el aviso también le llega a ella: ese no cuenta.
pub fn just_announced() -> bool {
    ANNOUNCED.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3))
}

pub fn with_icons<T>(read: impl FnOnce(&[Icon]) -> T) -> T {
    ICONS.with_borrow(|i| read(i))
}

/// Quita los de programas que ya no existen: si uno se cierra de golpe, no avisa.
pub fn forget_dead() {
    ICONS.with_borrow_mut(|all| all.retain(|i| unsafe { IsWindow(Some(window(i.window))) }.as_bool()));
}

/// Los identificadores de ventana caben en 32 bits, con signo.
fn window(id: u32) -> HWND {
    HWND(id as i32 as isize as *mut _)
}

pub struct Tray {
    hwnd: HWND,
}

impl Tray {
    pub fn open() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
            // Falla si ya estaba registrada, y no importa.
            RegisterClassW(&class);
            // Donde está la de Windows: hay programas que miran su posición para colocar sus avisos.
            let mut r = RECT::default();
            if let Some(real) = taskbar::real() {
                let _ = GetWindowRect(real, &mut r);
            }
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(style, w!("Shell_TrayWnd"), w!("Brisa"), WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, Some(instance.into()), None)?;
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
            let tray = Self { hwnd };
            tray.stay_first();
            tray.announce();
            Ok(tray)
        }
    }

    /// Los programas usan la primera ventana de esa clase, de delante hacia atrás. `false` si había que recolocarla.
    pub fn stay_first(&self) -> bool {
        unsafe {
            if FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).is_ok_and(|h| h == self.hwnd) {
                return true;
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            false
        }
    }

    /// Pide a los programas abiertos que vuelvan a entregar sus iconos, como cuando se reinicia el Explorador.
    pub fn announce(&self) {
        let message = TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed);
        ANNOUNCED.set(Some(Instant::now()));
        let _ = unsafe { SendNotifyMessageW(HWND_BROADCAST, message, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
        ICONS.with_borrow_mut(Vec::clear);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COPYDATA if lparam.0 != 0 => {
            // SAFETY: en WM_COPYDATA, `lparam` apunta a esta estructura y sus datos valen hasta que se responde.
            let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            let notice = (data.dwData == NOTIFY && !data.lpData.is_null())
                .then(|| parse(unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) }))
                .flatten();
            let ours = notice.is_some();
            if let Some(n) = notice {
                receive(n);
            }
            let theirs = forward(message, wparam, lparam);
            if ours { LRESULT(1) } else { theirs }
        }
        // El resto del trato con la barra de tareas es cosa de Windows. Los avisos generales ya le llegan por su cuenta.
        WM_COMMAND | WM_USER..0xC000 => forward(message, wparam, lparam),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn forward(message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(real) = taskbar::real() else { return LRESULT(0) };
    let mut result = 0usize;
    unsafe { SendMessageTimeoutW(real, message, wparam, lparam, SMTO_ABORTIFHUNG, 1500, Some(&mut result)) };
    LRESULT(result as isize)
}

fn receive(n: Notice) {
    let convert = |icon: u32| {
        // Wine (solo en pruebas) no deja usar el icono de otro programa.
        let sample = || unsafe { LoadIconW(None, PCWSTR(std::ptr::without_provenance(32512 + icon as usize % 7))) }.ok().filter(|_| cfg!(feature = "wine"));
        apps::icon_picture(HICON(icon as i32 as isize as *mut _)).or_else(|| apps::icon_picture(sample()?))
    };
    if ICONS.with_borrow_mut(|all| apply(all, n, convert)) {
        push(main_window(), Event::Tray);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Click {
    Left,
    Right,
}

/// Avisa al programa del clic como lo haría la bandeja de Windows.
pub fn click(target: u32, id: u32, click: Click) {
    let Some((callback, version)) = with_icons(|all| all.iter().find(|i| i.window == target && i.id == id).map(|i| (i.callback, i.version))) else { return };
    let hwnd = window(target);
    let mut at = POINT::default();
    let mut pid = 0;
    unsafe {
        let _ = GetCursorPos(&mut at);
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // Sin este permiso, su menú se abriría detrás o no se cerraría al hacer clic fuera.
        let _ = AllowSetForegroundWindow(pid);
    }
    let pair = |low: u32, high: u32| (low & 0xffff | high << 16) as usize;
    let send = |event: u32| {
        let (wparam, lparam) = if version >= 4 { (pair(at.x as u32, at.y as u32), pair(event, id) as isize) } else { (id as usize, event as isize) };
        let _ = unsafe { SendNotifyMessageW(hwnd, callback, WPARAM(wparam), LPARAM(lparam)) };
    };
    match click {
        Click::Left => {
            let limit = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
            let double = LAST_CLICK.get().is_some_and(|(w, i, t)| (w, i) == (target, id) && t.elapsed() < limit);
            LAST_CLICK.set((!double).then(|| (target, id, Instant::now())));
            send(if double { WM_LBUTTONDBLCLK } else { WM_LBUTTONDOWN });
            send(WM_LBUTTONUP);
            if version >= 3 && !double {
                send(NIN_SELECT);
            }
        }
        Click::Right => {
            send(WM_RBUTTONDOWN);
            send(WM_RBUTTONUP);
            if version >= 3 {
                send(WM_CONTEXTMENU);
            }
        }
    }
}
