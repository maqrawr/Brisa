//! Trato con el escritorio de Windows: tema, posición, portapapeles y teclas.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_SUCCESS, GlobalFree, HANDLE, HWND, POINT, RECT};
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, SystemParametersInfoW};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::WM_APPBAR;
use super::draw::Color;
use crate::config::{self, Config};
use crate::config::Edge;
use crate::layout::{self, Bar};

pub struct Style {
    pub dark: bool,
    pub accent: Color,
    pub animate: bool,
    /// Los efectos de transparencia de Windows, que también se apagan con el ahorro de batería.
    pub transparent: bool,
}

pub fn read_style() -> Style {
    unsafe {
        let mut light = 0u32;
        let mut size = 4u32;
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let read = RegGetValueW(HKEY_CURRENT_USER, key, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut light as *mut _ as *mut _), Some(&mut size));
        let (mut argb, mut opaque) = (0u32, BOOL(0));
        let accent = match DwmGetColorizationColor(&mut argb, &mut opaque) {
            Ok(()) if argb & 0xff_ffff != 0 => {
                let c = |shift: u32| (argb >> shift & 0xff) as f32 / 255.0;
                Color(c(16), c(8), c(0), 1.0)
            }
            _ => Color(0.0, 0.47, 0.84, 1.0),
        };
        let mut animate = BOOL(1);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut animate as *mut _ as *mut _), Default::default());
        let (mut clear, mut size) = (1u32, 4u32);
        let known = RegGetValueW(HKEY_CURRENT_USER, key, w!("EnableTransparency"), RRF_RT_REG_DWORD, None, Some(&mut clear as *mut _ as *mut _), Some(&mut size)) == ERROR_SUCCESS;
        let mut power = SYSTEM_POWER_STATUS::default();
        let saving = GetSystemPowerStatus(&mut power).is_ok() && power.SystemStatusFlag == 1;
        Style { dark: !(read == ERROR_SUCCESS && light == 1), accent, animate: animate.as_bool(), transparent: !(known && clear == 0) && !saving }
    }
}

fn monitor() -> MONITORINFO {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut info) };
    info
}

pub fn screen() -> RECT {
    monitor().rcMonitor
}

/// La pantalla y su zona de trabajo. Si cambian sin que Windows avise, el dock quedaría fuera de la vista.
pub fn areas() -> (RECT, RECT) {
    let m = monitor();
    (m.rcMonitor, m.rcWork)
}

pub fn today() -> crate::calendar::Date {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    crate::calendar::Date { year: t.wYear as i32, month: t.wMonth as i32, day: t.wDay as i32 }
}

/// En qué día empieza la semana según Windows. 0 = lunes.
pub fn first_weekday() -> usize {
    let mut buf = [0u16; 4];
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    (buf[0] as usize).wrapping_sub('0' as usize).min(6)
}

/// Cuánto hace que nadie toca el teclado ni el ratón.
pub fn idle() -> Duration {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let known = unsafe { GetLastInputInfo(&mut last) }.as_bool();
    Duration::from_millis(if known { unsafe { GetTickCount() }.wrapping_sub(last.dwTime) as u64 } else { 0 })
}

/// Lo vuelve a poner por delante de las demás ventanas.
pub fn bring_forward(hwnd: HWND) {
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
}

/// La franja reservada ahora mismo.
static RESERVED: Mutex<Option<(Edge, layout::Area)>> = Mutex::new(None);

fn bar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, ..Default::default() }
}

/// Registrarse como barra avisa de los juegos y vídeos a pantalla completa, y permite reservar espacio.
pub fn app_bar(hwnd: HWND, message: u32) {
    *RESERVED.lock().unwrap() = None;
    unsafe { SHAppBarMessage(message, &mut bar_data(hwnd)) };
}

pub fn remove_app_bar(hwnd: HWND) {
    app_bar(hwnd, ABM_REMOVE);
}

