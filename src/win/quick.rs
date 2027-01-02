//! Los botones de los ajustes rápidos: qué muestran y qué hacen. Solo API públicas de Windows.

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetSuspendState, SetThreadExecutionState};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RegSetKeyValueW};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::{Result, w};

use super::ui::Icon;
use super::{Data, deliver};
use crate::config::Quick;

/// Cómo está cada interruptor. `None`: este equipo no lo tiene, o aún no se sabe.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub microphone: Option<bool>,
    pub dark: bool,
    pub awake: bool,
    pub game: bool,
}

impl State {
    /// `Some(_)` solo en los que se encienden y apagan.
    pub fn of(&self, q: Quick) -> Option<bool> {
        match q {
            Quick::Wifi => self.wifi,
            Quick::Bluetooth => self.bluetooth,
            Quick::Microphone => self.microphone,
            Quick::Dark => Some(self.dark),
            Quick::Awake => Some(self.awake),
            Quick::Game => Some(self.game),
            _ => None,
        }
    }

    pub fn missing(&self, q: Quick) -> bool {
        matches!(q, Quick::Wifi | Quick::Bluetooth | Quick::Microphone) && self.of(q).is_none()
    }
}

/// Icono, nombre corto para el botón y nombre completo para los ajustes.
pub fn face(q: Quick, on: bool) -> (Icon, &'static str, &'static str) {
    match q {
        Quick::Wifi => (Icon::Wifi, "Wi-Fi", "Wi-Fi"),
        Quick::Bluetooth => (Icon::Bluetooth, "Bluetooth", "Bluetooth"),
        Quick::Microphone => (Icon::Microphone(on), "Micrófono", "Micrófono"),
        Quick::Dark => (Icon::Moon, "Modo oscuro", "Modo oscuro de Windows"),
        Quick::Awake => (Icon::Cup, "No suspender", "No suspender la PC"),
        Quick::Snip => (Icon::Crop, "Recorte", "Recorte de pantalla"),
        Quick::Tasks => (Icon::Pulse, "Tareas", "Administrador de tareas"),
        Quick::Lock => (Icon::Lock, "Bloquear", "Bloquear la PC"),
        Quick::Settings => (Icon::Gear, "Configuración", "Configuración de Windows"),
        Quick::Windows => (Icon::Grid, "Windows", "Panel de Windows (Win + A)"),
        Quick::Overview => (Icon::Windows, "Ventanas", "Ver todas las ventanas"),
        Quick::Share => (Icon::Share, "Compartir", "Compartir con el teléfono"),
        Quick::Timer => (Icon::Clock, "Temporizador", "Temporizador"),
        Quick::Power => (Icon::Power, "Apagar", "Menú de apagado"),
        Quick::Game => (Icon::Gamepad, "Modo juego", "Modo juego"),
    }
}

/// Lo que se puede hacer desde el buscador.
#[derive(Clone, Copy, PartialEq)]
pub enum Does {
    Quick(Quick),
    Calendar,
    Downloads,
    Settings,
}

/// Las acciones del buscador, con el verbo según cómo está ahora cada cosa.
pub fn doings(state: &State) -> Vec<(Does, Icon, String)> {
    let switch = |q: Quick| {
        let on = state.of(q).unwrap_or(false);
        Some(match q {
            Quick::Wifi | Quick::Bluetooth | Quick::Microphone => format!("{} {}", if on { "Apagar" } else { "Encender" }, if q == Quick::Microphone { "el micrófono" } else { face(q, on).1 }),
            Quick::Dark => format!("{} el modo oscuro", if on { "Desactivar" } else { "Activar" }),
            Quick::Awake => (if on { "Permitir que la PC se suspenda" } else { "No suspender la PC" }).into(),
            Quick::Game => format!("{} el modo juego", if on { "Quitar" } else { "Activar" }),
            Quick::Snip => "Recortar la pantalla".into(),
            Quick::Tasks => "Abrir el Administrador de tareas".into(),
            Quick::Lock => "Bloquear la PC".into(),
            Quick::Settings => "Abrir la Configuración de Windows".into(),
            Quick::Overview => "Ver todas las ventanas".into(),
            Quick::Share => "Compartir con el teléfono".into(),
            Quick::Timer => "Poner un temporizador".into(),
            Quick::Power => "Apagar, reiniciar o suspender".into(),
            Quick::Windows => return None,
        })
    };
    let own = [(Does::Calendar, Icon::Grid, "Ver el calendario"), (Does::Downloads, Icon::Download, "Abrir la carpeta de descargas"), (Does::Settings, Icon::Sliders, "Ajustes de Brisa")];
    let quick = Quick::ALL.into_iter().filter(|q| !state.missing(*q)).filter_map(|q| Some((Does::Quick(q), face(q, true).0, switch(q)?)));
    quick.chain(own.into_iter().map(|(d, i, t)| (d, i, t.to_string()))).collect()
}

