//! Archivos: los que Windows ya tiene en su índice de búsqueda, y la carpeta de descargas. Brisa no crea ningún índice ni
//! abre lo que encuentra: solo mira nombre, fecha y tamaño.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{CloseHandle, E_FAIL, ERROR_OPERATION_ABORTED, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPPARAMS, IDispatch,
};
use windows::Win32::System::IO::CancelIoEx;
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_DISPATCH, VT_I4, VariantClear};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath, SHOpenFolderAndSelectItems, SHParseDisplayName};
use windows::core::{BSTR, GUID, HSTRING, PCWSTR, Result, w};

use super::{Data, deliver};
use crate::downloads::{self, Change};
use crate::usage::span;

#[derive(Clone)]
pub struct File {
    pub name: String,
    pub path: String,
    /// Carpeta, tamaño y cuándo se tocó.
    pub note: String,
}

const MOST: usize = 6;

struct Value(VARIANT);

impl Drop for Value {
    fn drop(&mut self) {
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

impl Value {
    fn text(s: &str) -> Self {
        let mut v = VARIANT::default();
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_BSTR;
            inner.Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
        }
        Self(v)
    }

    fn number(n: i32) -> Self {
        let mut v = VARIANT::default();
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = n;
        }
        Self(v)
    }

    fn as_text(&self) -> Option<String> {
        unsafe {
            let inner = &self.0.Anonymous.Anonymous;
            (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string())
        }
    }

    fn as_object(&self) -> Option<IDispatch> {
        unsafe {
            let inner = &self.0.Anonymous.Anonymous;
            if inner.vt == VT_DISPATCH { (*inner.Anonymous.pdispVal).clone() } else { None }
        }
    }
}

/// Llama por su nombre a un método o propiedad.
fn call(on: &IDispatch, name: PCWSTR, how: DISPATCH_FLAGS, args: Vec<Value>) -> Result<Value> {
    let mut args = args;
    // COM los espera del último al primero.
    args.reverse();
    let mut out = Value(VARIANT::default());
    unsafe {
        let mut id = 0;
        on.GetIDsOfNames(&GUID::zeroed(), &name, 1, 0x400, &mut id)?;
        let params = DISPPARAMS { rgvarg: args.as_mut_ptr().cast(), cArgs: args.len() as u32, ..Default::default() };
        on.Invoke(id, &GUID::zeroed(), 0x400, how, &params, Some(&mut out.0), None, None)?;
    }
    Ok(out)
}

fn connect() -> Result<IDispatch> {
    let link: IDispatch = unsafe { CoCreateInstance(&CLSIDFromProgID(w!("ADODB.Connection"))?, None, CLSCTX_INPROC_SERVER)? };
    call(&link, w!("Open"), DISPATCH_METHOD, vec![Value::text("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")])?;
    Ok(link)
}

/// Solo letras y números: nada de lo escrito puede cambiar la consulta.
fn question(query: &str) -> Option<String> {
    let words: Vec<String> = query.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(6).map(|w| format!("\"{w}*\"")).collect();
    if words.is_empty() || query.trim().chars().count() < 2 {
        return None;
    }
    let words = words.join(" AND ");
    Some(format!("SELECT TOP 24 System.ItemPathDisplay FROM SYSTEMINDEX WHERE SCOPE='file:' AND CONTAINS(System.FileName, '{words}') ORDER BY System.DateModified DESC"))
}

fn ask(link: &IDispatch, query: &str) -> Result<Vec<File>> {
    let Some(sql) = question(query) else { return Ok(vec![]) };
    let rows = call(link, w!("Execute"), DISPATCH_METHOD, vec![Value::text(&sql)])?.as_object().ok_or(E_FAIL)?;
    let mut out = Vec::new();
    // Sin resultados, pedir el texto es un error y no una lista vacía.
    let text = call(&rows, w!("GetString"), DISPATCH_METHOD, vec![Value::number(2), Value::number(24), Value::text("|"), Value::text("\n"), Value::text("")]);
    for path in text.ok().and_then(|t| t.as_text()).unwrap_or_default().lines() {
        if out.len() < MOST && !path.to_lowercase().ends_with(".lnk") {
            out.extend(describe(Path::new(path)));
        }
    }
    let _ = call(&rows, w!("Close"), DISPATCH_METHOD | DISPATCH_PROPERTYGET, vec![]);
    Ok(out)
}

