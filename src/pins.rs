//! Apps ancladas: una por línea en `%APPDATA%\Brisa\pins.txt`.

pub fn parse(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(|l| l.trim_start_matches('\u{feff}').trim()).filter(|l| !l.is_empty()) {
        if !out.iter().any(|o| same(o, line)) {
            out.push(line.to_string());
        }
    }
    out
}

/// Windows no distingue mayúsculas en las rutas.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `(X, app.exe)` para `X\\app-1.2.3\\app.exe`: Discord, Slack y otras guardan cada versión en su carpeta.
fn versioned(key: &str) -> Option<(&str, &str)> {
    let (folder, file) = key.rsplit_once('\\')?;
    let (root, version) = folder.rsplit_once('\\')?;
    let version = version.get(..4).filter(|p| p.eq_ignore_ascii_case("app-")).map(|_| &version[4..])?;
    version.starts_with(|c: char| c.is_ascii_digit()).then_some((root, file))
}

/// La misma app, aunque su acceso directo apunte al lanzador (`X\\Update.exe`) o a otra versión.
pub fn same_app(a: &str, b: &str) -> bool {
    let in_folder = |launcher: &str, root: &str| launcher.rsplit_once('\\').is_some_and(|(folder, _)| same(folder, root));
    same(a, b)
        || match (versioned(a), versioned(b)) {
            (Some(a), Some(b)) => same(a.0, b.0) && same(a.1, b.1),
            (Some((root, _)), None) => in_folder(b, root),
            (None, Some((root, _))) => in_folder(a, root),
            (None, None) => false,
        }
}

fn newest(folders: impl Iterator<Item = String>) -> Option<String> {
    let version = |f: &str| -> Vec<u32> { f.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect() };
    folders.filter(|f| f.to_lowercase().starts_with("app-")).max_by_key(|f| version(f))
}

/// La versión instalada más nueva de una app así: el lanzador no la abre por sí solo, y la carpeta cambia al actualizarse.
pub fn resolve(key: &str) -> String {
    let found = || {
        let (root, file) = match versioned(key) {
            Some((root, file)) => (root, file.to_string()),
            None => {
                let (root, file) = key.rsplit_once('\\')?;
                same(file, "Update.exe").then_some(())?;
                (root, format!("{}.exe", root.rsplit_once('\\')?.1))
            }
        };
        let folders = std::fs::read_dir(root).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        let folder = newest(folders.filter(|f| std::path::Path::new(&format!("{root}\\{f}\\{file}")).is_file()))?;
        Some(format!("{root}\\{folder}\\{file}"))
    };
    found().unwrap_or_else(|| key.to_string())
}

/// `None` si todavía no existe (primer arranque).
pub fn load() -> Option<Vec<String>> {
    Some(parse(&std::fs::read_to_string(crate::config::folder()?.join("pins.txt")).ok()?))
}

pub fn save(pins: &[String]) -> std::io::Result<()> {
    crate::config::write("pins.txt", &pins.join("\r\n"))
}

/// El orden que el usuario dio a todas las apps del dock, ancladas o no.
pub fn load_order() -> Vec<String> {
    let text = crate::config::folder().and_then(|f| std::fs::read_to_string(f.join("orden.txt")).ok());
    text.map(|t| parse(&t)).unwrap_or_default()
}

pub fn save_order(keys: &[String]) -> std::io::Result<()> {
    crate::config::write("orden.txt", &keys.join("\r\n"))
}

/// Dónde entra una app nueva: detrás de la que la precede en el orden guardado, o al final si no estaba.
pub fn place(order: &[String], now: &[&str], key: &str) -> usize {
    let rank = |k: &str| order.iter().position(|o| same_app(o, k));
    let Some(own) = rank(key) else { return now.len() };
    now.iter().rposition(|k| rank(k).is_some_and(|r| r < own)).map_or(0, |i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_launchers_are_one_app() {
        let app = r"C:\L\Discord\app-1.0.9\Discord.exe";
        assert!(same_app(app, r"c:\l\discord\Update.exe"));
        assert!(same_app(r"C:\L\Discord\Update.exe", app));
        assert!(same_app(app, r"C:\L\Discord\app-1.0.10\Discord.exe"));
        assert!(!same_app(app, r"C:\L\Slack\Update.exe"));
        assert!(!same_app(r"C:\L\x\a.exe", r"C:\L\x\b.exe"));
        assert!(!same_app(r"C:\L\X\app-data\X.exe", r"C:\L\X\b.exe"));
        let folders = ["app-1.0.9", "packages", "app-1.0.10"].map(String::from);
        assert_eq!(newest(folders.into_iter()).as_deref(), Some("app-1.0.10"));
    }

    #[test]
    fn a_known_app_returns_to_its_place() {
        let order = ["a", "b", "c", "d"].map(String::from);
        assert_eq!(place(&order, &["a", "d"], "c"), 1);
        assert_eq!(place(&order, &["b", "x"], "a"), 0);
        assert_eq!(place(&order, &["a", "x"], "z"), 2);
        assert_eq!(place(&[], &["a"], "b"), 1);
    }

    #[test]
    fn blank_lines_and_repeats_are_dropped() {
        assert_eq!(parse("\u{feff}C:\\A.exe\r\n\r\n c:\\a.EXE \r\nC:\\B.exe"), ["C:\\A.exe", "C:\\B.exe"]);
    }
}