/// La página de Windows con todos los detalles: se abre con el botón derecho.
pub fn page(q: Quick) -> Option<&'static str> {
    Some(match q {
        Quick::Wifi => "ms-settings:network-wifi",
        Quick::Bluetooth => "ms-settings:bluetooth",
        Quick::Microphone => "ms-settings:sound",
        Quick::Dark => "ms-settings:colors",
        Quick::Awake => "ms-settings:powersleep",
        _ => return None,
    })
}

fn kind(q: Quick) -> Option<RadioKind> {
    match q {
        Quick::Wifi => Some(RadioKind::WiFi),
        Quick::Bluetooth => Some(RadioKind::Bluetooth),
        _ => None,
    }
}

fn radios() -> Result<Vec<Radio>> {
    Ok(Radio::GetRadiosAsync()?.join()?.into_iter().collect())
}

/// Lee Wi-Fi y Bluetooth en otro hilo; antes cambia uno, si se pide.
pub fn refresh_radios(change: Option<(Quick, bool)>) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let run = || -> Result<(Option<bool>, Option<bool>)> {
            let all = radios()?;
            let find = |k: RadioKind| all.iter().find(|r| r.Kind().is_ok_and(|found| found == k));
            if let Some((q, on)) = change
                && let Some(radio) = kind(q).and_then(find)
            {
                let _ = Radio::RequestAccessAsync()?.join()?;
                radio.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join()?;
            }
            let on = |k| find(k).and_then(|r| r.State().ok()).map(|s| s == RadioState::On);
            Ok((on(RadioKind::WiFi), on(RadioKind::Bluetooth)))
        };
        let sample = if cfg!(feature = "wine") { (Some(true), None) } else { (None, None) };
        let (wifi, bluetooth) = run().unwrap_or(sample);
        deliver(Data::Radios { wifi, bluetooth });
    });
}

/// El mismo interruptor que Configuración > Personalización > Colores.
pub fn set_dark(on: bool) {
    let light = !on as u32;
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
        let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&light as *const _ as *const _), 4) };
    }
    std::thread::spawn(|| {
        let what = w!("ImmersiveColorSet");
        // Todas las ventanas se enteran; una colgada no detiene a las demás.
        unsafe { SendMessageTimeoutW(HWND(HWND_BROADCAST.0), WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.0 as isize), SMTO_ABORTIFHUNG, 200, None) };
    });
}

/// Vale mientras Brisa siga abierta: Windows lo olvida al terminar el hilo que lo pidió.
pub fn set_awake(on: bool) {
    let flags = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(flags) };
}

pub fn lock() {
    let _ = unsafe { LockWorkStation() };
}

#[derive(Clone, Copy, PartialEq)]
pub enum PowerDoes {
    Lock,
    Sleep,
    Leave,
    Restart,
    Off,
}

/// Nada se fuerza: si una app tiene cambios sin guardar, Windows pregunta como siempre.
pub fn power(does: PowerDoes) {
    if cfg!(feature = "wine") {
        return super::journal::note("Apagado: solo una prueba");
    }
    use std::os::windows::process::CommandExt;
    let shutdown = |flags: &[&str]| {
        let program = std::env::var("SystemRoot").map_or("shutdown.exe".into(), |r| format!("{r}\\System32\\shutdown.exe"));
        if let Err(e) = std::process::Command::new(program).args(flags).creation_flags(0x0800_0000).spawn() {
            super::journal::note(&format!("Apagado: Windows no quiso ({e})"));
        }
    };
    match does {
        PowerDoes::Lock => lock(),
        // No vuelve hasta que la PC despierta.
        PowerDoes::Sleep => drop(std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) })),
        PowerDoes::Leave => shutdown(&["/l"]),
        PowerDoes::Restart => shutdown(&["/r", "/t", "0"]),
        PowerDoes::Off => shutdown(&["/s", "/hybrid", "/t", "0"]),
    }
}
