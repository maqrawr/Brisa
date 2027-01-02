//! Las ventanas, sus eventos y el bucle principal.
//!
//! En reposo el hilo duerme en `GetMessageW`: nada sondea. Solo mientras algo se mueve se dibuja un fotograma por
//! refresco de pantalla.

mod apps;
mod audio;
mod brightness;
mod claude;
mod dock;
mod draw;
mod drop;
mod files;
mod glass;
mod install;
mod journal;
mod media;
mod net;
mod notch;
mod overview;
mod panel;
mod peek;
mod pictures;
mod quick;
mod settings;
mod shell;
mod start;
mod taskbar;
mod thumb;
mod toast;
mod tray;
mod ui;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmFlush, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, ValidateRect};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Shell::{ABM_NEW, ABN_FULLSCREENAPP, ABN_POSCHANGED, DragAcceptFiles, DragFinish, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, HSTRING, PCWSTR, Result, w};

use crate::anim::Spring;
use crate::aura::Aura;
use crate::config::{self, City, ClaudeStyle, Config, ControlPlace, Edge, MusicPlace, Quick, Skin, Theme};
use crate::downloads::{self, Change, Sender};
use crate::share;
use crate::timer::Timer;
use crate::usage::Usage;
use crate::weather::{self, Weather};
use audio::Audio;
use claude::Reading;
use dock::{Choice, Dock, Part};
use draw::Color;
use media::{Command, Media, Track};
use notch::Notch;
use overview::Overview;
use panel::{Kind, Panel, Tab};
use peek::Peek;
use quick::Does;
use settings::{Page, Settings};
use toast::Toast;
use tray::{Click, Tray};
use ui::Look;

pub const WM_APPBAR: u32 = WM_APP + 1;
pub const WM_MEDIA: u32 = WM_APP + 2;
pub const WM_AUDIO: u32 = WM_APP + 3;
const WM_DATA: u32 = WM_APP + 4;
const WM_SETTINGS: u32 = WM_APP + 5;

/// Sin uso, compartir se cierra solo.
const SHARE_WAITS: Duration = Duration::from_secs(600);

const TIMER_SCAN: usize = 1;
const TIMER_CLOCK: usize = 2;
const TIMER_PICTURE: usize = 3;
const TIMER_MUSIC: usize = 4;
const TIMER_SAVE: usize = 5;
const TIMER_HIDE: usize = 6;
const TIMER_COVER: usize = 7;
const TIMER_RETRY: usize = 8;
const TIMER_TRAY: usize = 9;
const TIMER_PEEK: usize = 10;
const TIMER_DOWNLOADS: usize = 11;
const TIMER_COUNTDOWN: usize = 12;
const TIMER_SECOND: usize = 13;
/// Cuánto se queda el aviso de una descarga terminada, en segundos.
const DOWNLOAD_STAYS: f32 = 9.0;
/// Con el dock escondido por un juego o un vídeo, cada cuánto se comprueba que siga ahí.
const COVER_EVERY_MS: u32 = 2000;
/// Una app que se abre lanza muchos avisos seguidos: se espera a que terminen y se mira una sola vez.
const SCAN_DELAY_MS: u32 = 80;
const HOTKEY_TASKBAR: i32 = 1;
const HOTKEY_SEARCH: i32 = 2;
const HOTKEY_OVERVIEW: i32 = 3;
const WEATHER_EVERY: Duration = Duration::from_secs(30 * 60);

/// «BRIS»: el mensaje con el que otra app, como FileCeler, pide anclar una ruta.
const PIN_MESSAGE: usize = 0x4252_4953;
const CLASS_DOCK: PCWSTR = w!("BrisaDock");
const CLASS_PANEL: PCWSTR = w!("BrisaPanel");
const CLASS_SETTINGS: PCWSTR = w!("BrisaAjustes");

enum Event {
    Move(i32, i32),
    Leave,
    Press,
    Release(i32, i32),
    /// Otra ventana se quedó con el ratón a mitad de un arrastre.
    Lost,
    Middle(i32, i32),
    /// Una carpeta o un archivo que otra app pide anclar, o que se soltó encima.
    Pin(String),
    /// Se arrastran archivos por encima, sin soltarlos todavía.
    DragOver(i32, i32),
    Menu(i32, i32),
    Wheel(f32),
    Char(char),
    Key(VIRTUAL_KEY),
    Inactive,
    Timer(usize),
    /// Cambió la pantalla, la escala o el área de trabajo.
    Place,
    /// Cambió el tema, el color o el formato de la hora.
    Style,
    Fullscreen(bool),
    ExplorerRestarted,
    TaskbarShown,
    Hotkey(i32),
    Tray,
    Media,
    Audio(bool),
    Data,
    OpenSettings,
    Paint,
    Close,
    Quit,
}

impl Event {
    /// Para el registro. Vacío en los que esperan al usuario.
    fn name(&self) -> &'static str {
        match self {
            Self::Menu(..) | Self::Press | Self::Release(..) => "",
            Self::Timer(TIMER_SCAN) => "mirar las ventanas",
            Self::Timer(_) => "temporizador",
            Self::Place => "colocar",
            Self::Style => "colores",
            Self::Fullscreen(_) => "pantalla completa",
            Self::ExplorerRestarted | Self::TaskbarShown => "barra de Windows",
            Self::Media => "música",
            Self::Audio(_) => "audio",
            Self::Data => "datos",
            Self::Tray => "bandeja",
            _ => "ventana",
        }
    }
}

/// Lo que se le hace al temporizador.
#[derive(Clone, Copy, PartialEq)]
pub enum TimerDoes {
    /// En minutos.
    Start(u32),
    Toggle,
    Add,
    Cancel,
    Again,
}

/// Lo que piden las ventanas.
pub enum Action {
    Part(Part),
    Launch(String),
    Web(String),
    Copy(String),
    Media(Command),
    Music(MusicPlace),
    Volume(f32),
    Mute,
    Config(Box<Config>),
    StartWithWindows(bool),
    PickPicture,
    FindCity(String),
    Quick(Quick),
    EditQuick,
    Brightness(f32),
    Do(Does),
    Activate(HWND),
    CloseWindow(HWND),
    Overview,
    /// Los escritorios virtuales, que solo Windows puede enseñar.
    Desktops,
    Notifications,
    Reveal(std::path::PathBuf),
    DismissDownload(String),
    Tray(u32, u32, Click),
    ClaudeRefresh,
    ClaudeSignIn,
    Output(audio::Output),
    Timer(TimerDoes),
    Power(quick::PowerDoes),
    Player,
    WindowsStart,
    SaveStart(Vec<crate::start::Item>),
    StartSettings,
    /// Rehace las carpetas del inicio, o vuelve a las de antes si se acaba de hacer.
    ArrangeStart,
    ShareFiles,
    ShareEnd,
    CancelShare(u32),
    ClosePanel,
    Redraw,
    /// Abre la descarga de la versión nueva en el navegador.
    Update,
    SkipUpdate,
    Restart,
    Quit,
}

/// Lo que traen los hilos.
enum Data {
    /// La versión publicada, si es más nueva que esta. El de fuera es `None` si no hubo respuesta.
    Newer(Option<Option<String>>),
    Weather(Option<Weather>),
    Cities(Vec<City>),
    Apps(Vec<apps::Installed>),
    /// Lo encontrado para esas letras.
    Files(String, Vec<files::File>),
    Downloads(Vec<Change>),
    Share(share::Event),
    /// Llegaron más iconos para el lanzador.
    Icons,
    Brightness(Option<f32>),
    Radios { wifi: Option<bool>, bluetooth: Option<bool> },
    /// `done` = `false`: es lo guardado, mientras llega lo nuevo.
    Claude { reading: Reading, done: bool },
}

/// Lo que se enseña mientras se comparte con el teléfono.
pub struct Sharing {
    pub code: qrcodegen::QrCode,
    /// Los nombres de lo que el teléfono puede bajar.
    pub offers: Vec<String>,
    /// Quién abrió la página.
    pub visitor: Option<String>,
}

/// Lo que ven todas las ventanas.
pub struct Shared {
    pub config: Config,
    pub look: Look,
    pub look_for_music: Look,
    pub look_for_settings: Look,
    pub animate: bool,
    pub track: Option<Track>,
    pub levels: [f32; 4],
    pub weather: Option<Weather>,
    pub audio: Audio,
    /// Otro programa tiene ya el atajo del buscador.
    pub hotkey_taken: bool,
    pub overview_taken: bool,
    /// `None`: apagado, o el monitor no lo permite.
    pub brightness: Option<f32>,
    /// Hay miniaturas sobre el dock.
    pub peek_open: bool,
    pub aura: Option<Aura>,
    pub panel_open: bool,
    pub quick: quick::State,
    pub claude: Reading,
    pub claude_busy: bool,
    /// Una versión más nueva que esta.
    pub newer: Option<String>,
    pub share: Option<Sharing>,
    pub timer: Option<Timer>,
    /// Lo que había en el inicio antes de reordenarlo, para poder volver.
    pub start_before: Option<Vec<crate::start::Item>>,
    /// Quien hace el vidrio; `None` si este Windows no sabe.
    pub engine: Option<glass::Engine>,
    /// Por qué no se ve el vidrio elegido, para decirlo en los ajustes.
    pub glass_off: Option<&'static str>,
}

impl Shared {
    /// La versión nueva de la que toca avisar.
    pub fn offered(&self) -> Option<&str> {
        self.newer.as_deref().filter(|v| self.config.updates && self.config.skipped.as_deref() != Some(*v))
    }
}

thread_local! {
    /// El procedimiento de ventana solo apunta lo que pasó; todo se atiende en el bucle, nunca dentro de otra acción.
    static EVENTS: RefCell<VecDeque<(HWND, Event)>> = const { RefCell::new(VecDeque::new()) };
}
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static HIDING_TASKBAR: AtomicBool = AtomicBool::new(false);
static DATA: Mutex<Vec<Data>> = Mutex::new(Vec::new());

fn main_window() -> HWND {
    HWND(WINDOW.load(Ordering::Relaxed) as *mut _)
}

fn deliver(data: Data) {
    DATA.lock().unwrap().push(data);
    let _ = unsafe { PostMessageW(Some(main_window()), WM_DATA, WPARAM(0), LPARAM(0)) };
}

