//! Ajustes, en `%APPDATA%\Brisa\config.json`. Lo que falte en el archivo toma su valor por defecto.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Brisa"))
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Theme {
    Auto,
    Dark,
    Light,
    /// Los colores de la portada que suena.
    Music,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum MusicPlace {
    Dock,
    Notch,
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Engine {
    Google,
    Bing,
    DuckDuckGo,
}

impl Engine {
    pub fn url(self, query: &str) -> String {
        let base = match self {
            Self::Google => "https://www.google.com/search?q=",
            Self::Bing => "https://www.bing.com/search?q=",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
        };
        format!("{base}{}", url_encode(query))
    }
}

/// Los temas. `Classic` es el de siempre, con el panel de ajustes rápidos en cuadrícula; `Crystal`, el de módulos sueltos.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Skin {
    Classic,
    Crystal,
    Lavender,
    Coffee,
    Forest,
    Ocean,
    Sunset,
    Neon,
    Mist,
}

/// En qué lado de la pantalla va la barra.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    /// A un costado, con las piezas una debajo de otra.
    pub fn upright(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Shape {
    Floating,
    /// De un extremo a otro de la pantalla.
    Full,
    /// Lo mismo, en una sola línea.
    Slim,
}

/// Cuánto se transparenta el vidrio.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Glass {
    Off,
    Soft,
    Strong,
}

/// Los botones que puede tener el panel de ajustes rápidos.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Quick {
    Wifi,
    Bluetooth,
    Microphone,
    Dark,
    Awake,
    Snip,
    Tasks,
    Lock,
    Settings,
    Windows,
    /// La vista de todas las ventanas.
    Overview,
    Share,
    Timer,
    Power,
    /// El modo juego: suelta los atajos.
    Game,
}

/// El color que tiñe el vidrio.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Tone {
    Plain,
    Blue,
    Violet,
    Rose,
    Green,
    Amber,
}

impl Tone {
    pub const ALL: [Self; 6] = [Self::Plain, Self::Blue, Self::Violet, Self::Rose, Self::Green, Self::Amber];

    pub fn color(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Plain => None,
            Self::Blue => Some((0.12, 0.38, 0.95)),
            Self::Violet => Some((0.45, 0.2, 0.9)),
            Self::Rose => Some((0.88, 0.2, 0.5)),
            Self::Green => Some((0.05, 0.6, 0.4)),
            Self::Amber => Some((0.9, 0.5, 0.1)),
        }
    }
}

/// Dónde se abre el panel de control.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum ControlPlace {
    /// Encima de su botón.
    Button,
    /// En la esquina de abajo a la derecha.
    Corner,
    /// En la esquina de arriba a la derecha, como en el iPhone.
    Top,
}

impl Quick {
    pub const ALL: [Self; 15] =
        [Self::Wifi, Self::Bluetooth, Self::Microphone, Self::Dark, Self::Awake, Self::Snip, Self::Tasks, Self::Lock, Self::Settings, Self::Windows, Self::Overview, Self::Share, Self::Timer, Self::Power, Self::Game];
}

/// Las piezas del dock que se pueden cambiar de sitio.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Piece {
    Music,
    Tray,
    Claude,
    Weather,
    Volume,
    Control,
    Clock,
}

impl Piece {
    pub const ALL: [Self; 7] = [Self::Music, Self::Tray, Self::Claude, Self::Weather, Self::Volume, Self::Control, Self::Clock];
}

/// Cómo se ve el uso de Claude en el dock.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum ClaudeStyle {
    Hidden,
    Ring,
    Numbers,
}

/// Qué límite de Claude se muestra.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum ClaudeLimit {
    Session,
    Week,
    Both,
}

