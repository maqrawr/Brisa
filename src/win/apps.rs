//! Qué apps hay abiertas, cómo se llaman, su icono, y cómo abrirlas. Solo lectura: nunca toca otros procesos.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{CloseHandle, E_FAIL, HANDLE, HWND, LPARAM, PROPERTYKEY, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW,
    HBITMAP, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromRect, MonitorFromWindow, SelectObject,
};
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, ShellExecuteW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetIconInfo, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowThreadProcessId, GWL_STYLE, HICON, ICONINFO, IsIconic, IsWindowVisible, IsZoomed, PostMessageW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL,
    SetForegroundWindow, ShowWindowAsync, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_THICKFRAME,
};
use crate::gifs::Picture;
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR, Result, w};

pub const APPS_FOLDER: &str = "shell:AppsFolder\\";
const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
const PKEY_FILE_DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee), pid: 3 };

/// Recuerda a qué app pertenece cada ventana para no volver a abrir su proceso en cada cambio.
#[derive(Default)]
pub struct Windows {
    owners: HashMap<(isize, u32), String>,
}

impl Windows {
    /// Ventanas que irían en una barra de tareas, de delante hacia atrás, con la clave de su app.
    pub fn scan(&mut self) -> Vec<(HWND, String)> {
        unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
            // SAFETY: `out` apunta al vector de abajo, vivo durante toda la enumeración.
            unsafe { (*(out.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::with_capacity(256);
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) };

        let mut seen = HashMap::new();
        let mut out = Vec::new();
        for hwnd in all.into_iter().filter(|h| on_taskbar(*h)) {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid == std::process::id() {
                continue;
            }
            let id = (hwnd.0 as isize, pid);
            let Some(key) = self.owners.remove(&id).or_else(|| app_key(hwnd, pid)) else { continue };
            seen.insert(id, key.clone());
            out.push((hwnd, key));
        }
        self.owners = seen;
        out
    }
}

fn on_taskbar(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 == 0 {
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            if owned || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
                return false;
            }
        }
        !cloaked(hwnd) && class_name(hwnd) != "Progman"
    }
}

/// Las apps de la Tienda suspendidas y las de otro escritorio virtual siguen "visibles", pero ocultas por DWM.
fn cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4) };
    cloaked != 0
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// La ruta del programa, o `shell:AppsFolder\…` si la app viene de la Tienda.
fn app_key(hwnd: HWND, pid: u32) -> Option<String> {
    let process = Process::open(pid)?;
    let packaged = process.app_id().or_else(|| (class_name(hwnd) == "ApplicationFrameWindow").then(|| window_app_id(hwnd)).flatten());
    match packaged {
        Some(id) => Some(format!("{APPS_FOLDER}{id}")),
        None => process.path(),
    }
}

pub fn process_path(pid: u32) -> Option<String> {
    Process::open(pid)?.path()
}

struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(Self)
    }

    fn path(&self) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn app_id(&self) -> Option<String> {
        if cfg!(feature = "wine") {
            return None;
        }
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let ok = unsafe { GetApplicationUserModelId(self.0, &mut len, Some(PWSTR(buf.as_mut_ptr()))) }.is_ok();
        // `len` cuenta el cero final.
        (ok && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn window_app_id(hwnd: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let text = unsafe { store.GetValue(&PKEY_APP_ID) }.ok()?.to_string();
    (!text.is_empty()).then_some(text)
}

/// Nombre legible: la descripción del programa, el nombre de la app, o el del archivo.
pub fn display_name(key: &str) -> String {
    // Una carpeta se llama como se llama, aunque tenga puntos.
    if Path::new(key).is_dir() {
        return Path::new(key).file_name().map_or_else(|| key.trim_end_matches('\\').into(), |n| n.to_string_lossy().into_owned());
    }
    let named = || -> Result<String> {
        unsafe {
            let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(key), None)?;
            let text = if key.starts_with(APPS_FOLDER) { item.GetDisplayName(SIGDN_NORMALDISPLAY)? } else { item.GetString(&PKEY_FILE_DESCRIPTION)? };
            let name = text.to_string();
            CoTaskMemFree(Some(text.0 as *const _));
            Ok(name?.trim().to_string())
        }
    };
    named().ok().filter(|n| !n.is_empty()).unwrap_or_else(|| Path::new(key).file_stem().map_or_else(|| key.into(), |s| s.to_string_lossy().into_owned()))
}

pub fn icon(key: &str, size: i32) -> Option<Picture> {
    shell_icon(key, size).or_else(|| file_icon(key, size))
}

fn shell_icon(key: &str, size: i32) -> Option<Picture> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(key), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        // Una imagen diminuta es un fallo disfrazado de éxito.
        let picture = read_bitmap(bitmap).filter(|p| p.width >= 16);
        let _ = DeleteObject(bitmap.into());
        picture
    }
}