fn push(hwnd: HWND, event: Event) {
    let first = EVENTS.with_borrow_mut(|q| {
        // Del ratón solo importa la última posición.
        if let (Event::Move(..), Some((h, Event::Move(..)))) = (&event, q.back())
            && *h == hwnd
        {
            q.pop_back();
        }
        q.push_back((hwnd, event));
        q.len() == 1
    });
    if first {
        // Los mensajes enviados (no publicados) no despiertan a GetMessageW: esto sí.
        let _ = unsafe { PostMessageW(Some(main_window()), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let (x, y) = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
    let is_dock = hwnd == main_window();
    match msg {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            push(hwnd, Event::Move(x, y));
        }
        WM_MOUSELEAVE => push(hwnd, Event::Leave),
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(hwnd) };
            push(hwnd, Event::Move(x, y));
            push(hwnd, Event::Press);
        }
        WM_LBUTTONUP => {
            // Primero el aviso de soltar: al dejar el ratón llega también WM_CAPTURECHANGED.
            push(hwnd, Event::Release(x, y));
            let _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => push(hwnd, Event::Lost),
        WM_MBUTTONUP => push(hwnd, Event::Middle(x, y)),
        WM_RBUTTONUP => push(hwnd, Event::Menu(x, y)),
        WM_MOUSEWHEEL => push(hwnd, Event::Wheel((wparam.0 >> 16) as i16 as f32 / WHEEL_DELTA as f32)),
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                push(hwnd, Event::Char(c));
            }
        }
        WM_KEYDOWN => push(hwnd, Event::Key(VIRTUAL_KEY(wparam.0 as u16))),
        WM_ACTIVATE if wparam.0 & 0xffff == WA_INACTIVE as usize => push(hwnd, Event::Inactive),
        WM_MOUSEACTIVATE if is_dock => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => {
            if matches!(wparam.0, TIMER_SCAN | TIMER_SAVE | TIMER_HIDE | TIMER_RETRY | TIMER_TRAY | TIMER_PEEK) {
                let _ = unsafe { KillTimer(Some(hwnd), wparam.0) };
            }
            push(hwnd, Event::Timer(wparam.0));
        }
        WM_HOTKEY => push(hwnd, Event::Hotkey(wparam.0 as i32)),
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(hwnd), None) };
            push(hwnd, Event::Paint);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DISPLAYCHANGE | WM_DPICHANGED => push(hwnd, Event::Place),
        WM_TIMECHANGE => push(hwnd, Event::Timer(TIMER_CLOCK)),
        WM_SETTINGCHANGE => {
            push(hwnd, Event::Place);
            push(hwnd, Event::Style);
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => push(hwnd, Event::Style),
        WM_APPBAR => match wparam.0 as u32 {
            ABN_FULLSCREENAPP => push(hwnd, Event::Fullscreen(lparam.0 != 0)),
            ABN_POSCHANGED => push(hwnd, Event::Place),
            _ => {}
        },
        WM_MEDIA => push(hwnd, Event::Media),
        WM_AUDIO => push(hwnd, Event::Audio(wparam.0 != 0)),
        WM_DATA => push(hwnd, Event::Data),
        WM_SETTINGS => push(hwnd, Event::OpenSettings),
        // Explorador de archivos amigo: responde 1 para que sepa que esta versión lo entiende.
        WM_COPYDATA if is_dock => {
            // SAFETY: Windows copia el mensaje y lo mantiene vivo hasta que se responde.
            let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if data.dwData != PIN_MESSAGE || data.lpData.is_null() || !(2..=65_534).contains(&data.cbData) {
                return LRESULT(0);
            }
            let text = unsafe { std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2) };
            // Muchas apps mandan también el nulo del final.
            let path = String::from_utf16_lossy(text).trim_end_matches('\0').to_string();
            if path.contains(char::is_control) || !std::path::Path::new(&path).is_absolute() {
                return LRESULT(0);
            }
            push(hwnd, Event::Pin(path));
            return LRESULT(1);
        }
        WM_DROPFILES if is_dock => {
            let drop = HDROP(wparam.0 as *mut _);
            for path in drop::paths(drop) {
                push(hwnd, Event::Pin(path));
            }
            unsafe { DragFinish(drop) };
        }
        WM_CLOSE => push(hwnd, if is_dock { Event::Quit } else { Event::Close }),
        // Windows se apaga: no hay tiempo para el bucle.
        WM_ENDSESSION if is_dock && wparam.0 != 0 => taskbar::restore(),
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) && is_dock && !tray::just_announced() => push(hwnd, Event::ExplorerRestarted),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

unsafe extern "system" fn window_changed(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    let own = main_window();
    if event == EVENT_OBJECT_SHOW && HIDING_TASKBAR.load(Ordering::Relaxed) && taskbar::is_taskbar(&apps::class_name(hwnd)) {
        return push(own, Event::TaskbarShown);
    }
    unsafe { SetTimer(Some(own), TIMER_SCAN, SCAN_DELAY_MS, None) };
}

/// Lo que hay que deshacer al salir. Windows también lo limpia si el proceso muere, y de la barra se ocupa el vigilante.
struct Hooks {
    hwnd: HWND,
    events: Vec<HWINEVENTHOOK>,
}

impl Hooks {
    fn install(hwnd: HWND) -> Self {
        // Avisos públicos de accesibilidad, fuera de contexto: no se inyecta nada en otros programas.
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let events = ranges.iter().map(|(a, b)| unsafe { SetWinEventHook(*a, *b, None, Some(window_changed), 0, 0, flags) }).collect();
        shell::app_bar(hwnd, ABM_NEW);
        Self { hwnd, events }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for e in self.events.iter().filter(|e| !e.is_invalid()) {
            let _ = unsafe { UnhookWinEvent(*e) };
        }
        shell::remove_app_bar(self.hwnd);
        HIDING_TASKBAR.store(false, Ordering::Relaxed);
        taskbar::restore();
    }
}

pub fn fatal(e: &Error) {
    let text = HSTRING::from(format!("Brisa no pudo continuar.\n\n{} ({:#010x})", e.message(), e.code().0));
    unsafe { MessageBoxW(None, &text, w!("Brisa"), MB_OK | MB_ICONERROR) };
}

/// Despierta justo al cambiar el minuto, no cada segundo.
fn arm_clock(hwnd: HWND) {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let left = 60_000 - (now.wSecond as u32 * 1000 + now.wMilliseconds as u32).min(59_900);
    unsafe { SetTimer(Some(hwnd), TIMER_CLOCK, left + 20, None) };
}

pub fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    unsafe {
        if let [flag, pid] = args.as_slice()
            && flag == taskbar::GUARDIAN
        {
            taskbar::guard(pid.parse().unwrap_or(0));
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Como CoInitializeEx en modo apartamento, y además permite recibir lo que se arrastra.
        OleInitialize(None)?;
        // "--aqui": usar esta copia sin instalarla, para probar.
        let portable = args.iter().any(|a| a == "--aqui");
        if !portable && matches!(install::prepare(), install::Start::Elsewhere) {
            return Ok(());
        }
        let single = CreateMutexW(None, false, w!("Local\\BrisaDock"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Abrirla otra vez muestra los ajustes.
            if let Ok(h) = FindWindowW(CLASS_DOCK, PCWSTR::null()) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(h), WM_SETTINGS, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        // Por si una sesión anterior murió junto con su vigilante.
        taskbar::restore();

        let instance = GetModuleHandleW(None)?;
        for name in [CLASS_DOCK, CLASS_PANEL, CLASS_SETTINGS] {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: name,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
        }
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(thumb::procedure),
            hInstance: instance.into(),
            lpszClassName: thumb::CLASS,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        });
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let hwnd = create_layered(CLASS_DOCK, true)?;
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        // Soltar una carpeta o un archivo en el dock lo ancla. Sin destino propio queda el aviso simple, que no asoma el dock.
        if drop::register(hwnd).is_err() {
            DragAcceptFiles(hwnd, true);
        }

        let first = crate::config::folder().is_some_and(|f| !f.join("config.json").exists());
        let restart = {
            let _hooks = Hooks::install(hwnd);
            let mut app = App::new(hwnd)?;
            if first {
                let _ = app.shared.config.save();
                app.open_settings()?;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            app.run()?;
            app.restart
        };
        let _ = CloseHandle(single);
        if restart && let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).args(args).spawn();
        }
        Ok(())
    }
}

fn create_layered(class: PCWSTR, passive: bool) -> Result<HWND> {
    let mut style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    if passive {
        style |= WS_EX_NOACTIVATE;
    } else if cfg!(feature = "wine") {
        // Wine solo da el teclado a las ventanas que gestiona el escritorio.
        style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_APPWINDOW;
    }
    unsafe { CreateWindowExW(style, class, w!("Brisa"), WS_POPUP, 0, 0, 1, 1, None, None, Some(GetModuleHandleW(None)?.into()), None) }
}

struct App {
    hwnd: HWND,
    shared: Shared,
    dock: Dock,
    panel: Option<Panel>,
    panel_part: Option<Part>,
    /// El panel que se acaba de cerrar, mientras se desvanece.
    leaving: Option<Panel>,
    /// La ventana que tenía el teclado antes de abrir un panel.
    before: HWND,
    server: Option<share::Server>,
    notch: Option<Notch>,
    settings: Option<Settings>,
    peek: Option<Peek>,
    /// La app cuyas ventanas se quieren ver, aún sin esperar lo bastante.
    peek_want: Option<String>,
    overview: Option<Overview>,
    toast: Option<Toast>,
    downloads: downloads::List,
    watch: Option<files::Watch>,
    /// El hilo que busca archivos y lo último que se le pidió.
    searcher: Option<(std::sync::mpsc::Sender<String>, String)>,
    media: Media,
    installed: Option<Arc<Vec<apps::Installed>>>,
    /// Lo fijado en la ventana de inicio. `None`: aún no se ha hecho la primera vez.
    start: Option<Vec<crate::start::Item>>,
    installed_at: Option<Instant>,
    weather_at: Option<Instant>,
    weather_tried: Option<Instant>,
    update_at: Option<Instant>,
    update_tried: Option<Instant>,
    guardian: bool,
    tray: Option<Tray>,
    /// La ventana a pantalla completa por la que el dock está escondido.
    cover: Option<HWND>,
    /// Lo último que dijo Windows sobre la pantalla completa.
    windows_says: bool,
    /// La pantalla y la zona de trabajo con las que se colocó el dock.
    areas: (RECT, RECT),
    claude_asked: Option<Instant>,
    /// Minutos desde que se abrió. En el segundo se anota cuántos iconos ocultos llegaron.
    minutes: u8,
    started: Instant,
    failing: Option<Instant>,
    picture_stale: bool,
    music_timer: u32,
    music_drawn: Instant,
    picture_timer: bool,
    second_timer: bool,
    dirty_panel: bool,
    dirty_notch: bool,
    dirty_settings: bool,
    dirty_peek: bool,
    dirty_toast: bool,
    flying: bool,
    quit: bool,
    restart: bool,
    /// Si había transparencia y vidrio la última vez que se miró.
    glass_seen: (bool, bool),
}

impl App {
    fn new(hwnd: HWND) -> Result<Self> {
        let config = Config::load();
        let style = shell::read_style();
        let look = Look::new(style.dark, style.accent, config.opacity, None, config.tone, config::Glass::Off, config.skin.palette());
        let quick = quick::State { game: config.game, ..Default::default() };
        let shared = Shared {
            config,
            look,
            look_for_music: look,
            look_for_settings: look,
            animate: style.animate,
            track: None,
            levels: [0.2; 4],
            weather: None,
            audio: Audio::new(hwnd),
            hotkey_taken: false,
            overview_taken: false,
            brightness: None,
            peek_open: false,
            aura: None,
            panel_open: false,
            quick,
            claude: Reading::Loading,
            claude_busy: false,
            newer: None,
            share: None,
            timer: None,
            start_before: None,
            engine: if cfg!(feature = "wine") { None } else { glass::Engine::start() },
            glass_off: None,
        };
        let (area, dpi) = shell::place(hwnd, &shared.config);
        let dock = Dock::new(hwnd, &shared, area, dpi)?;
        let mut app = Self {
            hwnd,
            shared,
            dock,
            panel: None,
            panel_part: None,
            leaving: None,
            before: HWND::default(),
            server: None,
            notch: None,
            settings: None,
            peek: None,
            peek_want: None,
            overview: None,
            toast: None,
            downloads: Default::default(),
            watch: None,
            searcher: None,
            media: Media::start(hwnd),
            installed: None,
            start: crate::start::load(),
            installed_at: None,
            weather_at: None,
            weather_tried: None,
            update_at: None,
            update_tried: None,
            guardian: false,
            tray: None,
            cover: None,
            windows_says: false,
            areas: shell::areas(),
            claude_asked: None,
            minutes: 0,
            started: Instant::now(),
            failing: None,
            picture_stale: false,
            music_timer: 0,
            music_drawn: Instant::now(),
            picture_timer: false,
            second_timer: false,
            dirty_panel: false,
            dirty_notch: false,
            dirty_settings: false,
            dirty_peek: false,
            dirty_toast: false,
            flying: false,
            quit: false,
            restart: false,
            glass_seen: (false, false),
        };
        arm_clock(hwnd);
        app.restyle();
        app.apply_taskbar();
        app.apply_hotkeys();
        app.place();
        app.media_changed();
        app.fetch_weather();
        app.apply_tray();
        app.ask_claude();
        app.watch_downloads();
        app.hide_later();
        journal::note(&format!("Brisa {} abierta", install::VERSION));
        Ok(app)
    }