pub fn url_encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        out
    })
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    pub detail: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hide_taskbar: bool,
    pub reserve_space: bool,
    pub auto_hide: bool,
    pub search_shortcut: bool,
    /// Modo juego: los atajos de Brisa quedan libres hasta que se quite.
    pub game: bool,
    /// Lo mismo, solo, mientras algo ocupe la pantalla completa.
    pub game_auto: bool,

    pub skin: Skin,
    pub edge: Edge,
    pub shape: Shape,
    /// Claro, oscuro o música: para los temas sin colores propios.
    pub theme: Theme,
    /// 0.75 a 1.3
    pub size: f32,
    /// 0 a 1
    pub zoom: f32,
    /// 0.4 a 1
    pub opacity: f32,
    pub glass: Glass,
    pub tone: Tone,
    /// Un fondo gris detrás de cada pieza del dock.
    pub tiles: bool,

    pub start_picture: Option<PathBuf>,
    /// 40 a 200
    pub start_width: f32,
    pub start_only_hover: bool,
    /// El botón de inicio abre el lanzador de Brisa; si no, el menú de Windows.
    pub start_own: bool,
    /// Cuántas columnas tiene la ventana de inicio: 3 a 5.
    pub start_columns: u32,
    pub start_names: bool,
    /// Tu nombre y tu foto, abajo.
    pub start_user: bool,
    /// Se abre con la lista de todas las apps en vez de lo fijado.
    pub start_list: bool,

    pub search: bool,
    pub weather: bool,
    pub volume: bool,
    pub control: bool,
    /// El botón abre el panel de Brisa; si no, el de Windows.
    pub control_own: bool,
    pub control_place: ControlPlace,
    /// En cuadrícula, como antes; si no, en módulos sueltos.
    pub control_grid: bool,
    pub quick: Vec<Quick>,
    /// La flechita con los iconos de la bandeja.
    pub tray: bool,
    pub clock: bool,
    pub seconds: bool,
    /// De izquierda a derecha, con las que no se muestran incluidas.
    pub order: Vec<Piece>,
    /// Miniaturas al pasar por una app abierta.
    pub previews: bool,
    pub overview_shortcut: bool,
    pub downloads: bool,
    /// Preguntar una vez al día si hay una versión nueva.
    pub updates: bool,
    /// La versión de la que ya se dijo "Ahora no".
    pub skipped: Option<String>,
    /// El brillo de monitores externos. Apagado: consultarlo da problemas en algunos modelos.
    pub brightness: bool,
    pub engine: Engine,
    pub city: Option<City>,
    pub fahrenheit: bool,

    pub music: MusicPlace,
    pub music_waves: bool,
    /// Fondo vivo con los colores de la portada.
    pub music_aura: bool,

    pub claude: ClaudeStyle,
    pub claude_limit: ClaudeLimit,
    /// Cada cuántos minutos se pregunta a Claude Code.
    pub claude_minutes: u32,

    /// Con qué botones cuenta esta configuración: los que llegan en una versión nueva se añaden una vez.
    #[serde(default)]
    pub known: u32,
}

const KNOWN: u32 = 10;

impl Default for Config {
    fn default() -> Self {
        Self {
            hide_taskbar: false,
            reserve_space: true,
            auto_hide: false,
            search_shortcut: true,
            game: false,
            game_auto: true,
            skin: Skin::Classic,
            edge: Edge::Bottom,
            shape: Shape::Floating,
            theme: Theme::Auto,
            size: 1.0,
            zoom: 0.6,
            opacity: 0.94,
            glass: Glass::Soft,
            tone: Tone::Plain,
            tiles: false,
            start_picture: None,
            start_width: 120.0,
            start_only_hover: false,
            start_own: true,
            start_columns: 4,
            start_names: true,
            start_user: true,
            start_list: false,
            search: true,
            weather: true,
            volume: true,
            control: true,
            control_own: true,
            control_place: ControlPlace::Corner,
            control_grid: true,
            quick: Quick::ALL.into_iter().filter(|q| !matches!(q, Quick::Windows | Quick::Share)).collect(),
            tray: true,
            clock: true,
            seconds: false,
            order: Piece::ALL.to_vec(),
            previews: true,
            overview_shortcut: true,
            downloads: true,
            updates: true,
            skipped: None,
            brightness: false,
            engine: Engine::Google,
            city: None,
            fahrenheit: false,
            music: MusicPlace::Dock,
            music_waves: true,
            music_aura: true,
            claude: ClaudeStyle::Numbers,
            claude_limit: ClaudeLimit::Both,
            claude_minutes: 10,
            known: KNOWN,
        }
    }
}

impl Config {
    /// Cada tema trae su panel de control; después se puede cambiar.
    pub fn wear(&mut self, skin: Skin) {
        self.skin = skin;
        self.control_grid = skin != Skin::Crystal;
    }

    /// Si Brisa deja libres sus atajos: en los juegos, Ctrl + Espacio es agacharse y saltar.
    pub fn frees_shortcuts(&self, full_screen: bool) -> bool {
        self.game || (self.game_auto && full_screen)
    }

    /// Con la barra arriba no queda sitio para el notch: la música va dentro de ella.
    pub fn music_place(&self) -> MusicPlace {
        if self.edge == Edge::Top && self.music == MusicPlace::Notch { MusicPlace::Dock } else { self.music }
    }