fn file_icon(key: &str, size: i32) -> Option<Picture> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(&HSTRING::from(key), Default::default(), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if info.hIcon.is_invalid() {
            return None;
        }
        let picture = draw_icon(info.hIcon, size);
        let _ = DestroyIcon(info.hIcon);
        picture
    }
}

/// La imagen de un icono, a su tamaño natural.
pub fn icon_picture(icon: HICON) -> Option<Picture> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let mut bitmap = BITMAP::default();
        let source = if info.hbmColor.is_invalid() { info.hbmMask } else { info.hbmColor };
        GetObjectW(source.into(), size_of::<BITMAP>() as i32, Some(&mut bitmap as *mut _ as *mut _));
        for b in [info.hbmColor, info.hbmMask] {
            if !b.is_invalid() {
                let _ = DeleteObject(b.into());
            }
        }
        draw_icon(icon, bitmap.bmWidth.clamp(16, 64))
    }
}

/// La ventana que ocupa toda la pantalla `r`: un juego, un vídeo, una presentación. `windows_says` es lo que cree Windows,
/// que a veces no avisa del final; por eso se comprueba. `before` es la que la ocupaba hasta ahora.
pub fn cover(r: RECT, windows_says: bool, before: Option<HWND>) -> Option<HWND> {
    let front = foreground();
    if covers(front, r, windows_says) {
        return Some(front);
    }
    // Con dos monitores se puede trabajar en uno mientras el juego sigue en el otro.
    let elsewhere = front.is_invalid() || unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) != MonitorFromRect(&r, MONITOR_DEFAULTTOPRIMARY) };
    before.filter(|h| elsewhere && covers(*h, r, windows_says))
}

fn covers(hwnd: HWND, screen: RECT, windows_says: bool) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // La vista de todas las ventanas de Brisa también llena la pantalla.
        if pid == std::process::id() || hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || cloaked(hwnd) {
            return false;
        }
        let mut r = RECT::default();
        let fits = GetWindowRect(hwnd, &mut r).is_ok() && r.left <= screen.left && r.top <= screen.top && r.right >= screen.right && r.bottom >= screen.bottom;
        // Los avisos y marcos que dejan pasar el ratón no tapan nada.
        if !fits || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
            return false;
        }
        let class = class_name(hwnd);
        // El escritorio, el menú Inicio, Alt + Tab y el resto de Windows también ocupan la pantalla entera.
        // El recorte de pantalla también la cubre, un momento.
        let program = window_program(hwnd).unwrap_or_default().to_lowercase();
        let of_windows = ["explorer.exe", "snippingtool.exe", "screenclippinghost.exe"].iter().any(|n| program.rsplit('\\').next() == Some(n));
        if of_windows || matches!(class.as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow") {
            return false;
        }
        // Una ventana maximizada no es pantalla completa, aunque sin barra de Windows mida lo mismo.
        let maximized = IsZoomed(hwnd).as_bool();
        let resizable = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        !maximized || (class == "ApplicationFrameWindow" && r == screen) || (windows_says && !resizable)
    }
}

pub fn dib_header(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // de arriba hacia abajo
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

unsafe fn draw_icon(icon: HICON, size: i32) -> Option<Picture> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let picture = CreateDIBSection(Some(dc), &dib_header(size, size), DIB_RGB_COLORS, &mut bits, None, 0).ok().and_then(|dib| {
            let old = SelectObject(dc, dib.into());
            let drawn = DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL).is_ok();
            SelectObject(dc, old);
            let picture = if drawn { read_bitmap(dib) } else { None };
            let _ = DeleteObject(dib.into());
            picture
        });
        let _ = DeleteDC(dc);
        picture
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Picture> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as *mut _)) == 0 || info.bmWidth <= 0 || info.bmHeight == 0 {
            return None;
        }
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, bitmap, 0, height as u32, Some(pixels.as_mut_ptr() as *mut _), &mut dib_header(width, height), DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if lines == 0 {
            return None;
        }
        premultiply(&mut pixels);
        Some(Picture { width: width as u32, height: height as u32, pixels })
    }
}

/// Los iconos llegan sin alfa (antiguos), con alfa directo o ya premultiplicados; se dejan siempre premultiplicados.
fn premultiply(pixels: &mut [u8]) {
    if pixels.chunks_exact(4).all(|p| p[3] == 0) {
        pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if pixels.chunks_exact(4).any(|p| p[..3].iter().any(|c| *c > p[3])) {
        for p in pixels.chunks_exact_mut(4) {
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
        }
    }
}

pub fn launch(key: &str) {
    // Solo una ruta tiene carpeta; "https:" y "shell:" no.
    let folder = Path::new(key).parent().filter(|_| key.get(1..3) == Some(":\\")).map(HSTRING::from);
    let folder = folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr()));
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(key), None, folder, SW_SHOWNORMAL) };
}

pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn minimize(hwnd: HWND) {
    let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
}