    fn run(&mut self) -> Result<()> {
        let mut msg = MSG::default();
        let mut last = Instant::now();
        let mut moving = true;
        while !self.quit {
            unsafe {
                if !moving {
                    if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                        return Ok(());
                    }
                    dispatch(&msg);
                    // Tras dormir, el primer paso de la animación dura un fotograma, no todo lo dormido.
                    last = Instant::now() - Duration::from_millis(16);
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return Ok(());
                    }
                    dispatch(&msg);
                }
            }
            while let Some((hwnd, event)) = EVENTS.with_borrow_mut(|q| q.pop_front()) {
                let (name, before) = (event.name(), Instant::now());
                if let Err(e) = self.handle(hwnd, event) {
                    self.failed(&e)?;
                }
                slow(name, before);
                if self.quit {
                    return Ok(());
                }
            }
            let now = Instant::now();
            let drawing = now;
            moving = self.step((now - last).as_secs_f32());
            last = now;
            let drawn = match self.draw() {
                Ok(drawn) => {
                    if drawn {
                        self.failing = None;
                    }
                    drawn
                }
                Err(e) => {
                    self.failed(&e)?;
                    false
                }
            };
            // Dibujar puede cambiar a dónde va una animación: sin esto esperaría al próximo mensaje.
            moving |= self.panel.as_ref().is_some_and(|p| p.restless());
            slow("dibujar", drawing);
            if self.quit {
                return Ok(());
            }
            self.arm_timers();
            // También tras un dibujo suelto: un ratón rápido avisa hasta mil veces por segundo, y la pantalla no muestra más
            // de un fotograma por refresco. Los avisos que lleguen mientras tanto se juntan en uno.
            if moving || drawn {
                // El vidrio se entrega a Windows en los mensajes: atenderlos ya hace que llegue en el mismo fotograma.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_QUIT {
                            return Ok(());
                        }
                        dispatch(&msg);
                    }
                }
                wait_for_refresh(now);
            }
        }
        Ok(())
    }

    /// Un fallo suelto (la pantalla se apaga, se bloquea la sesión) no cierra Brisa: se reintenta. Si no se pasa, se reinicia.
    fn failed(&mut self, e: &Error) -> Result<()> {
        let since = *self.failing.get_or_insert_with(|| {
            journal::note(&format!("Fallo: {} ({:#010x})", e.message(), e.code().0));
            Instant::now()
        });
        unsafe { SetTimer(Some(self.hwnd), TIMER_RETRY, 250, None) };
        if since.elapsed() < Duration::from_secs(6) {
            return Ok(());
        }
        if self.started.elapsed() < Duration::from_secs(60) {
            return Err(e.clone());
        }
        journal::note("El fallo sigue: Brisa se reinicia");
        (self.restart, self.quit) = (true, true);
        Ok(())
    }

    fn step(&mut self, dt: f32) -> bool {
        let mut moving = self.dock.step(dt);
        let animate = self.shared.animate;
        if self.panel.as_mut().is_some_and(|p| p.advance(dt, animate)) {
            (moving, self.dirty_panel) = (true, true);
        }
        let mut run = |s: &mut Spring, dirty: &mut bool| {
            if !s.settled() {
                if !animate {
                    s.snap();
                }
                *dirty = true;
                moving |= s.step(dt);
            }
        };
        if let Some(p) = &mut self.panel {
            run(&mut p.open, &mut self.dirty_panel);
            run(&mut p.tall, &mut self.dirty_panel);
            run(&mut p.mark, &mut self.dirty_panel);
        }
        if let Some(p) = &mut self.leaving {
            let mut fading = false;
            run(&mut p.open, &mut fading);
            if p.gone() || !fading {
                self.leaving = None;
            }
        }
        if let Some(n) = &mut self.notch {
            run(&mut n.shown, &mut self.dirty_notch);
            run(&mut n.grown, &mut self.dirty_notch);
            if n.shown.settled() && n.shown.target == 0.0 {
                let _ = unsafe { DestroyWindow(n.hwnd) };
                self.notch = None;
            }
        }
        if let Some(t) = &mut self.toast {
            run(&mut t.open, &mut self.dirty_toast);
        }
        if let Some(o) = &mut self.overview {
            run(&mut o.open, &mut self.flying);
        }
        moving
    }

    fn draw(&mut self) -> Result<bool> {
        let any = self.dock.needs_drawing() || self.dirty_peek || self.dirty_toast || self.flying || self.overview.as_ref().is_some_and(|o| o.dirty) || self.dirty_panel || self.dirty_notch || self.dirty_settings;
        if self.dock.needs_drawing() && self.cover.is_none() {
            self.dock.draw(&self.shared)?;
        }
        if std::mem::take(&mut self.dirty_panel) {
            self.draw_panel(false, 0.0)?;
        }
        if let Some(p) = &mut self.leaving {
            p.draw(&self.shared, false, 0.0)?;
        }
        if std::mem::take(&mut self.dirty_notch) && self.cover.is_none() {
            self.draw_notch(false, 0.0)?;
        }
        if std::mem::take(&mut self.dirty_settings) {
            self.draw_settings(false, 0.0)?;
        }
        if std::mem::take(&mut self.dirty_peek) {
            self.draw_peek(false)?;
        }
        if std::mem::take(&mut self.dirty_toast) {
            self.draw_toast(false)?;
        }
        if self.overview.as_ref().is_some_and(|o| o.dirty) {
            self.draw_overview(false)?;
        }
        if std::mem::take(&mut self.flying)
            && let Some(o) = &mut self.overview
        {
            o.fly();
        }
        // Un vidrio que falla se apaga solo, y todo vuelve al aspecto sin él.
        if self.glass_seen.1 && !self.shared.engine.as_ref().is_some_and(|e| e.works()) {
            self.restyle();
        }
        Ok(any)
    }

    fn draw_panel(&mut self, pressed: bool, wheel: f32) -> Result<()> {
        let actions = self.panel.as_mut().map(|p| p.draw(&self.shared, pressed, wheel)).transpose()?;
        self.dirty_panel = pressed;
        self.act(actions.unwrap_or_default())
    }

    fn draw_notch(&mut self, pressed: bool, wheel: f32) -> Result<()> {
        let actions = self.notch.as_mut().map(|n| n.draw(&self.shared, pressed, wheel)).transpose()?;
        self.dirty_notch = pressed;
        self.act(actions.unwrap_or_default())
    }

    fn draw_settings(&mut self, pressed: bool, wheel: f32) -> Result<()> {
        let actions = self.settings.as_mut().map(|s| s.draw(&self.shared, pressed, wheel)).transpose()?;
        self.dirty_settings = pressed;
        self.act(actions.unwrap_or_default())
    }

    fn draw_peek(&mut self, pressed: bool) -> Result<()> {
        let actions = self.peek.as_mut().map(|p| p.draw(&self.shared, pressed)).transpose()?;
        self.act(actions.unwrap_or_default())
    }

    fn draw_overview(&mut self, pressed: bool) -> Result<()> {
        let actions = self.overview.as_mut().map(|o| o.draw(&self.shared, pressed)).transpose()?;
        self.act(actions.unwrap_or_default())
    }

    fn draw_toast(&mut self, pressed: bool) -> Result<()> {
        let Some(t) = &mut self.toast else { return Ok(()) };
        let actions = t.draw(&self.shared, &self.downloads.items, pressed)?;
        self.act(actions)
    }

    fn handle(&mut self, hwnd: HWND, event: Event) -> Result<()> {
        if self.peek.as_ref().is_some_and(|p| p.hwnd == hwnd) {
            return self.handle_peek(event);
        }
        if self.overview.as_ref().is_some_and(|o| o.hwnd == hwnd) {
            return self.handle_overview(event);
        }
        if self.toast.as_ref().is_some_and(|t| t.hwnd == hwnd) {
            return self.handle_toast(event);
        }
        if self.panel.as_ref().is_some_and(|p| p.hwnd == hwnd) {
            return self.handle_panel(event);
        }
        if self.notch.as_ref().is_some_and(|n| n.hwnd == hwnd) {
            return self.handle_notch(event);
        }
        if self.settings.as_ref().is_some_and(|s| s.hwnd == hwnd) {
            return self.handle_settings(event);
        }
        if hwnd == self.hwnd { self.handle_dock(event) } else { Ok(()) }
    }

    fn handle_peek(&mut self, event: Event) -> Result<()> {
        let Some(p) = &mut self.peek else { return Ok(()) };
        match event {
            Event::Move(x, y) => p.pointer(Some((x, y))),
            Event::Leave => {
                p.pointer(None);
                self.peek_want = None;
                unsafe { SetTimer(Some(self.hwnd), TIMER_PEEK, 260, None) };
            }
            Event::Press => return self.draw_peek(true),
            _ => return Ok(()),
        }
        self.dirty_peek = true;
        Ok(())
    }

    fn handle_overview(&mut self, event: Event) -> Result<()> {
        let Some(o) = &mut self.overview else { return Ok(()) };
        match event {
            Event::Move(x, y) => o.pointer(Some((x, y))),
            Event::Leave => o.pointer(None),
            Event::Press => return self.draw_overview(true),
            Event::Key(VK_RIGHT | VK_DOWN | VK_TAB) => o.arrow(1),
            Event::Key(VK_LEFT | VK_UP) => o.arrow(-1),
            Event::Key(VK_RETURN) => {
                if let Some(h) = o.chosen() {
                    return self.act(vec![Action::Activate(h)]);
                }
            }
            Event::Key(VK_ESCAPE) | Event::Inactive | Event::Close => self.close_overview(),
            _ => {}
        }
        Ok(())
    }

    fn handle_toast(&mut self, event: Event) -> Result<()> {
        let Some(t) = &mut self.toast else { return Ok(()) };
        match event {
            Event::Move(x, y) => t.pointer(Some((x, y))),
            Event::Leave => t.pointer(None),
            Event::Press => return self.draw_toast(true),
            _ => return Ok(()),
        }
        self.dirty_toast = true;
        Ok(())
    }

    /// Mira sobre qué app está el ratón. Las miniaturas esperan un poco: cruzar el dock no debe abrirlas.
    fn aim(&mut self) {
        let mut at = POINT::default();
        let mut r = RECT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let free = self.shared.config.previews && self.dock.has_pointer() && !self.dock.dragging() && self.panel.is_none() && self.overview.is_none();
        let want = if free { self.dock.hit(&self.shared, (at.x - r.left, at.y - r.top)).and_then(|part| self.dock.open_app(part)).map(|a| a.0.to_string()) } else { None };
        if want == self.peek_want {
            return;
        }
        let wait = match (&want, &self.peek) {
            (Some(_), Some(_)) => 90,
            (Some(_), None) => 380,
            _ => 260,
        };
        self.peek_want = want;
        unsafe { SetTimer(Some(self.hwnd), TIMER_PEEK, wait, None) };
    }

    fn update_peek(&mut self) -> Result<()> {
        let Some(key) = self.peek_want.clone() else {
            if !self.peek.as_ref().is_some_and(|p| p.has_pointer()) {
                self.close_peek();
            }
            return Ok(());
        };
        let Some(part) = self.dock.part_of(&key) else { return Ok(self.close_peek()) };
        let found = self.dock.open_app(part).map(|(_, name, windows)| (name.to_string(), windows.to_vec()));
        let Some((name, windows)) = found else { return Ok(self.close_peek()) };
        if self.peek.as_ref().is_some_and(|p| p.key == key && p.shows(&windows)) {
            return Ok(());
        }
        let scale = self.dpi();
        let (edge, (x, y), air) = (self.dock.edge(), self.dock.above_icons(&self.shared, part), (12.0 * scale) as i32);
        // La ventana lleva aire alrededor para su sombra.
        let anchor = match edge {
            Edge::Bottom => (x, y + air),
            Edge::Top => (x, y - air),
            Edge::Left => (x - air, y),
            Edge::Right => (x + air, y),
        };
        let hwnd = create_layered(CLASS_PANEL, true)?;
        let peek = Peek::new(hwnd, &key, &name, &windows, (edge, anchor), area_of(self.dock.room()), scale).inspect_err(|_| drop(unsafe { DestroyWindow(hwnd) }))?;
        let _old = self.peek.replace(peek);
        self.shared.peek_open = true;
        self.dock.dirty = true;
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        self.draw_peek(false)
    }

    fn close_peek(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PEEK) };
        if self.peek.take().is_some() {
            self.shared.peek_open = false;
            self.dock.dirty = true;
            self.hide_later();
        }
    }

    fn open_overview(&mut self) -> Result<()> {
        self.close_panel();
        self.close_peek();
        if self.overview.is_some() || self.cover.is_some() {
            self.close_overview();
            return Ok(());
        }
        let windows = self.dock.all_windows();
        let hwnd = create_layered(CLASS_PANEL, false)?;
        let new = Overview::new(hwnd, windows, shell::screen(), self.dock.room(), self.dpi(), self.shared.animate);
        self.overview = Some(new.inspect_err(|_| drop(unsafe { DestroyWindow(hwnd) }))?);
        self.dock.shown.target = 1.0;
        self.draw_overview(false)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        if let Some(o) = &mut self.overview {
            o.fly();
        }
        // El dock sigue a mano, por encima.
        shell::bring_forward(self.hwnd);
        self.dock.glass().follow(self.hwnd);
        Ok(())
    }

    fn close_overview(&mut self) {
        if self.overview.take().is_some() {
            self.hide_later();
        }
    }

    fn watch_downloads(&mut self) {
        if !self.shared.config.downloads {
            self.watch = None;
            self.downloads.clear();
            self.show_downloads();
        } else if self.watch.is_none() {
            self.watch = files::Watch::start();
        }
    }

    fn check_downloads(&mut self, dt: f32) {
        // Lo que termina durante un juego espera a que se pueda ver.
        let hold = self.cover.is_some() || self.toast.as_ref().is_some_and(|t| t.has_pointer());
        self.downloads.tick(dt, DOWNLOAD_STAYS, hold, |f| std::fs::metadata(f).ok().map(|m| m.len()));
        self.show_downloads();
    }

    /// Pone, actualiza o quita el aviso, y para el reloj cuando no queda nada que mirar.
    fn show_downloads(&mut self) {
        if self.downloads.idle() {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS) };
        } else {
            unsafe { SetTimer(Some(self.hwnd), TIMER_DOWNLOADS, 1000, None) };
        }
        let rang = self.shared.timer.is_some_and(|t| t.rang);
        if (self.downloads.items.is_empty() && !rang && self.shared.offered().is_none()) || self.cover.is_some() {
            self.toast = None;
            return;
        }
        let scale = self.dpi();
        let room = self.dock.room();
        let mut corner = (room.right - (4.0 * scale) as i32, room.bottom - (2.0 * scale) as i32);
        // Un panel en esa misma esquina no se tapa: el aviso se pone encima de él.
        if let Some(p) = self.panel.as_ref().filter(|p| !matches!(p.kind, Kind::Search { .. })) {
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(p.hwnd, &mut r) };
            let near = r.right > corner.0 - (380.0 * scale) as i32 && r.bottom > corner.1 - (130.0 * scale) as i32;
            corner.1 = if near && r.top > (130.0 * scale) as i32 { r.top + (18.0 * scale) as i32 } else { corner.1 };
        }
        if self.toast.is_none() && let Ok(hwnd) = create_layered(CLASS_PANEL, true) {
            match Toast::new(hwnd, corner, scale, self.shared.animate) {
                Ok(t) => {
                    self.toast = Some(t);
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
                Err(_) => drop(unsafe { DestroyWindow(hwnd) }),
            }
        }
        if let Some(t) = &mut self.toast {
            (t.corner, t.scale) = (corner, scale);
        }
        self.dirty_toast = true;
    }

    /// Pregunta por archivos cuando cambia lo escrito.
    fn look_for_files(&mut self) {
        let Some(query) = self.panel.as_ref().and_then(|p| p.query()) else { return };
        if let Some((to, last)) = &mut self.searcher
            && last != query
        {
            *last = query.to_string();
            let _ = to.send(last.clone());
        }
    }

    fn handle_panel(&mut self, event: Event) -> Result<()> {
        let Some(p) = &mut self.panel else { return Ok(()) };
        match event {
            Event::Move(x, y) => p.pointer(Some((x, y))),
            Event::Leave => p.pointer(None),
            // El menú de un icono se abre al soltar: con el botón aún pulsado, se cerraría solo.
            Event::Press if matches!(p.kind, Kind::Tray) => {}
            Event::Release(..) if matches!(p.kind, Kind::Tray) => return self.draw_panel(true, 0.0),
            Event::Press => return self.draw_panel(true, 0.0),
            Event::Release(..) => p.release(),
            Event::Menu(..) => {
                p.right = true;
                return self.draw_panel(false, 0.0);
            }
            Event::Wheel(v) => {
                self.draw_panel(false, v)?;
                self.dirty_panel = self.panel.is_some();
                return Ok(());
            }
            Event::Key(VK_TAB) => p.next_tab(unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0),
            // Mientras se usa el teléfono, el código sigue a la vista aunque se pulse otra ventana.
            Event::Inactive if matches!(p.kind, Kind::Share) => {}
            Event::Key(VK_ESCAPE) if p.back() => {}
            Event::Key(VK_ESCAPE) | Event::Inactive | Event::Close => {
                self.close_panel();
                return Ok(());
            }
            Event::Key(k @ (VK_UP | VK_LEFT)) => p.arrow(false, k == VK_UP),
            Event::Key(k @ (VK_DOWN | VK_RIGHT)) => p.arrow(true, k == VK_DOWN),
            Event::Char(c) => {
                let action = p.character(c);
                self.dirty_panel = true;
                self.look_for_files();
                return self.act(action.into_iter().collect());
            }
            _ => return Ok(()),
        }
        self.dirty_panel = true;
        Ok(())
    }

    fn handle_notch(&mut self, event: Event) -> Result<()> {
        let Some(n) = &mut self.notch else { return Ok(()) };
        match event {
            Event::Move(x, y) => n.pointer(Some((x, y))),
            Event::Leave => n.pointer(None),
            Event::Press => return self.draw_notch(true, 0.0),
            Event::Release(..) => n.release(),
            Event::Wheel(v) => return self.draw_notch(false, v),
            _ => return Ok(()),
        }
        self.dirty_notch = true;
        Ok(())
    }

    fn handle_settings(&mut self, event: Event) -> Result<()> {
        let Some(s) = &mut self.settings else { return Ok(()) };
        match event {
            Event::Move(x, y) => s.pointer(Some((x, y))),
            Event::Leave => s.pointer(None),
            Event::Press => return self.draw_settings(true, 0.0),
            Event::Release(..) => s.release(),
            Event::Wheel(v) => return self.draw_settings(false, v),
            Event::Char(c) => {
                let action = s.character(c);
                self.dirty_settings = true;
                return self.act(action.into_iter().collect());
            }
            Event::Place => {
                s.scale = unsafe { GetDpiForWindow(s.hwnd) }.max(96) as f32 / 96.0;
                size_settings(s.hwnd, s.scale, false);
            }
            Event::Paint | Event::Style => {}
            Event::Close => {
                let _ = unsafe { DestroyWindow(s.hwnd) };
                self.settings = None;
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.dirty_settings = true;
        Ok(())
    }

    fn handle_dock(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Move(x, y) => {
                self.dock.pointer(Some((x, y)));
                self.dock.drag(&self.shared);
                if let Some(order) = self.dock.carry(&self.shared) {
                    self.shared.config.order = order;
                    self.save_later();
                }
                self.aim();
                self.dock.shown.target = 1.0;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_HIDE) };
            }
            Event::Leave if self.dock.dragging() => {}
            Event::Leave => {
                self.dock.pointer(None);
                self.aim();
                self.hide_later();
            }
            Event::Press => {
                self.close_peek();
                self.dock.press(&self.shared);
            }
            Event::Lost => self.dock.cancel_drag(),
            Event::Release(x, y) => {
                let mut r = RECT::default();
                let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
                let inside = (0..r.right).contains(&x) && (0..r.bottom).contains(&y);
                let dropped = self.dock.drop_app(&self.shared) | self.dock.drop_piece(&self.shared);
                self.dock.cancel_drag();
                if !inside {
                    self.dock.pointer(None);
                    self.hide_later();
                }
                if dropped || !inside {
                    return Ok(());
                }
                self.close_overview();
                let action = self.dock.click(&self.shared, (x, y));
                // El dock nunca toma el foco, así que el panel no se entera solo de este clic.
                if !matches!(action, Some(Action::Part(_))) {
                    self.close_panel();
                }
                return self.act(action.into_iter().collect());
            }
            Event::Middle(x, y) => self.dock.open_new(&self.shared, (x, y)),
            Event::Pin(path) => self.dock.pin(path),
            Event::DragOver(x, y) => {
                self.dock.pointer(Some((x, y)));
                self.dock.shown.target = 1.0;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_HIDE) };
            }
            Event::Wheel(v) => self.wheel(v),
            Event::Menu(x, y) => {
                self.close_panel();
                // El menú detiene el bucle: un panel a medio desvanecer se quedaría a la vista.
                self.leaving = None;
                self.close_peek();
                self.close_overview();
                let items = self.dock.menu_at(&self.shared, (x, y));
                let choice = show_menu(self.hwnd, &items, self.dock.edge(), self.dock.room());
                self.dock.pointer(None);
                self.hide_later();
                match choice {
                    Some(Choice::Quit) => self.quit = true,
                    Some(Choice::Settings) => self.open_settings()?,
                    Some(Choice::Overview) => self.open_overview()?,
                    Some(Choice::Game) => self.press_quick(Quick::Game),
                    Some(Choice::Update) => self.act(vec![Action::Update])?,
                    Some(c) => self.dock.choose(c),
                    None => {}
                }
            }
            Event::Timer(TIMER_SCAN) => {
                let front = self.dock.scan();
                self.check_cover();
                self.stay_visible(front);
                let room = self.dock.room();
                if let Some(o) = &mut self.overview {
                    o.keep(apps::alive, room);
                    self.flying = true;
                }
                if self.peek.is_some() {
                    self.peek_want = self.peek.as_ref().map(|p| p.key.clone()).filter(|_| self.dock.has_pointer() || self.peek.as_ref().is_some_and(|p| p.has_pointer()));
                    self.update_peek()?;
                }
            }
            Event::Timer(TIMER_PEEK) => self.update_peek()?,
            Event::Timer(TIMER_DOWNLOADS) => self.check_downloads(1.0),
            Event::Timer(TIMER_COUNTDOWN) => self.countdown(),
            Event::Timer(TIMER_SECOND) => {
                self.dock.tick_clock();
            }
            Event::Timer(TIMER_COVER) => self.check_cover(),
            Event::Timer(TIMER_RETRY) => {
                self.dock.dirty = true;
                self.dirty_panel = self.panel.is_some();
                self.dirty_notch = self.notch.is_some();
                self.dirty_settings = self.settings.is_some();
            }
            Event::Timer(TIMER_TRAY) => {
                if let Some(t) = &self.tray {
                    t.stay_first();
                    t.announce();
                }
            }
            Event::Timer(TIMER_CLOCK) => {
                arm_clock(self.hwnd);
                self.dock.refresh_clock(self.shared.config.seconds);
                // Si falló, se reintenta a los cinco minutos.
                let old = self.weather_at.is_none_or(|t| t.elapsed() > WEATHER_EVERY);
                if old && self.weather_tried.is_none_or(|t| t.elapsed() > Duration::from_secs(290)) {
                    self.fetch_weather();
                }
                self.check_update();
                // El ahorro de batería no avisa a esta ventana: se mira una vez por minuto.
                if shell::read_style().transparent != self.glass_seen.0 {
                    self.restyle();
                }
                self.check_claude();
                if self.server.as_ref().is_some_and(|s| s.quiet() > SHARE_WAITS) {
                    self.end_share();
                }
                self.minutes = self.minutes.saturating_add(1);
                if self.tray.is_some() && self.minutes == 2 {
                    journal::note(&format!("Iconos ocultos recibidos: {}", tray::with_icons(|i| i.len())));
                }
            }
            Event::Timer(TIMER_PICTURE) => {
                self.picture_timer = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PICTURE) };
                self.dock.next_frame();
            }
            Event::Timer(TIMER_MUSIC) => self.music_tick(),
            Event::Timer(TIMER_SAVE) => {
                let _ = self.shared.config.save();
                if std::mem::take(&mut self.picture_stale) {
                    self.dock.load_picture(&self.shared.config);
                }
            }
            Event::Timer(TIMER_HIDE) => {
                if self.shared.config.auto_hide && !self.dock.has_pointer() && self.panel.is_none() && self.peek.is_none() && self.overview.is_none() {
                    self.dock.shown.target = 0.0;
                }
            }
            Event::Place => self.place(),
            Event::Style => {
                self.restyle();
                self.dock.refresh_clock(self.shared.config.seconds);
            }
            Event::Fullscreen(on) => {
                self.windows_says = on;
                self.check_cover();
                // El aviso puede llegar antes de que la ventana tenga su tamaño final.
                unsafe { SetTimer(Some(self.hwnd), TIMER_COVER, 400, None) };
            }
            Event::ExplorerRestarted => {
                shell::app_bar(self.hwnd, ABM_NEW);
                journal::note("El Explorador se reinició");
                self.windows_says = false;
                self.check_cover();
                self.show_windows();
                self.apply_taskbar();
                self.place();
                self.dock.scan();
                // Los programas acaban de entregar sus iconos a la barra nueva: se les pide otra vez.
                if let Some(t) = &self.tray {
                    t.stay_first();
                    unsafe { SetTimer(Some(self.hwnd), TIMER_TRAY, 1500, None) };
                }
            }
            Event::TaskbarShown => {
                if self.shared.config.hide_taskbar {
                    taskbar::hide_windows();
                }
                if let Some(t) = &self.tray {
                    t.stay_first();
                }
            }
            Event::Tray => self.dirty_panel |= self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Tray)),
            Event::Hotkey(HOTKEY_TASKBAR) => {
                let config = Config { hide_taskbar: false, ..self.shared.config.clone() };
                self.set_config(config)?;
            }
            Event::Hotkey(which) => {
                // El juego puede acabar de ocupar la pantalla sin que se haya notado todavía.
                self.check_cover();
                if self.shared.config.frees_shortcuts(self.cover.is_some()) {
                } else if which == HOTKEY_OVERVIEW {
                    self.open_overview()?;
                } else if which == HOTKEY_SEARCH {
                    self.open_part(Part::Search)?;
                }
            }
            Event::Media => self.media_changed(),
            Event::Audio(device) => {
                if device {
                    self.shared.audio.reconnect();
                } else {
                    self.shared.audio.refresh();
                }
                if device {
                    self.list_outputs();
                }
                self.dock.dirty = true;
                self.dirty_panel = self.panel.is_some();
            }
            Event::Data => self.receive(),
            Event::OpenSettings => {
                // Abrir Brisa otra vez también rescata un dock que no se ve.
                self.windows_says = false;
                self.check_cover();
                self.place();
                self.show_windows();
                shell::bring_forward(self.hwnd);
                self.dock.shown.target = 1.0;
                self.hide_later();
                self.open_settings()?;
            }
            Event::Quit => self.quit = true,
            _ => {}
        }
        Ok(())
    }

    fn receive(&mut self) {
        for data in std::mem::take(&mut *DATA.lock().unwrap()) {
            match data {
                Data::Weather(w) => {
                    // Sin conexión se conserva lo último que se supo, hasta tres horas.
                    if w.is_some() {
                        self.weather_at = Some(Instant::now());
                        self.shared.weather = w;
                    } else if self.weather_at.is_none_or(|t| t.elapsed() > WEATHER_EVERY * 6) {
                        self.shared.weather = None;
                    }
                    self.dock.dirty = true;
                    self.dirty_panel = self.panel.is_some();
                }
                Data::Newer(answer) => {
                    if let Some(newer) = answer {
                        self.update_at = Some(Instant::now());
                        self.shared.newer = newer;
                        self.dirty_settings = true;
                        self.show_downloads();
                    }
                }
                Data::Radios { wifi, bluetooth } => {
                    (self.shared.quick.wifi, self.shared.quick.bluetooth) = (wifi, bluetooth);
                    if let Some(Panel { kind: Kind::Search { doings, .. }, .. }) = &mut self.panel {
                        *doings = quick::doings(&self.shared.quick);
                    }
                    self.dirty_panel = self.panel.is_some();
                }
                Data::Claude { reading, done } => {
                    // Un dato viejo no pisa a otro más nuevo.
                    let at = |r: &Reading| if let Reading::Known(Usage { read_at, .. }) = r { *read_at } else { -1 };
                    if done || at(&reading) > at(&self.shared.claude) {
                        self.shared.claude = reading;
                    }
                    self.shared.claude_busy &= !done;
                    self.dock.dirty = true;
                    self.dirty_panel = self.panel.is_some();
                    self.dirty_settings = self.settings.is_some();
                }
                Data::Files(asked, list) => {
                    if let Some(Panel { kind: Kind::Search { query, files, .. }, .. }) = &mut self.panel
                        && *query == asked
                    {
                        *files = list;
                        self.dirty_panel = true;
                    }
                }
                Data::Downloads(list) => {
                    list.into_iter().for_each(|c| self.downloads.change(c));
                    self.check_downloads(0.0);
                }
                Data::Icons => self.dirty_panel |= self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Launch(_))),
                Data::Share(e) => {
                    let text = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
                    match e {
                        share::Event::Visit(who) => {
                            if let Some(s) = &mut self.shared.share {
                                s.visitor = Some(who);
                            }
                            self.dirty_panel = self.panel.is_some();
                        }
                        share::Event::Start { id, from, path, total } => {
                            self.downloads.receive(text(path), Sender { id, name: from, total });
                            self.show_downloads();
                        }
                        share::Event::Progress { id, bytes } => {
                            self.downloads.received(id, bytes);
                            self.dirty_toast = self.toast.is_some();
                        }
                        share::Event::End { id, path } => {
                            self.downloads.landed(id, path.map(text));
                            self.show_downloads();
                        }
                    }
                }
                Data::Brightness(v) => {
                    self.shared.brightness = v.filter(|_| self.shared.config.brightness);
                    self.dirty_panel = self.panel.is_some();
                }
                Data::Cities(list) => {
                    if let Some(s) = &mut self.settings {
                        (s.cities, s.searching) = (Some(list), false);
                        self.dirty_settings = true;
                    }
                }
                Data::Apps(list) => {
                    let list = Arc::new(list);
                    self.installed = Some(list.clone());
                    if self.start.is_none() {
                        self.arrange_start();
                    }
                    match self.panel.as_mut().map(|p| &mut p.kind) {
                        Some(Kind::Search { apps, .. }) => *apps = Some(list),
                        Some(Kind::Launch(s)) => (s.apps, s.items) = (Some(list), s.items.take().or_else(|| self.start.clone())),
                        _ => {}
                    }
                    self.dirty_panel = self.panel.is_some();
                }
            }
        }
    }

    fn act(&mut self, actions: Vec<Action>) -> Result<()> {
        for a in actions {
            match a {
                Action::Part(p) => self.open_part(p)?,
                Action::Launch(key) => {
                    self.close_panel();
                    apps::launch(&key);
                }
                Action::Web(q) => {
                    self.close_panel();
                    apps::launch(&self.shared.config.engine.url(&q));
                }
                Action::Copy(text) => {
                    shell::copy(self.hwnd, &text);
                    self.close_panel();
                }
                Action::Media(c) => self.media.run(c),
                Action::Music(place) => {
                    let config = Config { music: place, ..self.shared.config.clone() };
                    self.set_config(config)?;
                }
                Action::Volume(v) => {
                    self.shared.audio.set(v);
                    self.dock.dirty = true;
                    self.dirty_panel = self.panel.is_some();
                }
                Action::Mute => {
                    self.shared.audio.toggle_mute();
                    self.dock.dirty = true;
                    self.dirty_panel = true;
                }
                Action::Config(c) => self.set_config(*c)?,
                Action::StartWithWindows(on) => {
                    if let Ok(exe) = std::env::current_exe() {
                        install::set_start_with_windows(on, &exe);
                    }
                }
                Action::PickPicture => {
                    let owner = self.settings.as_ref().map(|s| s.hwnd);
                    if let Some(path) = shell::pick_picture(owner) {
                        let config = Config { start_picture: Some(path), ..self.shared.config.clone() };
                        // Puede ser otro archivo con el mismo nombre.
                        self.picture_stale = true;
                        self.set_config(config)?;
                        self.save_later();
                    }
                }
                Action::FindCity(name) => {
                    std::thread::spawn(move || {
                        let found = net::text(weather::CITY_HOST, &weather::city_path(&name));
                        deliver(Data::Cities(found.and_then(|t| weather::parse_cities(&t)).unwrap_or_default()));
                    });
                }
                Action::Quick(q) => self.press_quick(q),
                Action::EditQuick => {
                    self.close_panel();
                    self.open_settings()?;
                    if let Some(s) = &mut self.settings {
                        s.show(Page::Quick);
                    }
                }
                Action::Timer(does) => self.set_timer(does),
                Action::Power(does) => {
                    self.close_panel();
                    quick::power(does);
                }
                Action::Player => self.show_panel(Kind::Player, Part::Control)?,
                Action::SaveStart(items) => {
                    if let Err(e) = crate::start::save(&items) {
                        journal::note(&format!("No se pudo guardar el inicio ({e})"));
                    }
                    (self.start, self.shared.start_before) = (Some(items), None);
                }
                Action::StartSettings => {
                    self.close_panel();
                    self.open_settings()?;
                    if let Some(s) = &mut self.settings {
                        s.show(Page::Start);
                    }
                }
                Action::ArrangeStart => {
                    match self.shared.start_before.take() {
                        Some(old) => {
                            let _ = crate::start::save(&old);
                            self.start = Some(old);
                        }
                        None if self.installed.is_some() => {
                            let old = self.start.take();
                            self.arrange_start();
                            self.shared.start_before = old;
                        }
                        // Al terminar de leer las apps se ordena solo.
                        None => {
                            self.shared.start_before = self.start.take();
                            self.load_installed();
                        }
                    }
                    self.dirty_settings = true;
                }
                Action::WindowsStart => {
                    self.close_panel();
                    shell::press(&[VK_LWIN]);
                }
                Action::Output(o) => {
                    if self.shared.audio.choose(&o) {
                        self.list_outputs();
                        self.dock.dirty = true;
                        self.dirty_panel = true;
                    } else {
                        journal::note("Windows no dejó cambiar la salida de audio");
                        self.close_panel();
                        apps::launch("ms-settings:sound-devices");
                    }
                }
                Action::ShareFiles => {
                    let picked = shell::pick_files(self.panel.as_ref().map(|p| p.hwnd));
                    if let Some(s) = &self.server {
                        picked.into_iter().for_each(|p| s.offer(p));
                        let names = s.offers().iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
                        if let Some(view) = &mut self.shared.share {
                            view.offers = names;
                        }
                    }
                    self.dirty_panel = self.panel.is_some();
                }
                Action::ShareEnd => {
                    self.end_share();
                    self.close_panel();
                }
                Action::CancelShare(id) => {
                    if let Some(s) = &self.server {
                        s.cancel(id);
                    }
                }
                Action::Tray(window, id, click) => tray::click(window, id, click),
                Action::ClaudeRefresh => {
                    self.ask_claude();
                    self.dirty_panel = self.panel.is_some();
                }
                Action::ClaudeSignIn => {
                    self.close_panel();
                    claude::sign_in();
                }
                Action::Brightness(v) => {
                    self.shared.brightness = Some(v);
                    brightness::set(v);
                    self.dirty_panel = self.panel.is_some();
                }
                Action::Do(does) => {
                    self.close_panel();
                    match does {
                        Does::Quick(q) => self.press_quick(q),
                        Does::Calendar => self.open_part(Part::Clock)?,
                        Does::Downloads => {
                            if let Some(folder) = files::downloads_folder() {
                                apps::launch(&folder.to_string_lossy());
                            }
                        }
                        Does::Settings => self.open_settings()?,
                    }
                }
                Action::Activate(h) => {
                    // Primero la elegida: así el foco no pasa por ninguna otra.
                    apps::activate(h);
                    self.close_peek();
                    self.close_overview();
                }
                Action::CloseWindow(h) => apps::close(h),
                Action::Overview => self.open_overview()?,
                Action::Desktops => {
                    self.close_overview();
                    shell::press(&[VK_LWIN, VK_TAB]);
                }
                Action::Notifications => {
                    self.close_panel();
                    shell::press(&[VK_LWIN, VK_N]);
                }
                Action::Reveal(path) => {
                    self.close_panel();
                    files::reveal(&path);
                }
                Action::DismissDownload(file) => {
                    self.downloads.items.retain(|d| d.file != file);
                    self.show_downloads();
                }
                Action::ClosePanel => {
                    self.close_panel();
                    self.close_overview();
                }
                Action::Redraw => self.dirty_panel = true,
                Action::Update => {
                    self.close_panel();
                    apps::launch(crate::update::DOWNLOAD);
                    self.skip_update()?;
                }
                Action::SkipUpdate => self.skip_update()?,
                Action::Restart => (self.restart, self.quit) = (true, true),
                Action::Quit => self.quit = true,
            }
        }
        Ok(())
    }

    fn set_config(&mut self, new: Config) -> Result<()> {
        let old = std::mem::replace(&mut self.shared.config, new);
        let new = &self.shared.config;
        if old == *new {
            return Ok(());
        }
        let spot = |c: &Config| (c.size, c.reserve_space, c.auto_hide, c.hide_taskbar, c.edge, c.shape);
        let place = spot(&old) != spot(new);
        let taskbar = old.hide_taskbar != new.hide_taskbar;
        let keys = |c: &Config| (c.search_shortcut, c.overview_shortcut, c.game, c.game_auto);
        let hotkeys = taskbar || keys(&old) != keys(new);
        self.shared.quick.game = new.game;
        let downloads = old.downloads != new.downloads;
        if !new.brightness {
            self.shared.brightness = None;
        }
        let tray = old.tray != new.tray;
        let claude = (old.claude == ClaudeStyle::Hidden && new.claude != ClaudeStyle::Hidden) || old.claude_minutes != new.claude_minutes;
        let weather = (&old.city, old.fahrenheit, old.weather) != (&new.city, new.fahrenheit, new.weather);
        // Decodificar un GIF cuesta: se espera a que el deslizador se detenga.
        self.picture_stale |= (&old.start_picture, old.start_width, old.size) != (&new.start_picture, new.start_width, new.size);
        self.dock.shown.target = 1.0;
        if taskbar {
            self.apply_taskbar();
        }
        if hotkeys {
            self.apply_hotkeys();
        }
        if place {
            self.close_peek();
            self.close_overview();
            self.place();
        }
        if weather {
            self.shared.weather = None;
            self.weather_at = None;
            self.fetch_weather();
        }
        if tray {
            self.apply_tray();
        }
        if claude {
            self.ask_claude();
        }
        self.dock.refresh_clock(self.shared.config.seconds);
        if downloads {
            self.watch_downloads();
        }
        self.restyle();
        self.media_changed();
        self.hide_later();
        self.save_later();
        Ok(())
    }

    /// Esconde el dock ante un juego o un vídeo, y lo devuelve al terminar aunque Windows no avise.
    fn check_cover(&mut self) {
        let now = apps::cover(shell::screen(), self.windows_says, self.cover);
        let (was, is) = (self.cover.is_some(), now.is_some());
        self.cover = now;
        if was != is {
            match now {
                Some(h) => {
                    let program = apps::window_program(h).unwrap_or_default();
                    journal::note(&format!("Pantalla completa de {}: el dock se aparta", program.rsplit('\\').next().unwrap_or_default()));
                }
                None => journal::note("Fin de la pantalla completa: el dock vuelve"),
            }
            self.show_windows();
            self.apply_hotkeys();
        }
        unsafe {
            if is {
                SetTimer(Some(self.hwnd), TIMER_COVER, COVER_EVERY_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_COVER);
            }
        }
    }

    /// Cada vez que cambian las ventanas se comprueba que el dock siga donde debe.
    fn stay_visible(&mut self, front_changed: bool) {
        if let Some(t) = &self.tray {
            t.stay_first();
        }
        if self.cover.is_some() {
            return;
        }
        if shell::areas() != self.areas {
            journal::note("La pantalla cambió sin aviso: el dock se recoloca");
            self.place();
        }
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            journal::note("El dock estaba oculto sin motivo: vuelve");
            self.show_windows();
        }
        if front_changed && self.panel.is_none() {
            shell::bring_forward(self.hwnd);
            self.dock.glass().follow(self.hwnd);
            if let Some(n) = &self.notch {
                shell::bring_forward(n.hwnd);
                n.glass.follow(n.hwnd);
            }
        }
    }

    fn apply_tray(&mut self) {
        if !self.shared.config.tray {
            self.tray = None;
        } else if self.tray.is_none() {
            self.tray = Tray::open().inspect_err(|e| journal::note(&format!("Sin iconos ocultos: {}", e.message()))).ok();
        }
    }

    fn ask_claude(&mut self) {
        if self.shared.config.claude != ClaudeStyle::Hidden {
            self.claude_asked = Some(Instant::now());
            self.shared.claude_busy = true;
            claude::ask();
        }
    }

    /// Una vez por minuto. Con un juego delante o sin nadie en el teclado no se pregunta.
    fn check_claude(&mut self) {
        let c = &self.shared.config;
        if c.claude == ClaudeStyle::Hidden {
            return;
        }
        let every = Duration::from_secs(c.claude_minutes as u64 * 60 - 5);
        if self.claude_asked.is_none_or(|t| t.elapsed() > every) && self.cover.is_none() && shell::idle() < Duration::from_secs(600) {
            self.ask_claude();
        } else {
            claude::look_again();
        }
        self.dock.touch(Part::Claude);
    }

    fn press_quick(&mut self, q: Quick) {
        let on = !self.shared.quick.of(q).unwrap_or(false);
        let state = &mut self.shared.quick;
        match q {
            Quick::Wifi | Quick::Bluetooth => {
                *(if q == Quick::Wifi { &mut state.wifi } else { &mut state.bluetooth }) = Some(on);
                quick::refresh_radios(Some((q, on)));
            }
            Quick::Microphone => {
                self.shared.audio.set_microphone(on);
                state.microphone = self.shared.audio.microphone_on();
            }
            Quick::Dark => {
                state.dark = on;
                quick::set_dark(on);
            }
            Quick::Game => {
                let config = Config { game: on, ..self.shared.config.clone() };
                let _ = self.set_config(config);
            }
            Quick::Awake => {
                state.awake = on;
                quick::set_awake(on);
            }
            _ => self.close_panel(),
        }
        match q {
            Quick::Share => drop(self.open_share().inspect_err(|e| journal::note(&format!("Sin compartir: {}", e.message())))),
            Quick::Timer => drop(self.open_part(Part::Timer).inspect_err(|e| journal::note(&format!("Sin temporizador: {}", e.message())))),
            Quick::Power => drop(self.show_panel(Kind::Power { progress: 0.0 }, Part::Control).inspect_err(|e| journal::note(&format!("Sin menú de apagado: {}", e.message())))),
            Quick::Snip => apps::launch("ms-screenclip:"),
            Quick::Tasks => apps::launch("taskmgr.exe"),
            Quick::Lock => quick::lock(),
            Quick::Settings => apps::launch("ms-settings:"),
            Quick::Overview => drop(self.open_overview().inspect_err(|e| journal::note(&format!("Sin vista de ventanas: {}", e.message())))),
            Quick::Windows => shell::press(&[VK_LWIN, VK_A]),
            _ => {}
        }
        self.dirty_panel = self.panel.is_some();
    }

    fn save_later(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_SAVE, 400, None) };
    }

    fn hide_later(&self) {
        if self.shared.config.auto_hide {
            unsafe { SetTimer(Some(self.hwnd), TIMER_HIDE, 500, None) };
        }
    }

    fn apply_taskbar(&mut self) {
        let hide = self.shared.config.hide_taskbar;
        HIDING_TASKBAR.store(hide, Ordering::Relaxed);
        if !hide {
            taskbar::restore();
        } else if taskbar::hide() && !self.guardian {
            taskbar::start_guardian();
            self.guardian = true;
        }
    }

    /// En modo juego no se registran: si no, Windows se queda con las teclas y el juego no las recibe.
    fn apply_hotkeys(&mut self) {
        let ours = !self.shared.config.frees_shortcuts(self.cover.is_some());
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_TASKBAR);
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_SEARCH);
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_OVERVIEW);
            self.shared.overview_taken = ours
                && self.shared.config.overview_shortcut
                && RegisterHotKey(Some(self.hwnd), HOTKEY_OVERVIEW, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_err();
            if self.shared.config.hide_taskbar {
                let _ = RegisterHotKey(Some(self.hwnd), HOTKEY_TASKBAR, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, 'B' as u32);
            }
            self.shared.hotkey_taken = ours
                && self.shared.config.search_shortcut
                && RegisterHotKey(Some(self.hwnd), HOTKEY_SEARCH, MOD_CONTROL | MOD_NOREPEAT, VK_SPACE.0 as u32).is_err();
        }
    }

    fn place(&mut self) {
        let (area, dpi) = shell::place(self.hwnd, &self.shared.config);
        self.areas = shell::areas();
        self.dock.place(area, dpi, &self.shared);
        if let Some(n) = &mut self.notch {
            (n.area, n.scale) = (shell::screen(), dpi);
            self.dirty_notch = true;
        }
    }

    fn restyle(&mut self) {
        let style = shell::read_style();
        let c = &self.shared.config;
        let tint = self.shared.track.as_ref().and_then(|t| t.cover.as_ref()).map(|v| Color(v.color.0, v.color.1, v.color.2, 1.0));
        let dark = match c.theme {
            Theme::Auto => style.dark,
            Theme::Light => false,
            Theme::Dark | Theme::Music => true,
        };
        self.shared.animate = style.animate;
        self.shared.glass_off = if cfg!(feature = "wine") {
            None
        } else if !self.shared.engine.as_ref().is_some_and(|e| e.works()) {
            Some("Este Windows no puede mostrarlo")
        } else if !style.transparent {
            Some("Windows tiene apagados los efectos de transparencia")
        } else {
            None
        };
        let glass = if self.shared.glass_off.is_some() { config::Glass::Off } else { c.glass };
        self.shared.look = Look::new(dark, style.accent, c.opacity, tint.filter(|_| c.theme == Theme::Music), c.tone, glass, c.skin.palette());
        self.shared.look_for_settings = Look::new(dark, style.accent, 1.0, None, config::Tone::Plain, config::Glass::Off, c.skin.palette());
        self.shared.look_for_music = Look::new(true, style.accent, if glass == config::Glass::Off { 1.0 } else { c.opacity }, tint, c.tone, glass, c.skin.palette());
        for look in [&mut self.shared.look, &mut self.shared.look_for_music, &mut self.shared.look_for_settings] {
            look.plain = c.skin == Skin::Crystal;
        }
        let dark = self.shared.look.dark;
        self.dock.dirty = true;
        self.dirty_panel = self.panel.is_some();
        self.dirty_notch = self.notch.is_some();
        self.glass_seen = (style.transparent, self.shared.engine.as_ref().is_some_and(|e| e.works()));
        if let Some(s) = &self.settings {
            self.dirty_settings = true;
            let on = BOOL::from(dark);
            let _ = unsafe { DwmSetWindowAttribute(s.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as *const _, 4) };
        }
    }

    fn media_changed(&mut self) {
        let new = self.media.track();
        let cover = |t: &Option<Track>| t.as_ref().and_then(|t| t.cover.as_ref()).map(|c| c.id);
        let recolor = cover(&new) != cover(&self.shared.track);
        let had = self.shared.track.is_some();
        match (&mut self.shared.aura, new.as_ref().and_then(|t| t.cover.as_ref())) {
            (Some(a), Some(c)) => {
                a.change(c.id, &c.picture);
                // En pausa nada avanza: el color cambia de golpe.
                if !new.as_ref().is_some_and(|t| t.playing) || !self.shared.animate {
                    a.settle();
                }
            }
            (aura, Some(c)) => *aura = Some(Aura::new(c.id, &c.picture)),
            (aura, None) if new.is_some() => *aura = None,
            _ => {}
        }
        self.shared.track = new;
        // Al terminar la música, el dock encoge con la última canción ya fuera.
        self.dock.set_music(&self.shared);
        if recolor || had != self.shared.track.is_some() {
            self.restyle();
        }
        let wanted = self.shared.track.is_some() && self.shared.config.music_place() == MusicPlace::Notch;
        if wanted && self.notch.is_none() && let Ok(hwnd) = create_layered(CLASS_PANEL, true) {
            let (_, dpi) = (0, self.dpi());
            match Notch::new(hwnd, shell::screen(), dpi) {
                Ok(n) => self.notch = Some(n),
                Err(_) => drop(unsafe { DestroyWindow(hwnd) }),
            }
            self.show_windows();
        }
        if let Some(n) = &mut self.notch {
            n.shown.target = if wanted { 1.0 } else { 0.0 };
            self.dirty_notch = true;
        }
    }

    fn dpi(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn show_windows(&mut self) {
        if self.cover.is_some() {
            // Con un juego delante no queda ni la ventana del vidrio: así Windows puede pintarlo directo.
            self.dock.glass().clear();
            self.close_peek();
            self.close_overview();
            self.close_panel();
            self.leaving = None;
            self.toast = None;
            if let Some(n) = &mut self.notch {
                n.glass.clear();
            }
        }
        let show = if self.cover.is_some() { SW_HIDE } else { SW_SHOWNOACTIVATE };
        for h in [Some(self.hwnd), self.notch.as_ref().map(|n| n.hwnd)].into_iter().flatten() {
            let _ = unsafe { ShowWindow(h, show) };
        }
        self.dock.dirty = true;
        self.dirty_notch = self.notch.is_some();
        if self.cover.is_none() {
            self.show_downloads();
        }
    }

    /// Solo hay temporizadores mientras algo visible los necesita.
    fn arm_timers(&mut self) {
        if !self.picture_timer && self.cover.is_none() && let Some(ms) = self.dock.frame_time(&self.shared.config) {
            self.picture_timer = true;
            unsafe { SetTimer(Some(self.hwnd), TIMER_PICTURE, ms.max(16), None) };
        }
        let second = self.shared.config.seconds && self.shared.config.clock && self.cover.is_none() && self.dock.shown.target > 0.0;
        if second != self.second_timer {
            self.second_timer = second;
            unsafe {
                if second {
                    SetTimer(Some(self.hwnd), TIMER_SECOND, 1000, None);
                    self.dock.refresh_clock(true);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_SECOND);
                }
            }
        }
        let c = &self.shared.config;
        let playing = self.shared.track.as_ref().is_some_and(|t| t.playing) && c.music_place() != MusicPlace::Hidden && self.cover.is_none() && self.dock.shown.target + self.notch.is_some() as u8 as f32 > 0.0;
        let every = match (playing, (c.music_waves || c.music_aura) && self.shared.animate) {
            (false, _) => 0,
            (true, true) => 66,
            (true, false) => 1000,
        };
        if every != self.music_timer {
            self.music_timer = every;
            unsafe {
                if every == 0 {
                    let _ = KillTimer(Some(self.hwnd), TIMER_MUSIC);
                } else {
                    SetTimer(Some(self.hwnd), TIMER_MUSIC, every, None);
                }
            }
        }
    }

    fn music_tick(&mut self) {
        let peak = self.shared.audio.peak();
        let t = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as f32 / 1000.0 % 1000.0;
        let mut change = 0f32;
        for (i, level) in self.shared.levels.iter_mut().enumerate() {
            // Un solo nivel para todo el sonido: cada barra lo sigue a su ritmo.
            let own = 0.55 + 0.45 * (t * (5.0 + i as f32 * 1.7) + i as f32 * 2.1).sin();
            let goal = (peak.sqrt() * own * 1.2).clamp(0.12, 1.0);
            let step = (goal - *level) * 0.55;
            *level += step;
            change = change.max(step.abs());
        }
        // En el dock sin cuadros el fondo vivo no se pinta: no hace falta moverlo.
        let seen = self.shared.config.tiles || self.notch.is_some() || self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Player));
        let live = seen && self.shared.config.music_aura && self.shared.animate;
        if let Some(a) = self.shared.aura.as_mut().filter(|_| live) {
            a.advance(0.066);
        }
        // En silencio y sin fondo vivo solo avanza el progreso: basta un dibujo por segundo.
        if !live && change < 0.02 && self.music_drawn.elapsed() < Duration::from_millis(950) {
            return;
        }
        self.music_drawn = Instant::now();
        self.dirty_panel |= self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Player));
        if self.notch.is_some() {
            self.dirty_notch = true;
        } else {
            self.dock.touch(Part::Music);
        }
    }

    fn wheel(&mut self, v: f32) {
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let Some(part) = self.dock.hit(&self.shared, (at.x - r.left, at.y - r.top)) else { return };
        let percent = |v: f32| format!("{}%", (v * 100.0).round());
        if let Part::App(i) = part {
            // Sobre una app, su propio volumen; si no suena, no pasa nada.
            let Some((program, name)) = self.dock.program(i) else { return };
            if let Some(s) = self.shared.audio.sessions().iter_mut().find(|s| crate::pins::same(&s.key, &program)) {
                s.set(s.volume + v * 0.04);
                self.dock.note(part, format!("{name}  {}", percent(s.volume)));
            }
            return;
        }
        let audio = &mut self.shared.audio;
        audio.set(audio.volume + v * 0.02);
        let text = format!("Volumen {}", percent(audio.volume));
        self.dock.note(part, text);
        self.dirty_panel = self.panel.is_some();
    }

    fn open_part(&mut self, part: Part) -> Result<()> {
        self.close_peek();
        self.close_overview();
        let again = self.panel_part == Some(part) && self.panel.is_some();
        if again {
            self.close_panel();
            return Ok(());
        }
        // La ventana anterior se cierra al salir de aquí, con la nueva ya delante: si no, el foco pasaría un instante por otra
        // app y la nueva se daría por abandonada.
        let _old = self.panel.take();
        self.panel_closed();
        let keys: &[VIRTUAL_KEY] = match part {
            Part::Start if !self.shared.config.start_own => &[VK_LWIN],
            Part::Control if !self.shared.config.control_own => &[VK_LWIN, VK_A],
            Part::Desktop => &[VK_LWIN, VK_D],
            _ => &[],
        };
        if !keys.is_empty() {
            shell::press(keys);
            return Ok(());
        }
        let kind = match part {
            Part::Search => {
                self.load_installed();
                self.shared.quick.dark = shell::read_style().dark;
                self.shared.quick.microphone = self.shared.audio.microphone_on();
                quick::refresh_radios(None);
                self.searcher = Some((files::searcher(), String::new()));
                let doings = quick::doings(&self.shared.quick);
                Kind::Search { query: String::new(), picked: 0, tab: Tab::All, apps: self.installed.clone(), pinned: self.dock.pinned(), files: vec![], doings }
            }
            Part::Weather if self.shared.config.city.is_none() => {
                self.open_settings()?;
                if let Some(s) = &mut self.settings {
                    s.show(Page::Widgets);
                }
                return Ok(());
            }
            Part::Start => {
                self.load_installed();
                Kind::Launch(Box::new(start::Start::new(self.start.clone(), self.installed.clone(), &self.shared.config)))
            }
            Part::Timer => Kind::Timer { minutes: 10.0 },
            Part::Weather => Kind::Weather,
            Part::Clock => Kind::Calendar { shift: 0 },
            Part::Volume => Kind::Volume { sessions: self.shared.audio.sessions(), outputs: self.shared.audio.outputs() },
            Part::Control => {
                self.shared.quick.dark = shell::read_style().dark;
                self.shared.quick.microphone = self.shared.audio.microphone_on();
                quick::refresh_radios(None);
                if self.shared.config.brightness {
                    brightness::read();
                }
                Kind::Quick
            }
            Part::Tray => {
                tray::forget_dead();
                Kind::Tray
            }
            Part::Claude => Kind::Claude,
            _ => return Ok(()),
        };
        self.show_panel(kind, part)
    }

    /// Abre la ventana de un panel, en su sitio.
    fn show_panel(&mut self, kind: Kind, part: Part) -> Result<()> {
        let searching = matches!(kind, Kind::Search { .. });
        if !searching {
            self.dock.shown.target = 1.0;
        }
        let (mut from, mut anchor) = (self.dock.edge(), self.dock.anchor(&self.shared, part));
        let room = self.dock.room();
        let loose = matches!(kind, Kind::Quick | Kind::Share | Kind::Power { .. } | Kind::Player) || (part == Part::Timer && self.shared.timer.is_none());
        let place = self.shared.config.control_place;
        if loose && place != ControlPlace::Button {
            // Fuera de la pantalla a propósito: el panel se arrima al borde. La esquina es siempre una de las que tocan la barra.
            let x = if from == Edge::Left && place == ControlPlace::Corner { room.left } else { room.right };
            (from, anchor) = if place == ControlPlace::Top || from == Edge::Top { (Edge::Top, (x, room.top - 4)) } else { (Edge::Bottom, (x, room.bottom + 4)) };
        }
        // El buscador va en el centro de la pantalla; lo demás, junto a su pieza del dock o en su esquina.
        let (anchor, from, scale) = if searching {
            let s = shell::screen();
            (((s.left + s.right) / 2, s.top + (s.bottom - s.top) * 3 / 10), Edge::Top, self.dpi())
        } else {
            (anchor, from, self.dock.panel_scale())
        };
        let front = apps::foreground();
        let own = [self.hwnd].into_iter().chain(self.panel.as_ref().map(|p| p.hwnd));
        if !own.into_iter().any(|h| h == front) && apps::class_name(front) != "BrisaPanel" {
            self.before = front;
        }
        let hwnd = create_layered(CLASS_PANEL, false)?;
        let panel = Panel::new(hwnd, kind, (from, anchor), area_of(room), scale, self.shared.animate)?;
        let _old = self.panel.replace(panel);
        (self.leaving, self.panel_part, self.shared.panel_open) = (None, Some(part), true);
        self.draw_panel(false, 0.0)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        self.dirty_panel = true;
        self.dock.dirty = true;
        if self.toast.is_some() {
            self.show_downloads();
        }
        Ok(())
    }

    /// Enseña el código para el teléfono; si aún no se comparte, empieza.
    fn open_share(&mut self) -> Result<()> {
        if self.server.is_none() {
            let start = || -> std::io::Result<(share::Server, Sharing)> {
                let ip = net::own_address()?;
                let folder = files::downloads_folder().ok_or(std::io::ErrorKind::NotFound)?;
                let server = share::Server::start(ip, folder, |e| deliver(Data::Share(e)))?;
                let code = qrcodegen::QrCode::encode_text(&server.url(), qrcodegen::QrCodeEcc::Medium).map_err(std::io::Error::other)?;
                Ok((server, Sharing { code, offers: vec![], visitor: None }))
            };
            match start() {
                Ok((server, view)) => {
                    // La clave no se anota: con ella cualquiera de la red podría entrar.
                    journal::note("Compartir: abierto");
                    (self.server, self.shared.share) = (Some(server), Some(view));
                }
                Err(e) => journal::note(&format!("Compartir: no se pudo abrir ({e})")),
            }
        }
        self.show_panel(Kind::Share, Part::Control)
    }

    fn end_share(&mut self) {
        if self.server.take().is_some() {
            journal::note("Compartir: cerrado");
        }
        self.shared.share = None;
        if self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Share)) {
            self.close_panel();
        }
        self.dirty_panel = self.panel.is_some();
    }

    fn set_timer(&mut self, does: TimerDoes) {
        let now = Instant::now();
        let timer = &mut self.shared.timer;
        match (does, &mut *timer) {
            (TimerDoes::Start(minutes), _) => *timer = Some(Timer::start(Duration::from_secs(minutes as u64 * 60), now)),
            (TimerDoes::Again, Some(t)) => *t = Timer::start(t.total, now),
            (TimerDoes::Toggle, Some(t)) => t.toggle(now),
            (TimerDoes::Add, Some(t)) => t.add(Duration::from_secs(60)),
            _ => *timer = None,
        }
        if matches!(does, TimerDoes::Start(_) | TimerDoes::Cancel) {
            self.close_panel();
        }
        self.dock.dirty = true;
        self.countdown();
        // El aviso de que terminó puede tener que irse.
        self.show_downloads();
    }

    /// Una vez por segundo mientras corre: mueve el anillo y avisa al llegar a cero.
    fn countdown(&mut self) {
        let now = Instant::now();
        let mut wait = None;
        if let Some(t) = &mut self.shared.timer
            && !t.rang
        {
            if t.done(now) {
                t.rang = true;
                self.dock.dirty = true;
                self.dock.shown.target = 1.0;
                shell::ring();
                self.show_downloads();
                self.hide_later();
            } else if !t.paused() {
                wait = Some(t.next(now));
            }
        }
        unsafe {
            match wait {
                Some(w) => drop(SetTimer(Some(self.hwnd), TIMER_COUNTDOWN, w.as_millis() as u32, None)),
                None => drop(KillTimer(Some(self.hwnd), TIMER_COUNTDOWN)),
            }
        }
        self.dock.touch(Part::Timer);
        self.dirty_panel |= self.panel.as_ref().is_some_and(|p| matches!(p.kind, Kind::Timer { .. }));
    }

    fn list_outputs(&mut self) {
        if let Some(Panel { kind: Kind::Volume { outputs, sessions }, .. }) = &mut self.panel {
            (*outputs, *sessions) = (self.shared.audio.outputs(), self.shared.audio.sessions());
        }
    }

    fn close_panel(&mut self) {
        let Some(mut p) = self.panel.take() else { return };
        // Se desvanece sin quedarse con el teclado: vuelve a quien lo tenía. Si no hay a quién, se cierra de golpe.
        if self.shared.animate && self.cover.is_none() {
            let active = apps::foreground() == p.hwnd;
            let back = !self.before.is_invalid() && unsafe { IsWindowVisible(self.before) }.as_bool() && !unsafe { IsIconic(self.before) }.as_bool();
            if !active || (back && unsafe { SetForegroundWindow(self.before) }.as_bool()) {
                p.leave();
                self.leaving = Some(p);
            }
        }
        self.panel_closed();
        if self.toast.is_some() {
            self.show_downloads();
        }
    }

    fn panel_closed(&mut self) {
        self.shared.panel_open = false;
        self.searcher = None;
        self.dock.dirty = true;
        self.hide_later();
    }

    /// La lista de apps se lee al abrir el buscador, y otra vez si ya es vieja.
    /// Lo que se conoce va a su carpeta; lo demás se queda como en el dock.
    fn arrange_start(&mut self) {
        let Some(all) = &self.installed else { return };
        let pin = |a: &apps::Installed| crate::start::Pin { name: a.name.clone(), key: a.key.clone() };
        let list = crate::start::arrange(&all.iter().map(pin).collect::<Vec<_>>(), &self.dock.pinned().iter().map(pin).collect::<Vec<_>>());
        if let Err(e) = crate::start::save(&list) {
            journal::note(&format!("No se pudo guardar el inicio ({e})"));
        }
        self.start = Some(list);
    }

    fn load_installed(&mut self) {
        if self.installed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            return;
        }
        self.installed_at = Some(Instant::now());
        let pinned: Vec<String> = self.start.iter().flatten().flat_map(|i| i.apps()).map(|p| p.key.clone()).collect();
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let mut list = apps::installed();
            deliver(Data::Apps(list.clone()));
            // Los iconos de lo fijado, primero: es lo que se ve al abrir.
            list.sort_by_key(|a| !pinned.contains(&a.key));
            apps::read_icons(&list, || deliver(Data::Icons));
        });
    }

    fn fetch_weather(&mut self) {
        let c = &self.shared.config;
        let (true, Some(city)) = (c.weather, c.city.clone()) else { return };
        self.weather_tried = Some(Instant::now());
        let fahrenheit = c.fahrenheit;
        std::thread::spawn(move || {
            #[cfg(feature = "wine")]
            let found = {
                let _ = (&city, fahrenheit);
                Some(weather::sample())
            };
            #[cfg(not(feature = "wine"))]
            let found = net::text(weather::FORECAST_HOST, &weather::forecast_path(&city, fahrenheit)).and_then(|t| weather::parse_forecast(&t));
            deliver(Data::Weather(found));
        });
    }

    /// Una vez al día, y cada media hora mientras no haya respuesta.
    fn check_update(&mut self) {
        let recent = |t: Option<Instant>, minutes: u64| t.is_some_and(|t| t.elapsed() < Duration::from_secs(minutes * 60));
        if !self.shared.config.updates || recent(self.update_at, 24 * 60) || recent(self.update_tried, 30) {
            return;
        }
        self.update_tried = Some(Instant::now());
        std::thread::spawn(|| {
            #[cfg(feature = "wine")]
            let found = Some("version=99.0.0".to_string());
            #[cfg(not(feature = "wine"))]
            let found = net::text(crate::update::HOST, crate::update::PATH);
            deliver(Data::Newer(found.map(|t| crate::update::newer(&t, install::VERSION))));
        });
    }

    /// El aviso no vuelve a salir para esta versión; sigue en el menú y en los ajustes.
    fn skip_update(&mut self) -> Result<()> {
        let config = Config { skipped: self.shared.newer.clone(), ..self.shared.config.clone() };
        self.set_config(config)?;
        self.show_downloads();
        Ok(())
    }

    fn open_settings(&mut self) -> Result<()> {
        if self.settings.is_none() {
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let instance = unsafe { GetModuleHandleW(None)? };
            let title = w!("Ajustes de Brisa");
            let hwnd = unsafe { CreateWindowExW(WS_EX_APPWINDOW, CLASS_SETTINGS, title, style, 0, 0, 100, 100, None, None, Some(instance.into()), None)? };
            let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
            size_settings(hwnd, scale, true);
            self.settings = Some(Settings::new(hwnd, scale)?);
            self.restyle();
        }
        if let Some(s) = &self.settings {
            unsafe {
                let _ = ShowWindow(s.hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(s.hwnd);
            }
        }
        self.dirty_settings = true;
        Ok(())
    }
}