fn describe(path: &Path) -> Option<File> {
    let info = std::fs::metadata(path).ok()?;
    let folder = path.parent().and_then(Path::file_name).map(|f| f.to_string_lossy().into_owned());
    let size = info.is_file().then(|| downloads::size(info.len()));
    let age = info.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).map(|d| d.as_secs() as i64);
    let when = age.map(|s| match s / 86_400 {
        0 => format!("hace {}", span(s)),
        1 => "ayer".into(),
        d @ 2..60 => format!("hace {d} días"),
        d @ 60..730 => format!("hace {} meses", d / 30),
        d => format!("hace {} años", d / 365),
    });
    Some(File {
        name: path.file_name()?.to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        note: [folder, size, when].into_iter().flatten().collect::<Vec<_>>().join("  ·  "),
    })
}

/// El hilo que pregunta al índice. Vive mientras el buscador esté abierto: al soltar el `Sender`, termina.
pub fn searcher() -> Sender<String> {
    let (to, from): (Sender<String>, Receiver<String>) = channel();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut link = None;
        while let Ok(mut query) = from.recv() {
            // Mientras se sigue escribiendo, no se pregunta.
            while let Ok(newer) = from.recv_timeout(Duration::from_millis(110)) {
                query = newer;
            }
            if link.is_none() {
                link = connect().inspect_err(|e| super::journal::note(&format!("Sin búsqueda de archivos: {} ({:#010x})", e.message(), e.code().0))).ok();
            }
            let list = if cfg!(feature = "wine") { sample(&query) } else { link.as_ref().map_or(vec![], |l| ask(l, &query).unwrap_or_default()) };
            deliver(Data::Files(query, list));
        }
        drop(link);
        unsafe { CoUninitialize() };
    });
    to
}

/// Wine no tiene índice: archivos de ejemplo para ver la lista.
fn sample(query: &str) -> Vec<File> {
    let f = |name: &str, note: &str| File { name: name.into(), path: format!("C:\\{name}"), note: note.into() };
    let all = [f("Ideas para el portafolio.docx", "Documentos  ·  24 KB  ·  ayer"), f("Presupuesto 2027.xlsx", "Documentos  ·  58 KB  ·  hace 3 días")];
    all.into_iter().filter(|f| crate::search::score(&f.name, query).is_some()).collect()
}

/// Abre la carpeta de un archivo con él elegido.
pub fn reveal(path: &Path) {
    let path = HSTRING::from(path);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut id = std::ptr::null_mut();
        if SHParseDisplayName(&path, None, &mut id, 0, None).is_ok() {
            let _ = SHOpenFolderAndSelectItems(id, None, 0);
            CoTaskMemFree(Some(id as *const c_void));
        }
        CoUninitialize();
    });
}

pub fn downloads_folder() -> Option<PathBuf> {
    known(&FOLDERID_Downloads)
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        path.map(PathBuf::from)
    }
}