    pub fn parse(text: &str) -> Self {
        let mut c: Self = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        c.size = c.size.clamp(0.75, 1.3);
        c.zoom = c.zoom.clamp(0.0, 1.0);
        c.opacity = c.opacity.clamp(0.4, 1.0);
        c.start_width = c.start_width.clamp(40.0, 200.0);
        c.start_columns = c.start_columns.clamp(3, 5);
        c.claude_minutes = c.claude_minutes.clamp(5, 120);
        // Cada botón nuevo se añade una sola vez: quien ya quitó uno no lo ve volver.
        if c.known < 9 {
            c.quick.extend([Quick::Timer, Quick::Power]);
        }
        if c.known < 10 {
            c.quick.push(Quick::Game);
        }
        c.known = KNOWN;
        let mut seen = Vec::new();
        c.quick.retain(|q| !seen.contains(q) && { seen.push(*q); true });
        // Todas, una sola vez: las que falten van al final.
        let order = std::mem::take(&mut c.order);
        for p in order.into_iter().chain(Piece::ALL) {
            if !c.order.contains(&p) {
                c.order.push(p);
            }
        }
        c
    }

    pub fn load() -> Self {
        folder().and_then(|f| std::fs::read_to_string(f.join("config.json")).ok()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        write("config.json", &serde_json::to_string_pretty(self).unwrap_or_default())
    }
}

/// Primero a un archivo temporal: un corte a mitad no deja el archivo vacío.
pub fn write(name: &str, text: &str) -> std::io::Result<()> {
    let folder = folder().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&folder)?;
    let tmp = folder.join(format!("{name}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, folder.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_broken_settings_fall_back() {
        assert_eq!(Config::parse("{}"), Config::default());
        assert_eq!(Config::parse("roto"), Config::default());
        assert_eq!(Config::parse(r#"{"opacity":0.4}"#).glass, Glass::Soft);
        assert!(!Config::parse(r#"{"clock":false,"desconocido":1}"#).clock);
        assert_eq!(Config::parse(r#"{"size":90}"#).size, 1.3);
        assert_eq!(Config::parse(r#"{"quick":["Lock","Dark","Lock"]}"#).quick, [Quick::Lock, Quick::Dark, Quick::Timer, Quick::Power, Quick::Game]);
        assert_eq!(Config::parse(r#"{"quick":["Lock"],"known":9}"#).quick, [Quick::Lock, Quick::Game]);
        assert_eq!(Config::parse(r#"{"quick":["Lock"],"known":10}"#).quick, [Quick::Lock]);
    }

    #[test]
    fn games_get_the_shortcuts() {
        let c = Config::parse(r#"{"known":9}"#);
        assert!(!c.frees_shortcuts(false) && c.frees_shortcuts(true));
        let manual = Config { game: true, game_auto: false, ..c.clone() };
        assert!(manual.frees_shortcuts(false) && manual.frees_shortcuts(true));
        assert!(!Config { game_auto: false, ..c }.frees_shortcuts(true));
    }

    #[test]
    fn every_piece_is_there_once() {
        let c = Config::parse(r#"{"order":["Clock","Music","Clock"]}"#);
        assert_eq!(c.order.len(), Piece::ALL.len());
        assert_eq!(c.order[..3], [Piece::Clock, Piece::Music, Piece::Tray]);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let c = Config { theme: Theme::Music, start_picture: Some("C:\\a.gif".into()), ..Default::default() };
        assert_eq!(Config::parse(&serde_json::to_string(&c).unwrap()), c);
    }

    #[test]
    fn an_older_version_gets_the_classic_theme_and_keeps_the_rest() {
        let c = Config::parse(r#"{"opacity":0.4,"music":"Notch","tiles":false,"known":9,"quick":["Lock"]}"#);
        assert_eq!((c.skin, c.edge, c.shape, c.control_grid), (Skin::Classic, Edge::Bottom, Shape::Floating, true));
        assert_eq!((c.opacity, c.music_place()), (0.4, MusicPlace::Notch));
        assert_eq!(Config { edge: Edge::Top, ..c }.music_place(), MusicPlace::Dock);
    }

    #[test]
    fn the_query_is_escaped() {
        assert_eq!(Engine::Google.url("año & 1+1"), "https://www.google.com/search?q=a%C3%B1o%20%26%201%2B1");
    }
}