fn dispatch(msg: &MSG) {
    let before = Instant::now();
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
    slow("mensaje", before);
}

/// Deja constancia si algo tuvo el dock parado más de un segundo y medio. Un menú o un diálogo abiertos no cuentan: ahí se
/// espera al usuario.
fn slow(what: &str, since: Instant) {
    if !what.is_empty() && since.elapsed() > Duration::from_millis(1500) {
        journal::note(&format!("Lento: {what}, {} ms", since.elapsed().as_millis()));
    }
}

fn size_settings(hwnd: HWND, scale: f32, center: bool) {
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: (settings::WIDTH * scale).round() as i32, bottom: (settings::HEIGHT * scale).round() as i32 };
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WS_EX_APPWINDOW, (96.0 * scale) as u32);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = shell::screen();
        let (x, y) = ((screen.left + screen.right - w) / 2, (screen.top + screen.bottom - h) * 2 / 5);
        let flags = if center { SWP_NOZORDER } else { SWP_NOZORDER | SWP_NOMOVE };
        let _ = SetWindowPos(hwnd, None, x, y, w, h, flags);
    }
}

/// Un fotograma por refresco de pantalla (60, 144 Hz…). En pantallas de 240 Hz, uno de cada tres: 80 por segundo ya
/// se ven fluidos y cuestan un tercio.
fn wait_for_refresh(started: Instant) {
    const SHORTEST: Duration = Duration::from_millis(10);
    for _ in 0..4 {
        let before = Instant::now();
        let synced = unsafe { DwmFlush() }.is_ok();
        // Sin composición (escritorio remoto, pantalla apagada) DwmFlush vuelve al instante.
        if !synced || (before.elapsed() < Duration::from_micros(200) && started.elapsed() < SHORTEST) {
            std::thread::sleep(Duration::from_millis(8));
            return;
        }
        if started.elapsed() >= SHORTEST {
            return;
        }
    }
}