/// Un hilo dormido por carpeta hasta que Windows avisa de un cambio en ella. No las revisa cada cierto tiempo.
struct Eye {
    handle: HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// La carpeta de descargas y las otras donde se suele elegir guardar.
pub struct Watch {
    _eyes: Vec<Eye>,
}

impl Watch {
    pub fn start() -> Option<Self> {
        let main = downloads_folder();
        if main.is_none() {
            super::journal::note("Descargas: Windows no dice dónde está la carpeta");
        }
        let others = [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Pictures, FOLDERID_Videos, FOLDERID_Music];
        let mut eyes: Vec<Eye> = main.into_iter().filter_map(|f| Eye::open(f, true)).collect();
        eyes.extend(others.iter().filter_map(known).filter_map(|f| Eye::open(f, false)));
        super::journal::note(&format!("Descargas: {} carpetas a la vista", eyes.len()));
        (!eyes.is_empty()).then_some(Self { _eyes: eyes })
    }
}

impl Eye {
    /// `main`: la de descargas, donde también cuentan los archivos que llegan enteros.
    fn open(folder: PathBuf, main: bool) -> Option<Self> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let handle = unsafe { CreateFileW(&HSTRING::from(folder.as_path()), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }.ok()?;
        let raw = handle.0 as isize;
        let thread = std::thread::spawn(move || {
            let handle = HANDLE(raw as *mut c_void);
            let mut buf = vec![0u32; 8192];
            let mut failed = 0;
            loop {
                let mut n = 0;
                let read = unsafe { ReadDirectoryChangesW(handle, buf.as_mut_ptr().cast(), (buf.len() * 4) as u32, main, FILE_NOTIFY_CHANGE_FILE_NAME, Some(&mut n), None, None) };
                if let Err(e) = read {
                    // Cancelada: Brisa ya no quiere mirar. Otro fallo puede ser pasajero.
                    failed += 1;
                    if e.code() == ERROR_OPERATION_ABORTED.to_hresult() || failed > 5 {
                        return;
                    }
                    super::journal::note(&format!("Descargas: la vigilancia falló ({:#010x}) y se reintenta", e.code().0));
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                failed = 0;
                // Cero: hubo tantos cambios que no cupieron. Se sigue con los próximos.
                let list: Vec<Change> = parse(&buf, n as usize).into_iter().filter_map(|c| place(c, &folder, main)).collect();
                if !list.is_empty() {
                    deliver(Data::Downloads(list));
                }
            }
        });
        Some(Self { handle, thread: Some(thread) })
    }
}

/// Pone la ruta completa y aparta lo que no interesa: lo que guarda la propia Brisa y lo suelto dentro de otras carpetas.
fn place(change: Change, folder: &Path, main: bool) -> Option<Change> {
    let full = |name: &str| folder.join(name).to_string_lossy().into_owned();
    let own = |name: &str| name.ends_with(".brisa");
    let top = |name: &str| !name.contains('\\') || name.starts_with("Telegram Desktop\\");
    Some(match change {
        Change::Seen(n) | Change::Placed(n) if own(&n) => {
            let _ = n;
            return None;
        }
        Change::Seen(n) if main && top(&n) => Change::Placed(full(&n)),
        Change::Seen(n) | Change::Placed(n) => Change::Seen(full(&n)),
        Change::Gone(n) => Change::Gone(full(&n)),
        Change::Renamed(a, _) if own(&a) => return None,
        Change::Renamed(a, b) => Change::Renamed(full(&a), full(&b)),
    })
}

impl Drop for Eye {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else { return };
        // El hilo puede estar justo entre dos esperas: se repite hasta que termine, pero cerrar Brisa nunca se queda esperando.
        for _ in 0..100 {
            if thread.is_finished() {
                let _ = thread.join();
                let _ = unsafe { CloseHandle(self.handle) };
                return;
            }
            let _ = unsafe { CancelIoEx(self.handle, None) };
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Lee los avisos de `ReadDirectoryChangesW`: desplazamiento del siguiente, acción, largo del nombre y nombre.
fn parse(buf: &[u32], bytes: usize) -> Vec<Change> {
    let mut out = Vec::new();
    let (mut at, mut old) = (0usize, None);
    while at + 3 <= bytes / 4 {
        let (next, action, len) = (buf[at] as usize, buf[at + 1], buf[at + 2] as usize / 2);
        let Some(name) = buf.get(at + 3..at + 3 + len.div_ceil(2)) else { break };
        let name: Vec<u16> = name.iter().flat_map(|v| [*v as u16, (*v >> 16) as u16]).take(len).collect();
        let name = String::from_utf16_lossy(&name);
        match FILE_ACTION(action) {
            FILE_ACTION_ADDED => out.push(Change::Seen(name)),
            FILE_ACTION_REMOVED => out.push(Change::Gone(name)),
            FILE_ACTION_RENAMED_OLD_NAME => old = Some(name),
            FILE_ACTION_RENAMED_NEW_NAME => out.push(old.take().map_or(Change::Seen(name.clone()), |o| Change::Renamed(o, name))),
            _ => {}
        }
        if next == 0 {
            break;
        }
        at += next / 4;
    }
    out
}
