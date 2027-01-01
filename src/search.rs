//! Orden de los resultados del buscador.

/// Minúsculas y sin acentos.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Cuanto más alto, mejor. `None` si no coincide.
pub fn score(name: &str, query: &str) -> Option<i32> {
    let (name, query) = (fold(name), fold(query.trim()));
    if query.is_empty() {
        return None;
    }
    let short = -(name.chars().count() as i32).min(60);
    if name == query {
        return Some(1000);
    }
    if name.starts_with(&query) {
        return Some(800 + short);
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| w.starts_with(&query)) {
        return Some(600 + short);
    }
    // Iniciales: "vsc" encuentra Visual Studio Code.
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if query.chars().count() > 1 && initials.starts_with(&query) {
        return Some(500 + short);
    }
    if name.contains(&query) {
        return Some(300 + short);
    }
    let all = query.split_whitespace().all(|q| words.iter().any(|w| w.starts_with(q)));
    all.then_some(200 + short)
}

pub fn best<'a, T>(items: &'a [T], query: &str, name: impl Fn(&T) -> &str, limit: usize) -> Vec<&'a T> {
    let mut found: Vec<(i32, &T)> = items.iter().filter_map(|i| Some((score(name(i), query)?, i))).collect();
    found.sort_by_key(|(s, _)| -s);
    found.into_iter().take(limit).map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_expected_app_comes_first() {
        let apps = ["Visual Studio Installer", "Visual Studio Code", "Bloc de notas", "Configuración", "Code Writer", "Discord"];
        let first = |q: &str| best(&apps, q, |a| a, 3).first().map_or("", |a| **a);
        assert_eq!(first("vsc"), "Visual Studio Code");
        assert_eq!(first("code"), "Code Writer");
        assert_eq!(first("configuracion"), "Configuración");
        assert_eq!(first("notas"), "Bloc de notas");
        assert_eq!(first("visual code"), "Visual Studio Code");
        assert_eq!(first("zzz"), "");
        assert_eq!(first(" "), "");
    }
}