fn area_of(r: RECT) -> crate::layout::Area {
    (r.left, r.top, r.right, r.bottom)
}

/// Se abre pegado a la barra, a la altura del ratón.
fn show_menu(hwnd: HWND, items: &[Option<(Choice, String)>], edge: Edge, room: RECT) -> Option<Choice> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, item) in items.iter().enumerate() {
            let _ = match item {
                Some((_, text)) => AppendMenuW(menu, MF_STRING, i + 1, &HSTRING::from(text)),
                None => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            };
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let (align, x, y) = match edge {
            Edge::Bottom => (TPM_BOTTOMALIGN | TPM_CENTERALIGN, at.x, room.bottom - 6),
            Edge::Top => (TPM_TOPALIGN | TPM_CENTERALIGN, at.x, room.top + 6),
            Edge::Left => (TPM_LEFTALIGN | TPM_VCENTERALIGN, room.left + 6, at.y),
            Edge::Right => (TPM_RIGHTALIGN | TPM_VCENTERALIGN, room.right - 6, at.y),
        };
        // Sin esto el menú no se cierra al hacer clic fuera.
        let before = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | align, x, y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        // La app en la que estabas recupera el foco.
        if GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(before);
        }
        items.get((picked.0 as usize).checked_sub(1)?)?.as_ref().map(|(c, _)| *c)
    }
}
