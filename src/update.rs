//! Saber si hay una versión más nueva. Solo avisa: descargarla y abrirla es cosa del usuario.

pub const HOST: &str = "raw.githubusercontent.com";
pub const PATH: &str = "/maqrawr/Brisa/main/version.txt";
pub const DOWNLOAD: &str = "https://github.com/maqrawr/Brisa/raw/main/Brisa-Instalador.exe";

type Version = (u32, u32, u32);

fn read(text: &str) -> Option<Version> {
    let mut parts = text.trim().split('.').map(|p| p.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// La versión publicada, si es posterior a `mine`. Lo que no sean tres números no cuenta.
pub fn newer(text: &str, mine: &str) -> Option<String> {
    let published = read(text.lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("version="))?)?;
    (published > read(mine)?).then(|| format!("{}.{}.{}", published.0, published.1, published.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_later_version_counts() {
        assert_eq!(newer("version=0.12.0\n", "0.11.1").as_deref(), Some("0.12.0"));
        assert_eq!(newer("\u{feff}version=0.11.10\r\nnota=x", "0.11.9").as_deref(), Some("0.11.10"));
        assert_eq!(newer("version=0.11.1", "0.11.1"), None);
        assert_eq!(newer("version=0.9.9", "0.11.1"), None);
    }

    #[test]
    fn strange_answers_are_ignored() {
        for text in ["", "404: Not Found", "version=", "version=1.2", "version=1.2.3.4", "version=9.9.x", "version=-1.0.0", "<html>version=9.9.9"] {
            assert_eq!(newer(text, "0.11.1"), None, "{text}");
        }
    }

    /// Publicar sin cambiar version.txt dejaría a todos sin el aviso.
    #[test]
    fn the_published_version_is_this_one() {
        assert!(include_str!("../version.txt").lines().any(|l| l == concat!("version=", env!("CARGO_PKG_VERSION"))));
    }
}
