//! Instalarse con un solo .exe y actualizarse al cerrar y abrir.
//!
//! * Abrir el .exe descargado lo copia a la carpeta de programas del usuario, crea los accesos directos y abre esa copia.
//!   Descargar uno más nuevo y abrirlo actualiza la instalación.
//! * Una versión nueva también puede esperar como `brisa-nueva.exe` junto a la instalada: se aplica en el siguiente arranque.
//!   También vale dejarla en la carpeta desde la que se instaló: algunas apps ven una copia privada de `AppData`, y lo
//!   que escriben allí nunca llega a la instalada.
//! * La anterior queda como `brisa-anterior.exe`. Los ajustes viven aparte, en `%APPDATA%\Brisa`.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Guarda la carpeta desde la que se instaló.
const ORIGIN: &str = "origen.txt";
/// Lo que escribe el instalador para "Aplicaciones instaladas" de Windows.
const UNINSTALL: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Brisa");
const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Brisa"))
}

pub enum Start {
    /// Seguir con este proceso.
    Here,
    /// Ya se abrió otra copia: este proceso termina.
    Elsewhere,
}

/// Se llama antes que nada. Si algo falla, Brisa funciona desde donde está.
pub fn prepare() -> Start {
    let (Some(folder), Ok(me)) = (folder(), std::env::current_exe()) else { return Start::Here };
    let installed = folder.join("brisa.exe");
    if crate::pins::same(&me.to_string_lossy(), &installed.to_string_lossy()) {
        let new = folder.join("brisa-nueva.exe");
        fetch(&folder, &installed, &new);
        if is_program(&new) && replace(&new, &installed).is_ok() && open(&installed) {
            return Start::Elsewhere;
        }
        show_version();
        return Start::Here;
    }
    close_running();
    let new = folder.join("brisa-nueva.exe");
    let copied = std::fs::create_dir_all(&folder).and_then(|_| std::fs::copy(&me, &new)).and_then(|_| replace(&new, &installed));
    if copied.is_err() {
        return Start::Here;
    }
    let first = !crate::config::folder().is_some_and(|f| f.join("config.json").exists());
    if let Some(from) = me.parent() {
        let _ = std::fs::write(folder.join(ORIGIN), from.to_string_lossy().as_bytes());
    }
    shortcuts(&installed);
    // La primera vez se activa el inicio con Windows; después manda lo que diga el ajuste.
    if first || starts_with_windows() {
        set_start_with_windows(true, &installed);
    }
    if open(&installed) { Start::Elsewhere } else { Start::Here }
}

/// Trae la versión que espera en la carpeta de origen, salvo que sea la ya instalada.
fn fetch(folder: &Path, installed: &Path, new: &Path) {
    let Ok(origin) = std::fs::read_to_string(folder.join(ORIGIN)) else { return };
    let waiting = Path::new(origin.trim()).join("brisa-nueva.exe");
    if !is_program(&waiting) {
        return;
    }
    let same = std::fs::read(&waiting).ok() == std::fs::read(installed).ok();
    if same || std::fs::copy(&waiting, new).is_ok() {
        let _ = std::fs::remove_file(&waiting);
    }
}

/// Brisa puede actualizarse sin el instalador: entonces la lista de aplicaciones de Windows diría la versión anterior.
fn show_version() {
    let name = w!("DisplayVersion");
    let version: Vec<u16> = format!("{VERSION}\0").encode_utf16().collect();
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, UNINSTALL, name, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, UNINSTALL, name, REG_SZ.0, Some(version.as_ptr() as *const _), version.len() as u32 * 2);
        }
    }
}

fn is_program(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"MZ"
}

/// Windows deja renombrar un programa abierto, pero no sobrescribirlo. Si el cambio falla, vuelve el anterior.
fn replace(new: &Path, installed: &Path) -> std::io::Result<()> {
    let old = installed.with_file_name("brisa-anterior.exe");
    if installed.exists() {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(installed, &old)?;
    }
    std::fs::rename(new, installed).inspect_err(|_| {
        let _ = std::fs::rename(&old, installed);
    })?;
    // El icono pudo cambiar: sin este aviso, los accesos directos siguen mostrando el anterior.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

fn open(exe: &Path) -> bool {
    const DETACHED_PROCESS: u32 = 8;
    Command::new(exe).creation_flags(DETACHED_PROCESS).spawn().is_ok()
}

/// Pide a la copia abierta que se cierre, y espera a que lo haga.
fn close_running() {
    for _ in 0..40 {
        let Ok(h) = (unsafe { FindWindowW(w!("BrisaDock"), PCWSTR::null()) }) else { return };
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn shortcuts(exe: &Path) {
    let link = |folder: PathBuf| -> Result<()> {
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(&HSTRING::from(exe))?;
            shell.SetDescription(w!("Brisa"))?;
            shell.cast::<IPersistFile>()?.Save(&HSTRING::from(folder.join("Brisa.lnk").as_path()), true)
        }
    };
    for id in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        unsafe {
            if let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
                if let Ok(s) = p.to_string() {
                    let _ = link(s.into());
                }
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            }
        }
    }
}

pub fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Brisa"), RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

pub fn set_start_with_windows(on: bool, exe: &Path) {
    unsafe {
        if on {
            let value: Vec<u16> = format!("\"{}\"\0", exe.display()).encode_utf16().collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("Brisa"), REG_SZ.0, Some(value.as_ptr() as *const _), value.len() as u32 * 2);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Brisa"));
        }
    }
}
