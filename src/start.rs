//! Lo que hay fijado en la ventana de inicio: apps sueltas y carpetas, y cómo se mueven. Se guarda en
//! `%APPDATA%\Brisa\inicio.json`.

use serde::{Deserialize, Serialize};

use crate::pins::same;
use crate::search::fold;

const FILE: &str = "inicio.json";

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    pub key: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Item {
    Folder { folder: String, apps: Vec<Pin> },
    App(Pin),
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Self::Folder { folder, .. } => folder,
            Self::App(p) => &p.name,
        }
    }

    pub fn apps(&self) -> &[Pin] {
        match self {
            Self::Folder { apps, .. } => apps,
            Self::App(p) => std::slice::from_ref(p),
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

pub fn load() -> Option<Vec<Item>> {
    let text = std::fs::read_to_string(crate::config::folder()?.join(FILE)).ok()?;
    let mut list = serde_json::from_str(&text).ok()?;
    tidy(&mut list);
    Some(list)
}

pub fn save(list: &[Item]) -> std::io::Result<()> {
    crate::config::write(FILE, &serde_json::to_string_pretty(list).unwrap_or_default())
}

/// Una carpeta vacía desaparece, y nada está dos veces.
fn tidy(list: &mut Vec<Item>) {
    let mut seen: Vec<String> = Vec::new();
    let mut fresh = |p: &Pin| {
        let key = p.key.to_lowercase();
        !seen.contains(&key) && { seen.push(key); true }
    };
    list.retain_mut(|i| match i {
        Item::App(p) => fresh(p),
        Item::Folder { apps, .. } => {
            apps.retain(&mut fresh);
            !apps.is_empty()
        }
    });
}

pub fn has(list: &[Item], key: &str) -> bool {
    list.iter().flat_map(Item::apps).any(|p| same(&p.key, key))
}

/// Quita una app de donde esté.
pub fn remove(list: &mut Vec<Item>, key: &str) {
    list.retain_mut(|i| match i {
        Item::App(p) => !same(&p.key, key),
        Item::Folder { apps, .. } => {
            apps.retain(|p| !same(&p.key, key));
            !apps.is_empty()
        }
    });
}

pub fn toggle(list: &mut Vec<Item>, pin: Pin) {
    if has(list, &pin.key) { remove(list, &pin.key) } else { list.push(Item::App(pin)) }
}

/// Mueve `from` al hueco `to`, contado como queda la lista sin él.
pub fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from < list.len() {
        let one = list.remove(from);
        list.insert(to.min(list.len()), one);
    }
}

/// Suelta `from` encima de `onto`: entra en la carpeta, o las dos hacen una nueva. Devuelve dónde quedó.
pub fn join(list: &mut Vec<Item>, from: usize, onto: usize) -> Option<usize> {
    if from == onto || from >= list.len() || onto >= list.len() || list[from].is_folder() {
        return None;
    }
    let Item::App(new) = list.remove(from) else { return None };
    let onto = if from < onto { onto - 1 } else { onto };
    match &mut list[onto] {
        Item::Folder { apps, .. } => apps.push(new),
        slot => {
            let Item::App(first) = slot.clone() else { return None };
            let folder = kind(&first.name).filter(|k| kind(&new.name) == Some(*k)).unwrap_or("Carpeta").into();
            *slot = Item::Folder { folder, apps: vec![first, new] };
        }
    }
    Some(onto)
}

/// Deshace una carpeta: sus apps quedan sueltas en su sitio.
pub fn dissolve(list: &mut Vec<Item>, at: usize) {
    if list.get(at).is_some_and(Item::is_folder)
        && let Item::Folder { apps, .. } = list.remove(at)
    {
        list.splice(at..at, apps.into_iter().map(Item::App));
    }
}

/// Saca de la carpeta `at` su app `i` y la deja suelta detrás.
pub fn take_out(list: &mut Vec<Item>, at: usize, i: usize) {
    let Some(Item::Folder { apps, .. }) = list.get_mut(at) else { return };
    if i >= apps.len() {
        return;
    }
    let one = Item::App(apps.remove(i));
    if apps.is_empty() { list[at] = one } else { list.insert(at + 1, one) }
}

const KINDS: [(&str, &[&str]); 6] = [
    ("Programas", &["blender", "obs studio", "davinci", "photoshop", "illustrator", "premiere", "after effects", "figma", "visual studio", "word", "excel", "powerpoint", "outlook", "onenote", "notion", "obsidian", "gimp", "inkscape", "audacity", "autocad", "unity hub", "android studio", "intellij", "pycharm", "canva", "zoom", "nvidia", "sublime text", "github desktop", "docker desktop", "postman", "krita", "libreoffice", "capcut"]),
    ("Navegadores", &["google chrome", "chrome", "microsoft edge", "edge", "firefox", "opera", "opera gx", "brave", "vivaldi", "helium", "zen", "arc", "tor browser"]),
    ("Juegos", &["steam", "epic games", "xbox", "ea app", "ubisoft connect", "battle.net", "gog galaxy", "riot client", "league of legends", "valorant", "minecraft", "roblox", "rocket league", "fortnite", "playnite", "rockstar games", "geforce now", "heroic"]),
    ("IA", &["claude", "chatgpt", "copilot", "microsoft copilot", "m365 copilot", "cursor", "windsurf", "perplexity", "lm studio", "ollama", "gemini", "codex", "antigravity"]),
    ("Multimedia", &["spotify", "vlc", "fotos", "photos", "netflix", "disney", "prime video", "apple music", "apple tv", "itunes", "reproductor multimedia", "media player", "youtube", "plex", "tidal", "deezer", "crunchyroll", "camara"]),
    ("Utilidades", &["calculadora", "calculator", "bloc de notas", "notepad", "reloj", "clock", "explorador de archivos", "file explorer", "recortes", "snipping tool", "paint", "terminal", "configuracion", "settings", "grabadora de sonidos", "microsoft store", "notas rapidas", "sticky notes"]),
];

/// De qué tipo es una app por su nombre.
pub fn kind(name: &str) -> Option<&'static str> {
    let name = fold(name);
    let is = |word: &str| name == word || (word.len() > 3 && name.strip_prefix(word).is_some_and(|rest| rest.starts_with([' ', ':', '(', '-'])));
    // Lo que solo acompaña a un programa no es el programa.
    if ["installer", "command prompt", "powershell", "safe mode", "modo seguro", "help", "ayuda", "readme", "sitio web", "website"].iter().any(|w| name.contains(w)) {
        return None;
    }
    KINDS.iter().find(|(_, words)| words.iter().any(|w| is(w))).map(|(k, _)| *k)
}