/// Pide a la ventana que se cierre, como su botón X: la app puede preguntar si hay cambios sin guardar.
pub fn close(hwnd: HWND) {
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// La ruta del programa dueño de una ventana.
pub fn window_program(hwnd: HWND) -> Option<String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    process_path(pid)
}

/// Sigue abierta y a la vista en este escritorio.
pub fn alive(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) }.as_bool() && !cloaked(hwnd)
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// Lo que el usuario ya tiene anclado en la barra de tareas de Windows, para el primer arranque.
pub fn taskbar_pins() -> Vec<String> {
    let mut pins: Vec<String> = std::env::var("SystemRoot").map(|r| format!("{r}\\explorer.exe")).into_iter().collect();
    let Some(appdata) = std::env::var_os("APPDATA") else { return pins };
    let folder = Path::new(&appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut links: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    links.sort();
    for link in links.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))) {
        if let Ok(target) = link_target(link)
            && Path::new(&target).is_file()
            && !pins.iter().any(|p| crate::pins::same(p, &target))
        {
            pins.push(target);
        }
    }
    pins
}

fn link_target(link: &Path) -> Result<String> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.cast::<IPersistFile>()?.Load(&HSTRING::from(link), STGM_READ)?;
        let mut buf = [0u16; 1024];
        shell.GetPath(&mut buf, &mut WIN32_FIND_DATAW::default(), 0)?;
        let len = buf.iter().position(|c| *c == 0).ok_or(E_FAIL)?;
        Ok(String::from_utf16_lossy(&buf[..len]))
    }
}

#[derive(Clone)]
pub struct Installed {
    pub name: String,
    pub key: String,
}

/// Todas las apps del menú Inicio, las de la Tienda incluidas. Tarda: se llama desde otro hilo.
pub fn installed() -> Vec<Installed> {
    let list = || -> Result<Vec<Installed>> {
        unsafe {
            let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            let mut out = Vec::new();
            loop {
                let mut next = [None];
                let mut n = 0;
                if items.Next(&mut next, Some(&mut n)).is_err() || n == 0 {
                    return Ok(out);
                }
                let Some(item) = next[0].take() else { return Ok(out) };
                let text = |kind| -> Option<String> {
                    let p: PWSTR = item.GetDisplayName(kind).ok()?;
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                };
                if let (Some(name), Some(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING)) {
                    out.push(Installed { name, key: format!("{APPS_FOLDER}{id}") });
                }
            }
        }
    };
    let mut out = list().unwrap_or_default();
    if cfg!(feature = "wine") && out.len() < 30 {
        let names = "Bloc de notas,Calculadora,Cámara,Configuración,Discord,Explorador de archivos,Fotos,Grabadora de sonidos,Helium,Mapas,Microsoft Edge,Microsoft Store,Paint,Recortes,Reloj,Rocket League,Spotify,Steam,Terminal,Visual Studio Code,WhatsApp,Xbox,Zoom,Visual Studio Installer,OBS Studio,Blender,Figma,Photoshop";
        out.extend(names.split(',').map(|n| Installed { name: n.into(), key: n.into() }));
    }
    // Los desinstaladores que algunos programas dejan en el menú Inicio no son apps.
    out.retain(|a| !["uninstall", "desinstalar"].iter().any(|w| a.name.to_lowercase().starts_with(w)));
    out.sort_by_cached_key(|a| a.name.to_lowercase());
    out
}

/// Los iconos del lanzador, ya leídos.
static ICONS: Mutex<BTreeMap<String, Arc<Picture>>> = Mutex::new(BTreeMap::new());

pub fn ready_icon(key: &str) -> Option<Arc<Picture>> {
    ICONS.lock().unwrap().get(key).cloned()
}

/// Lee los iconos que falten. Tarda: en otro hilo. `tell` avisa cada pocos.
pub fn read_icons(list: &[Installed], tell: impl Fn()) {
    let missing: Vec<_> = list.iter().filter(|a| ready_icon(&a.key).is_none()).collect();
    for some in missing.chunks(12) {
        for a in some {
            let read = icon(&a.key, 64);
            // Las apps de ejemplo no tienen icono: un cuadro de color.
            #[cfg(feature = "wine")]
            let read = read.or_else(|| {
                let n = a.name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
                let color = [n as u8 | 60, (n >> 8) as u8 | 60, (n >> 16) as u8 | 60, 255];
                let round = |i: usize| { let (x, y) = ((i % 64) as i32, (i / 64) as i32); let d = |v: i32| (14 - v).max(v - 49).max(0); d(x).pow(2) + d(y).pow(2) < 196 };
                Some(Picture { width: 64, height: 64, pixels: (0..64 * 64).flat_map(|i| if round(i) { color } else { [0; 4] }).collect() })
            });
            if let Some(p) = read {
                ICONS.lock().unwrap().insert(a.key.clone(), Arc::new(p));
            }
        }
        tell();
    }
}