/// Dónde va el dock (se apoya en el borde elegido de ese `RECT`) y la escala de la pantalla.
pub fn place(hwnd: HWND, config: &Config) -> (RECT, f32) {
    let screen = monitor().rcMonitor;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    let edge = config.edge;
    let before = RESERVED.lock().unwrap().map(|(e, _)| e);
    let reserves = config.reserve_space && !config.auto_hide;
    // Al cambiar de lado se empieza de cero: así Windows suelta la franja anterior antes de dar la nueva.
    if before.is_some_and(|e| !reserves || e != edge) {
        remove_app_bar(hwnd);
        app_bar(hwnd, ABM_NEW);
    }
    if !reserves {
        return (monitor().rcWork, dpi);
    }
    let thick = (Bar::new(edge, config.shape).reserves() * dpi * config.size).round() as i32;
    let mut data = bar_data(hwnd);
    data.uEdge = match edge {
        Edge::Bottom => ABE_BOTTOM,
        Edge::Top => ABE_TOP,
        Edge::Left => ABE_LEFT,
        Edge::Right => ABE_RIGHT,
    };
    data.rc = screen;
    unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
    let key = layout::strip((data.rc.left, data.rc.top, data.rc.right, data.rc.bottom), edge, thick);
    data.rc = RECT { left: key.0, top: key.1, right: key.2, bottom: key.3 };
    {
        let mut reserved = RESERVED.lock().unwrap();
        // Reservar avisa a todas las ventanas, esta incluida: repetirlo sin cambios no acabaría nunca.
        if *reserved != Some((edge, key)) {
            *reserved = Some((edge, key));
            unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
        }
    }
    // Por el lado de dentro llega hasta donde haya sitio, sin meterse bajo la barra de Windows.
    let work = monitor().rcWork;
    let area = match edge {
        Edge::Bottom => RECT { top: screen.top, ..data.rc },
        Edge::Top => RECT { bottom: work.bottom, ..data.rc },
        Edge::Left => RECT { right: work.right, ..data.rc },
        Edge::Right => RECT { left: work.left, ..data.rc },
    };
    (area, dpi)
}

/// Pulsa una combinación de teclas, como abrir Inicio o el centro de notificaciones.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let key = |k: VIRTUAL_KEY, flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: flags, ..Default::default() } } };
    let down = keys.iter().map(|k| key(*k, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|k| key(*k, KEYEVENTF_KEYUP));
    let all: Vec<INPUT> = down.chain(up).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

pub fn copy(hwnd: HWND, text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let to = GlobalLock(memory) as *mut u16;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
                let _ = GlobalUnlock(memory);
            }
            // Si sale bien, la memoria pasa a ser de Windows.
            if to.is_null() || SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Deja elegir una imagen y guarda una copia: mover o borrar la original no afecta a Brisa.
pub fn pick_picture(owner: Option<HWND>) -> Option<PathBuf> {
    let pick = || -> Result<PathBuf> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("GIF e imágenes"), pszSpec: w!("*.gif;*.png;*.jpg;*.jpeg;*.webp;*.bmp") }])?;
            dialog.SetTitle(w!("Imagen para el botón de inicio"))?;
            dialog.Show(owner)?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path?.into())
        }
    };
    let from = pick().ok()?;
    let extension = from.extension()?.to_string_lossy().to_lowercase();
    let folder = config::folder()?;
    std::fs::create_dir_all(&folder).ok()?;
    let to = folder.join(format!("inicio.{extension}"));
    if from != to {
        std::fs::copy(&from, &to).ok()?;
    }
    Some(to)
}

/// Deja elegir uno o varios archivos.
pub fn pick_files(owner: Option<HWND>) -> Vec<PathBuf> {
    let pick = || -> Result<Vec<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(w!("Enviar al teléfono"))?;
            dialog.Show(owner)?;
            let all = dialog.GetResults()?;
            let mut out = Vec::new();
            for i in 0..all.GetCount()? {
                let name = all.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = name.to_string();
                CoTaskMemFree(Some(name.0 as *const _));
                out.push(path?.into());
            }
            Ok(out)
        }
    };
    pick().unwrap_or_default()
}

/// El sonido de alarma que el usuario tenga puesto en Windows, una vez.
pub fn ring() {
    let _ = unsafe { PlaySoundW(w!("Notification.Looping.Alarm"), None, SND_ALIAS | SND_ASYNC) };
}
