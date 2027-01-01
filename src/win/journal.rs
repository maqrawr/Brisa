//! Un registro corto en `%APPDATA%\Brisa\registro.txt`: cuándo se esconde el dock y por qué, y qué falló. No guarda lo que
//! se escribe, ni qué programas se usan.

use std::io::Write;

use windows::Win32::System::SystemInformation::GetLocalTime;

const LIMIT: u64 = 64 * 1024;

pub fn note(text: &str) {
    let Some(folder) = crate::config::folder() else { return };
    let path = folder.join("registro.txt");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT) {
        let _ = std::fs::rename(&path, folder.join("registro-anterior.txt"));
    }
    let t = unsafe { GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = write!(f, "{}-{:02}-{:02} {:02}:{:02}:{:02}  {text}\r\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}