/// El primer inicio: lo conocido en carpetas y, sueltas, las ancladas al dock que no encajan en ninguna.
pub fn arrange(installed: &[Pin], docked: &[Pin]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for (title, words) in KINDS {
        let mut apps: Vec<(usize, Pin)> = Vec::new();
        for p in installed.iter().filter(|p| kind(&p.name) == Some(title)) {
            let name = fold(&p.name);
            // Primero lo que va antes en la lista: es lo que más se ve de la carpeta.
            let rank = words.iter().position(|w| name.starts_with(w)).unwrap_or(words.len());
            if !apps.iter().any(|(_, o)| fold(&o.name) == name) {
                apps.push((rank, p.clone()));
            }
        }
        apps.sort_by_key(|(rank, _)| *rank);
        let mut apps: Vec<Pin> = apps.into_iter().map(|(_, p)| p).collect();
        match apps.len() {
            0 => {}
            1 => out.push(Item::App(apps.remove(0))),
            _ => out.push(Item::Folder { folder: title.into(), apps }),
        }
    }
    // Las carpetas van primero.
    out.sort_by_key(|i| !i.is_folder());
    let known: Vec<String> = out.iter().flat_map(Item::apps).map(|p| fold(&p.name)).collect();
    out.extend(docked.iter().filter(|p| !known.contains(&fold(&p.name))).cloned().map(Item::App));
    tidy(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(name: &str) -> Pin {
        Pin { name: name.into(), key: name.into() }
    }

    fn names(list: &[Item]) -> Vec<String> {
        list.iter().map(|i| if i.is_folder() { format!("{}:{}", i.name(), i.apps().iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("+")) } else { i.name().into() }).collect()
    }

    #[test]
    fn the_first_arrangement_makes_sense() {
        let all = ["Steam", "Xbox", "Google Chrome", "Microsoft Edge", "Spotify", "Visual Studio Installer", "Calculadora", "Reloj", "Rara", "Archivos raros"].map(pin);
        let docked = [pin("Discord"), pin("Steam")];
        assert_eq!(names(&arrange(&all, &docked)), ["Navegadores:Google Chrome+Microsoft Edge", "Juegos:Steam+Xbox", "Utilidades:Calculadora+Reloj", "Spotify", "Discord"]);
        assert!(arrange(&[], &[]).is_empty());
        assert_eq!((kind("Edgar"), kind("Arcade"), kind("Claude"), kind("Blender 4.5"), kind("Steam Support Center")), (None, None, Some("IA"), Some("Programas"), Some("Juegos")));
    }

    #[test]
    fn apps_move_join_and_leave() {
        let mut l: Vec<Item> = ["Steam", "Discord", "Xbox"].map(|n| Item::App(pin(n))).into();
        shift(&mut l, 0, 1);
        assert_eq!(names(&l), ["Discord", "Steam", "Xbox"]);
        assert_eq!(join(&mut l, 2, 1), Some(1));
        assert_eq!(names(&l), ["Discord", "Juegos:Steam+Xbox"]);
        assert_eq!(join(&mut l, 1, 0), None);
        assert_eq!(join(&mut l, 0, 1), Some(0));
        assert_eq!(names(&l), ["Juegos:Steam+Xbox+Discord"]);
        assert!(has(&l, "XBOX"));
        toggle(&mut l, pin("Xbox"));
        toggle(&mut l, pin("Paint"));
        for n in ["Steam", "Discord"] {
            remove(&mut l, n);
        }
        assert_eq!(names(&l), ["Paint"]);
        l.push(Item::Folder { folder: "F".into(), apps: vec![pin("a"), pin("b"), pin("c")] });
        take_out(&mut l, 1, 1);
        assert_eq!(names(&l), ["Paint", "F:a+c", "b"]);
        dissolve(&mut l, 1);
        assert_eq!(names(&l), ["Paint", "a", "c", "b"]);
    }

    #[test]
    fn it_survives_a_round_trip() {
        let l = vec![Item::Folder { folder: "IA".into(), apps: vec![pin("Claude"), pin("Cursor")] }, Item::App(pin("Discord"))];
        assert_eq!(serde_json::from_str::<Vec<Item>>(&serde_json::to_string(&l).unwrap()).unwrap(), l);
    }
}
