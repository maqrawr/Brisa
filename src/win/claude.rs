//! El uso del plan de Claude. Se lo pregunta a Claude Code, el programa oficial, con su orden `/usage`: no gasta uso del
//! plan. Brisa nunca lee ni guarda la sesión ni las claves; de `.claude.json` solo toma los porcentajes que Claude Code
//! deja allí.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::{Data, deliver, journal};
use crate::usage::{self, Usage};

#[derive(Clone, PartialEq, Debug)]
pub enum Reading {
    Loading,
    Known(Usage),
    /// Claude Code no está en este equipo.
    NoProgram,
    /// Está, pero no dice porcentajes: falta iniciar sesión, o la cuenta no tiene plan.
    NoSession,
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL: u32 = 0x4000;
const PATIENCE: Duration = Duration::from_secs(60);
static BUSY: AtomicBool = AtomicBool::new(false);

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

fn saved_file() -> Option<PathBuf> {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(home)?;
    Some(folder.join(".claude.json"))
}

/// Lo que Claude Code guardó la última vez que preguntó.
fn saved() -> Option<Usage> {
    usage::from_cache(&std::fs::read_to_string(saved_file()?).ok()?)
}

/// La instalación normal, la de `PATH`, o la que trae la app de escritorio.
fn program() -> Option<PathBuf> {
    let installed = home().map(|h| h.join(r".local\bin\claude.exe"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let in_path = std::env::split_paths(&path).flat_map(|p| [p.join("claude.exe"), p.join("claude.cmd")]);
    let npm = std::env::var_os("APPDATA").map(|a| Path::new(&a).join(r"npm\claude.cmd"));
    installed.into_iter().chain(in_path).chain(npm).find(|p| p.is_file()).or_else(bundled)
}

/// La que trae la app de escritorio, la más nueva. La carpeta cambia con cada versión: `claude-code\2.1.0\claude.exe`, a
/// veces con una carpeta más en medio.
fn bundled() -> Option<PathBuf> {
    let inside = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut roots: Vec<PathBuf> = std::env::var_os("APPDATA").map(|a| Path::new(&a).join(r"Claude\claude-code")).into_iter().collect();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        roots.extend(inside(&local.join("Claude-Data")).into_iter().map(|p| p.join("claude-code")));
        let ours = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Claude_"));
        roots.extend(inside(&local.join("Packages")).into_iter().filter(ours).map(|p| p.join(r"LocalCache\Roaming\Claude\claude-code")));
    }
    let versions: Vec<PathBuf> = roots.iter().flat_map(|r| inside(r)).collect();
    let nested = versions.iter().flat_map(|v| inside(v));
    let programs = versions.iter().cloned().chain(nested).map(|v| v.join("claude.exe")).filter(|p| p.is_file());
    programs.max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}

/// Pregunta en otro hilo. Lo último guardado llega primero, para no esperar.
pub fn ask() {
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        if let Some(u) = saved() {
            deliver(Data::Claude { reading: Reading::Known(u), done: false });
        }
        let reading = read();
        BUSY.store(false, Ordering::Relaxed);
        deliver(Data::Claude { reading, done: true });
    });
}

/// Si Claude Code guardó algo nuevo por su cuenta, mientras lo usas, se aprovecha.
pub fn look_again() {
    static SEEN: Mutex<Option<SystemTime>> = Mutex::new(None);
    let changed = saved_file().and_then(|f| f.metadata().ok()?.modified().ok());
    if changed.is_none() || std::mem::replace(&mut *SEEN.lock().unwrap(), changed) == changed {
        return;
    }
    std::thread::spawn(|| {
        if let Some(u) = saved() {
            deliver(Data::Claude { reading: Reading::Known(u), done: false });
        }
    });
}

fn read() -> Reading {
    if cfg!(feature = "wine") {
        let limit = |percent, hours: i64| usage::Limit { percent, resets: Some(usage::now() + hours * 3600 + 600) };
        return Reading::Known(Usage { session: Some(limit(42.0, 2)), week: Some(limit(78.0, 76)), others: vec![("Opus".into(), limit(12.0, 76))], read_at: usage::now() });
    }
    let before = saved();
    let Some(program) = program() else { return before.map_or(Reading::NoProgram, Reading::Known) };
    let printed = run(&program).unwrap_or_default();
    let fresh = saved().filter(|u| before.as_ref().is_none_or(|b| u.read_at > b.read_at));
    match fresh.or_else(|| usage::from_report(&printed, usage::now())).or(before) {
        Some(u) => Reading::Known(u),
        None => {
            journal::note(&format!("Claude Code respondió sin porcentajes ({} letras)", printed.len()));
            Reading::NoSession
        }
    }
}

fn run(program: &Path) -> Option<String> {
    let mut command = Command::new(program);
    command.args(["-p", "/usage", "--no-session-persistence", "--strict-mcp-config"]);
    // Un .cmd no acepta comillas entre sus argumentos.
    if program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        command.args(["--settings", r#"{"disableAllHooks":true}"#]);
    }
    if let Some(folder) = crate::config::folder() {
        command.current_dir(folder);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL);
    let mut child = command.spawn().inspect_err(|e| journal::note(&format!("No se pudo abrir Claude Code: {e}"))).ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = out.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > PATIENCE {
            journal::note("Claude Code tardó demasiado en decir el uso");
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    reader.join().ok()
}

/// Abre la terminal con el inicio de sesión del propio Claude Code. Al terminar se vuelve a preguntar el uso.
pub fn sign_in() {
    const NEW_CONSOLE: u32 = 0x10;
    std::thread::spawn(|| {
        let Some(program) = program() else { return };
        match Command::new(program).args(["auth", "login"]).creation_flags(NEW_CONSOLE).spawn() {
            Ok(mut child) => {
                let _ = child.wait();
                ask();
            }
            Err(e) => journal::note(&format!("No se pudo abrir Claude Code: {e}")),
        }
    });
}
