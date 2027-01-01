//! Ocultar la barra de tareas de Windows, siempre con vuelta atrás.
//!
//! * El estado original se guarda en `barra.txt` antes de tocar nada.
//! * Al salir se devuelve. Si Brisa muere de golpe, la devuelve un vigilante: una copia de Brisa sin ventana que
//!   solo espera a que este proceso termine. Y si también falla, lo hace el siguiente arranque.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowTextW, SW_HIDE, SW_SHOWNA, ShowWindow};
use windows::core::{PCWSTR, w};

use crate::config;

pub const GUARDIAN: &str = "--guardian";
const FILE: &str = "barra.txt";

pub fn is_taskbar(class: &str) -> bool {
    class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd"
}

/// La principal y las de los demás monitores, sin contar la ventana con la que Brisa recibe los iconos de la bandeja.
fn bars() -> Vec<HWND> {
    let mut out = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut last = None;
        while let Ok(h) = unsafe { FindWindowExW(None, last, class, PCWSTR::null()) } {
            if !ours(h) {
                out.push(h);
            }
            last = Some(h);
        }
    }
    out
}

fn ours(hwnd: HWND) -> bool {
    let mut title = [0u16; 8];
    let n = unsafe { GetWindowTextW(hwnd, &mut title) };
    String::from_utf16_lossy(&title[..n.max(0) as usize]) == "Brisa"
}

/// La barra principal de Windows.
pub fn real() -> Option<HWND> {
    bars().first().copied()
}

fn message(kind: u32, state: u32) -> u32 {
    let bar = bars().first().copied().unwrap_or_default();
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: bar, lParam: LPARAM(state as isize), ..Default::default() };
    unsafe { SHAppBarMessage(kind, &mut data) as u32 }
}

/// El estado original y el proceso que ocultó la barra.
fn saved() -> Option<(u32, u32)> {
    let text = std::fs::read_to_string(config::folder()?.join(FILE)).ok()?;
    let (state, owner) = text.trim().split_once(' ')?;
    Some((state.parse().ok()?, owner.parse().ok()?))
}

/// `false` si no se pudo guardar el estado original: entonces no se toca nada.
pub fn hide() -> bool {
    if saved().is_none() && config::write(FILE, &format!("{} {}", message(ABM_GETSTATE, 0), std::process::id())).is_err() {
        return false;
    }
    // Con "ocultar automáticamente", Windows libera el espacio de la barra para las demás ventanas.
    message(ABM_SETSTATE, ABS_AUTOHIDE);
    hide_windows();
    true
}

/// El Explorador la vuelve a mostrar a veces (al abrir Inicio, al reiniciarse).
pub fn hide_windows() {
    bars().into_iter().for_each(|h| {
        let _ = unsafe { ShowWindow(h, SW_HIDE) };
    });
}

/// Deja la barra como estaba. Sin efecto si Brisa no la había ocultado.
pub fn restore() {
    let Some((state, _)) = saved() else { return };
    bars().into_iter().for_each(|h| {
        let _ = unsafe { ShowWindow(h, SW_SHOWNA) };
    });
    message(ABM_SETSTATE, state);
    if let Some(f) = config::folder() {
        let _ = std::fs::remove_file(f.join(FILE));
    }
}

pub fn start_guardian() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args([GUARDIAN, &std::process::id().to_string()]).spawn();
    }
}

pub fn guard(pid: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
    }
    // Al reiniciarse, la Brisa nueva puede haberla ocultado ya: esa tiene su propio vigilante.
    if saved().is_some_and(|(_, owner)| owner == pid) {
        restore();
    }
}
