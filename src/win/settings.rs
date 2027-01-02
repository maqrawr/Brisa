//! La ventana de ajustes. Cada cambio se aplica al momento.

use std::cell::Cell;

use windows::Win32::Foundation::HWND;
use windows::core::Result;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::draw::{Align, Canvas, Color, Font, Present, grow, rect};
use super::ui::{Icon, Input, Look, Ui, WHITE, draw_icon, mix};
use super::claude::Reading;
use super::{Action, Shared, install, pictures, quick};
use crate::config::{City, ClaudeLimit, ClaudeStyle, ControlPlace, Edge, Engine, Glass, MusicPlace, Piece, Quick, Shape, Skin, Theme, Tone};
use crate::usage;

pub const WIDTH: f32 = 840.0;
pub const HEIGHT: f32 = 672.0;
const SIDE: f32 = 206.0;

/// El logo sin fondo, y con fondo para "Acerca de".
const LOGO: &[u8] = include_bytes!("../../assets/logo.png");
/// Las bibliotecas que usa Brisa piden que su licencia acompañe al programa.
const LICENSES: &str = include_str!("../../LICENCIAS-DE-TERCEROS.txt");
const BADGE: &[u8] = include_bytes!("../../assets/icono.png");

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    General,
    Themes,
    Look,
    Start,
    Widgets,
    Order,
    Quick,
    Claude,
    Music,
    About,
}

pub struct Settings {
    pub hwnd: HWND,
    canvas: Canvas,
    pub scale: f32,
    held: Cell<u32>,
    pointer: Option<(f32, f32)>,
    page: Page,
    pub city: String,
    typing: bool,
    /// `None`: no se ha buscado.
    pub cities: Option<Vec<City>>,
    pub searching: bool,
    pub starts: bool,
}

impl Settings {
    pub fn new(hwnd: HWND, scale: f32) -> Result<Self> {
        Ok(Self {
            hwnd,
            canvas: Canvas::new()?,
            scale,
            held: Cell::new(0),
            pointer: None,
            page: Page::General,
            city: String::new(),
            typing: false,
            cities: None,
            searching: false,
            starts: install::starts_with_windows(),
        })
    }

    pub fn show(&mut self, page: Page) {
        self.page = page;
        self.typing = page == Page::Widgets;
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
    }

    pub fn release(&self) {
        self.held.set(0);
    }

    pub fn character(&mut self, c: char) -> Option<Action> {
        if !(self.typing && self.page == Page::Widgets) {
            return None;
        }
        match c {
            '\r' => return self.look_up(),
            '\u{8}' => drop(self.city.pop()),
            c if !c.is_control() && self.city.chars().count() < 60 => self.city.push(c),
            _ => {}
        }
        None
    }

    fn look_up(&mut self) -> Option<Action> {
        if self.city.trim().chars().count() < 2 || self.searching {
            return None;
        }
        self.searching = true;
        self.cities = None;
        Some(Action::FindCity(self.city.clone()))
    }

    pub fn draw(&mut self, shared: &Shared, pressed: bool, wheel: f32) -> Result<Vec<Action>> {
        let input = Input { at: self.pointer, pressed, wheel, ..Default::default() };
        let mut actions = Vec::new();
        let mut config = shared.config.clone();
        let mut find = false;
        let size = ((WIDTH * self.scale).round() as i32, (HEIGHT * self.scale).round() as i32);
        let Self { canvas, hwnd, scale, held, page, city, typing, cities, searching, starts, .. } = self;
        canvas.frame(*hwnd, Present::Window, size.0, size.1, *scale, |c| {
            let look = shared.look_for_settings;
            c.fill(rect(0.0, 0.0, WIDTH, HEIGHT), 0.0, look.panel);
            let ui = Ui { c, look, input, held };
            c.fill(rect(0.0, 0.0, SIDE, HEIGHT), 0.0, look.pill.alpha(0.5));
            let px = |v: f32| (v * *scale).ceil() as u32;
            if let Some(b) = c.cached("logo", || pictures::decode(LOGO, px(34.0), px(34.0))) {
                c.image(&b, rect(22.0, 21.0, 34.0, 34.0), 1.0);
            }
            ui.text("Brisa", Font::Title, 66.0, 22.0, 120.0, 32.0, look.text);
            let pages = [
                (Page::General, Icon::Gear, "General"),
                (Page::Themes, Icon::Moon, "Temas"),
                (Page::Look, Icon::Sliders, "Barra y vidrio"),
                (Page::Start, Icon::Play, "Botón de inicio"),
                (Page::Widgets, Icon::Search, "Widgets"),
                (Page::Order, Icon::Windows, "Orden de la barra"),
                (Page::Quick, Icon::Grid, "Panel de control"),
                (Page::Claude, Icon::Gauge, "Uso de Claude"),
                (Page::Music, Icon::Note, "Música"),
                (Page::About, Icon::Globe, "Acerca de"),
            ];
            for (i, (p, icon, label)) in pages.into_iter().enumerate() {
                let r = rect(12.0, 72.0 + 42.0 * i as f32, SIDE - 24.0, 38.0);
                let on = p == *page;
                if on || ui.over(r) {
                    c.fill(r, 10.0, if on { look.hover } else { look.pill });
                }
                draw_icon(c, icon, r.left + 20.0, r.top + 19.0, 16.0, if on { look.accent } else { look.soft });
                ui.text(label, Font::Body, r.left + 40.0, r.top, 130.0, 38.0, if on { look.text } else { look.soft });
                if ui.clicked(r) {
                    *page = p;
                }
            }

            ui.text(&format!("Versión {}", install::VERSION), Font::Date, 26.0, HEIGHT - 40.0, SIDE - 40.0, 20.0, look.soft);

            let left = SIDE + 32.0;
            let right = WIDTH - 32.0;
            let title = pages.iter().find(|p| p.0 == *page).map_or("", |p| p.2);
            ui.text(title, Font::Title, left, 22.0, 400.0, 32.0, look.text);
            let y = Cell::new(72.0f32);
            let row = |label: &str, hint: &str| {
                let at = y.get();
                let height = if hint.is_empty() { 48.0 } else { 62.0 };
                c.fill(rect(left - 14.0, at, right - left + 28.0, height - 6.0), 11.0, look.pill.alpha(0.6));
                if hint.is_empty() {
                    ui.text(label, Font::Body, left, at, 330.0, height - 6.0, look.text);
                } else {
                    ui.text(label, Font::Body, left, at + 7.0, 330.0, 21.0, look.text);
                    ui.text(hint, Font::Date, left, at + 28.0, right - left - 60.0, 18.0, look.soft);
                }
                y.set(at + height);
                at + (height - 6.0) / 2.0
            };
            let toggle = |label: &str, hint: &str, value: &mut bool| {
                let middle = row(label, hint);
                ui.toggle(right - 42.0, middle - 11.0, value)
            };
            let slider = |id: u32, label: &str, low: f32, high: f32, value: &mut f32, unit: &dyn Fn(f32) -> String| {
                let middle = row(label, "");
                let mut v = (*value - low) / (high - low);
                if ui.slider(id, right - 260.0, middle, 200.0, &mut v) {
                    *value = low + v * (high - low);
                }
                c.text(&unit(*value), Font::Date, Align::Right, rect(right - 50.0, middle - 10.0, 50.0, 20.0), look.soft);
            };
            // Dos columnas, para interruptores cortos.
            let half = (right - left - 12.0) / 2.0;
            let cell = |top: f32, i: usize, label: &str, value: &mut bool| {
                let (x, y) = (left + (i % 2) as f32 * (half + 12.0), top + (i / 2) as f32 * 46.0);
                c.fill(rect(x - 14.0 * (1 - i % 2) as f32, y, half + 14.0, 40.0), 11.0, look.pill.alpha(0.6));
                ui.text(label, Font::Body, x + 14.0 * (i % 2) as f32, y, half - 60.0, 40.0, look.text);
                ui.toggle(x + half - 56.0 + 14.0 * (i % 2) as f32, y + 9.0, value)
            };
            let percent = |v: f32| format!("{}%", (v * 100.0).round());

            match *page {
                Page::General => {
                    if toggle("Iniciar con Windows", "", starts) {
                        actions.push(Action::StartWithWindows(*starts));
                    }
                    toggle("Ocultar la barra de tareas de Windows", "Vuelve sola al cerrar Brisa. En una emergencia: Ctrl + Alt + Mayús + B", &mut config.hide_taskbar);
                    toggle("Reservar el espacio del dock", "Las ventanas maximizadas no quedan debajo de él", &mut config.reserve_space);
                    toggle("Esconder el dock", "Aparece al llevar el ratón a su borde de la pantalla", &mut config.auto_hide);
                    let hint = if shared.hotkey_taken { "Otro programa ya usa este atajo" } else { "En algunos editores este atajo es el de autocompletar" };
                    toggle("Abrir el buscador con Ctrl + Espacio", hint, &mut config.search_shortcut);
                    let hint = if shared.overview_taken { "Otro programa ya usa este atajo" } else { "También está al hacer clic derecho en el dock" };
                    toggle("Ver todas las ventanas con Ctrl + Alt + Espacio", hint, &mut config.overview_shortcut);
                    toggle("Modo juego", "Deja libres esos dos atajos hasta que lo quites. También en el clic derecho del dock", &mut config.game);
                    toggle("Modo juego automático", "Deja libres los atajos mientras algo ocupe la pantalla completa", &mut config.game_auto);
                    toggle("Miniaturas al pasar por una app abierta", "", &mut config.previews);
                    toggle("Avisar de las descargas", "Sin porcentaje: el navegador no lo comparte", &mut config.downloads);
                }
                Page::Themes => {
                    let (wide, high, gap) = ((right - left + 28.0 - 20.0) / 3.0, 104.0, 10.0);
                    for (i, skin) in Skin::ALL.into_iter().enumerate() {
                        let r = rect(left - 14.0 + (wide + gap) * (i % 3) as f32, y.get() + (high + gap) * (i / 3) as f32, wide, high);
                        sample(c, &look, skin, r, config.skin == skin, ui.over(r));
                        if ui.clicked(r) && config.skin != skin {
                            config.wear(skin);
                        }
                    }
                    y.set(y.get() + (high + gap) * 3.0 + 6.0);
                    if config.skin.palette().is_some() {
                        for (i, t) in ["Este tema trae sus propios colores.", "Clásico y Cristal usan los tuyos: los de Windows, los de la música o el tono que elijas."].into_iter().enumerate() {
                            ui.text(t, Font::Date, left, y.get() + 4.0 + 20.0 * i as f32, 560.0, 20.0, look.soft);
                        }
                    } else {
                        let middle = row("Colores", "Música toma los de la portada de lo que suena");
                        ui.choice(right, middle - 15.0, &[(Theme::Auto, "Windows"), (Theme::Dark, "Oscuro"), (Theme::Light, "Claro"), (Theme::Music, "Música")], &mut config.theme);
                        let middle = row("Color del vidrio", "En el tema Música manda la portada mientras suena algo");
                        for (i, t) in Tone::ALL.into_iter().enumerate() {
                            let (cx, cy) = (right - 14.0 - 34.0 * (Tone::ALL.len() - 1 - i) as f32, middle);
                            let color = t.color().map_or(look.soft, |(r, g, b)| Color(r, g, b, 1.0));
                            if t == config.tone {
                                c.ring(cx, cy, 14.0, 2.0, look.text);
                            }
                            c.disc(cx, cy, 10.0, color);
                            if ui.clicked(rect(cx - 15.0, cy - 15.0, 30.0, 30.0)) {
                                config.tone = t;
                            }
                        }
                    }
                }
                Page::Look => {
                    let middle = row("Posición", if config.edge == Edge::Top { "Aquí la música va dentro, no en el notch" } else { "En qué borde de la pantalla va" });
                    ui.choice(right, middle - 15.0, &[(Edge::Bottom, "Abajo"), (Edge::Top, "Arriba"), (Edge::Left, "Izquierda"), (Edge::Right, "Derecha")], &mut config.edge);
                    let hint = match config.shape {
                        Shape::Floating => "Separada del borde, con las esquinas redondas",
                        Shape::Full => "De un extremo a otro de la pantalla",
                        Shape::Slim => "De un extremo a otro y lo más fina posible",
                    };
                    let middle = row("Forma", hint);
                    ui.choice(right, middle - 15.0, &[(Shape::Floating, "Flotante"), (Shape::Full, "De lado a lado"), (Shape::Slim, "Delgada")], &mut config.shape);
                    let middle = row("Vidrio", shared.glass_off.unwrap_or("Desenfoca lo que hay detrás. Se quita con los juegos"));
                    ui.choice(right, middle - 15.0, &[(Glass::Off, "Apagado"), (Glass::Soft, "Vidrio"), (Glass::Strong, "Intenso")], &mut config.glass);
                    toggle("Cuadros detrás de cada pieza del dock", "Sin ellos, el dock es una sola pieza de vidrio", &mut config.tiles);
                    slider(1, "Tamaño", 0.75, 1.3, &mut config.size, &percent);
                    if config.shape == Shape::Floating {
                        slider(2, "Aumento de los iconos", 0.0, 1.0, &mut config.zoom, &percent);
                    }
                    slider(3, "Opacidad", 0.4, 1.0, &mut config.opacity, &percent);
                }
                Page::Start => {
                    let middle = row("Al hacer clic", "La tecla Windows siempre abre el menú de Windows");
                    ui.choice(right, middle - 15.0, &[(true, "Inicio de Brisa"), (false, "Menú de Windows")], &mut config.start_own);
                    let name = config.start_picture.as_ref().map_or("El logo de Windows, con tu color de acento".into(), |_| "Con tu imagen".to_string());
                    let middle = row("GIF o imagen", &name);
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), "Elegir…") {
                        actions.push(Action::PickPicture);
                    }
                    if config.start_picture.is_some() && ui.button(rect(right - 190.0, middle - 15.0, 80.0, 30.0), "Quitar") {
                        config.start_picture = None;
                    }
                    slider(4, "Ancho", 40.0, 200.0, &mut config.start_width, &|v| format!("{}", v.round()));
                    toggle("Animar solo al pasar el ratón", "Gasta menos batería", &mut config.start_only_hover);
                    ui.text("VENTANA DE INICIO DE BRISA", Font::Date, left, y.get() + 8.0, 400.0, 18.0, look.soft);
                    y.set(y.get() + 34.0);
                    let middle = row("Tamaño", "");
                    ui.choice(right, middle - 15.0, &[(3, "Compacta"), (4, "Normal"), (5, "Amplia")], &mut config.start_columns);
                    let middle = row("Al abrirla", "");
                    ui.choice(right, middle - 15.0, &[(false, "Lo fijado"), (true, "Todas las apps")], &mut config.start_list);
                    toggle("Nombres debajo de los iconos", "", &mut config.start_names);
                    toggle("Tu nombre y tu foto", "", &mut config.start_user);
                    let undo = shared.start_before.is_some();
                    let middle = row("Carpetas automáticas", if undo { "Listo. Puedes volver a como lo tenías" } else { "Agrupa tus apps por tipo y reemplaza lo que hayas ordenado" });
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), if undo { "Deshacer" } else { "Ordenar" }) {
                        actions.push(Action::ArrangeStart);
                    }
                }
                Page::Widgets => {
                    let top = y.get();
                    cell(top, 0, "Buscador y calculadora", &mut config.search);
                    cell(top, 1, "Clima", &mut config.weather);
                    cell(top, 2, "Volumen", &mut config.volume);
                    cell(top, 3, "Reloj", &mut config.clock);
                    cell(top, 4, "Panel de control", &mut config.control);
                    cell(top, 5, "Iconos ocultos (la flechita)", &mut config.tray);
                    cell(top, 6, "Segundos en el reloj", &mut config.seconds);
                    y.set(top + 190.0);
                    let middle = row("Buscar en la web con", "");
                    ui.choice(right, middle - 15.0, &[(Engine::Google, "Google"), (Engine::Bing, "Bing"), (Engine::DuckDuckGo, "DuckDuckGo")], &mut config.engine);
                    let middle = row("Grados", "");
                    ui.choice(right, middle - 15.0, &[(false, "°C"), (true, "°F")], &mut config.fahrenheit);
                    let now = config.city.as_ref().map_or("Ninguna: el clima no se muestra hasta que elijas una".into(), |c| format!("{}, {}", c.name, c.detail));
                    let middle = row("Ciudad del clima", &now);
                    let field = rect(right - 260.0, middle - 15.0, 170.0, 30.0);
                    if pressed {
                        *typing = ui.over(field);
                    }
                    c.fill(field, 8.0, look.pill);
                    if *typing {
                        c.outline(field, 8.0, 1.5, look.accent);
                    }
                    let shown = if city.is_empty() && !*typing { "Escribe tu ciudad" } else { city.as_str() };
                    ui.text(shown, Font::Body, field.left + 10.0, field.top, 150.0, 30.0, if city.is_empty() { look.soft } else { look.text });
                    if *typing {
                        let x = field.left + 11.0 + c.text_width(city, Font::Body).min(150.0);
                        c.fill(rect(x, field.top + 7.0, 1.5, 16.0), 0.0, look.accent);
                    }
                    find = ui.button(rect(right - 80.0, middle - 15.0, 80.0, 30.0), if *searching { "…" } else { "Buscar" });
                    match cities {
                        Some(list) if list.is_empty() => ui.text("No encontré esa ciudad. Revisa el nombre o la conexión.", Font::Date, left, y.get(), 500.0, 24.0, look.soft),
                        Some(list) => {
                            for (i, found) in list.iter().enumerate() {
                                let r = rect(left - 14.0, y.get() + 34.0 * i as f32, right - left + 28.0, 32.0);
                                if ui.over(r) {
                                    c.fill(r, 9.0, look.hover);
                                }
                                ui.text(&format!("{}  ·  {}", found.name, found.detail), Font::Body, left, r.top, 500.0, 32.0, look.text);
                                if ui.clicked(r) {
                                    config.city = Some(found.clone());
                                    config.weather = true;
                                }
                            }
                        }
                        None => {}
                    }
                    if config.city != shared.config.city {
                        (*cities, *typing) = (None, false);
                        city.clear();
                    }
                }
                Page::Order => {
                    ui.text("También puedes arrastrar estas piezas en la propia barra.", Font::Date, left, 54.0, 500.0, 18.0, look.soft);
                    y.set(82.0);
                    let last = config.order.len() - 1;
                    for (i, piece) in config.order.clone().into_iter().enumerate() {
                        let (label, shown) = match piece {
                            Piece::Music => ("Música", config.music == MusicPlace::Dock),
                            Piece::Tray => ("Iconos ocultos", config.tray),
                            Piece::Claude => ("Uso de Claude", config.claude != ClaudeStyle::Hidden),
                            Piece::Weather => ("Clima", config.weather),
                            Piece::Volume => ("Volumen", config.volume),
                            Piece::Control => ("Panel de control", config.control),
                            Piece::Clock => ("Fecha y hora", config.clock),
                        };
                        let middle = row(label, "");
                        let mut on = shown;
                        if ui.toggle(right - 42.0, middle - 11.0, &mut on) {
                            match piece {
                                Piece::Music => config.music = if on { MusicPlace::Dock } else { MusicPlace::Hidden },
                                Piece::Tray => config.tray = on,
                                Piece::Claude => config.claude = if on { ClaudeStyle::Numbers } else { ClaudeStyle::Hidden },
                                Piece::Weather => config.weather = on,
                                Piece::Volume => config.volume = on,
                                Piece::Control => config.control = on,
                                Piece::Clock => config.clock = on,
                            }
                        }
                        if i > 0 && ui.icon_button(Icon::Up, right - 118.0, middle, 28.0) {
                            config.order.swap(i, i - 1);
                        }
                        if i < last && ui.icon_button(Icon::Down, right - 84.0, middle, 28.0) {
                            config.order.swap(i, i + 1);
                        }
                    }
                    ui.text(if config.edge.upright() { "El mismo orden que en la barra." } else { "Arriba es más a la izquierda." }, Font::Date, left, y.get() + 10.0, 300.0, 20.0, look.soft);
                    if config.order != Piece::ALL && ui.button(rect(right - 110.0, y.get() + 6.0, 124.0, 30.0), "Restablecer") {
                        config.order = Piece::ALL.to_vec();
                    }
                }
                Page::Quick => {
                    let hint = "Por el cable de vídeo. En unos pocos monitores causa fallos: apágalo si notas algo raro";
                    toggle("Brillo del monitor", hint, &mut config.brightness);
                    let middle = row("El botón abre", "");
                    ui.choice(right, middle - 15.0, &[(true, "Panel de Brisa"), (false, "Panel de Windows")], &mut config.control_own);
                    let middle = row("Forma", "");
                    ui.choice(right, middle - 15.0, &[(true, "Cuadrícula"), (false, "Módulos sueltos")], &mut config.control_grid);
                    let middle = row("Dónde se abre", "");
                    ui.choice(right, middle - 15.0, &[(ControlPlace::Button, "Sobre su botón"), (ControlPlace::Corner, "En la esquina"), (ControlPlace::Top, "Arriba")], &mut config.control_place);
                    let top = y.get() + 30.0;
                    ui.text("BOTONES DEL PANEL DE BRISA", Font::Date, left, top - 24.0, 400.0, 18.0, look.soft);
                    for (i, q) in Quick::ALL.into_iter().filter(|q| *q != Quick::Share).enumerate() {
                        let mut on = config.quick.contains(&q);
                        if cell(top, i, quick::face(q, true).2, &mut on) {
                            // Al activarlo va al final: así se elige también el orden.
                            config.quick.retain(|other| *other != q);
                            if on {
                                config.quick.push(q);
                            }
                        }
                    }
                    let end = top + 46.0 * (Quick::ALL.len() - 1).div_ceil(2) as f32;
                    ui.text("El que actives va al final: apaga y enciende uno para moverlo. Clic derecho en el panel abre su página de Windows.", Font::Date, left, end + 2.0, 590.0, 20.0, look.soft);
                }
                Page::Claude => {
                    let middle = row("En el dock", "");
                    ui.choice(right, middle - 15.0, &[(ClaudeStyle::Hidden, "No mostrar"), (ClaudeStyle::Ring, "Solo el círculo"), (ClaudeStyle::Numbers, "Con los datos")], &mut config.claude);
                    let middle = row("Límite", "");
                    ui.choice(right, middle - 15.0, &[(ClaudeLimit::Session, "5 horas"), (ClaudeLimit::Week, "Semana"), (ClaudeLimit::Both, "Los dos")], &mut config.claude_limit);
                    let middle = row("Actualizar cada", "");
                    ui.choice(right, middle - 15.0, &[(5, "5 min"), (10, "10 min"), (30, "30 min"), (60, "1 h")], &mut config.claude_minutes);
                    let now = match &shared.claude {
                        Reading::Known(u) => {
                            let u = u.clone().at(usage::now());
                            let part = |name: &str, l: Option<usage::Limit>| l.map(|l| format!("{name} {}%", l.percent.round()));
                            [part("5 horas:", u.session), part("semana:", u.week)].into_iter().flatten().collect::<Vec<_>>().join("  ·  ")
                        }
                        Reading::Loading => "Preguntando a Claude Code…".into(),
                        Reading::NoProgram => "No encontré Claude Code en esta PC: el widget no se muestra".into(),
                        Reading::NoSession => "Claude Code no lo dice: suele faltar iniciar sesión en él".into(),
                    };
                    let middle = row("Ahora", &now);
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), if shared.claude_busy { "…" } else { "Actualizar" }) {
                        actions.push(Action::ClaudeRefresh);
                    }
                    if shared.claude == Reading::NoSession && ui.button(rect(right - 230.0, middle - 15.0, 120.0, 30.0), "Iniciar sesión") {
                        actions.push(Action::ClaudeSignIn);
                    }
                    for (i, t) in ["El dato lo da Claude Code, el programa oficial, con tu propia sesión.", "Brisa no ve tu contraseña ni tus claves, y preguntarlo no gasta uso."].into_iter().enumerate() {
                        ui.text(t, Font::Date, left, y.get() + 4.0 + 20.0 * i as f32, 540.0, 20.0, look.soft);
                    }
                }
                Page::Music => {
                    let middle = row("Mostrar la música en", "");
                    ui.choice(right, middle - 15.0, &[(MusicPlace::Dock, "Dock"), (MusicPlace::Notch, "Notch"), (MusicPlace::Hidden, "No mostrar")], &mut config.music);
                    toggle("Fondo vivo con los colores del álbum", "Como en Apple Music. Sin él, Brisa gasta menos", &mut config.music_aura);
                    toggle("Ondas al ritmo de la música", "", &mut config.music_waves);
                    ui.text("También puedes hacer clic en el título para pasar la música del dock al notch.", Font::Date, left, y.get() + 4.0, 520.0, 20.0, look.soft);
                    ui.text("Gira la rueda del ratón sobre la música para cambiar el volumen.", Font::Date, left, y.get() + 24.0, 520.0, 20.0, look.soft);
                }
                Page::About => {
                    if let Some(b) = c.cached("icono", || pictures::decode(BADGE, px(84.0), px(84.0))) {
                        c.image(&b, rect(left - 4.0, y.get(), 84.0, 84.0), 1.0);
                    }
                    let top = y.get();
                    ui.text("Brisa", Font::Title, left + 98.0, top + 6.0, 300.0, 30.0, look.text);
                    ui.text(&format!("Versión {}", install::VERSION), Font::Body, left + 98.0, top + 36.0, 300.0, 21.0, look.text);
                    ui.text("Dock para Windows, hecho en Rust", Font::Date, left + 98.0, top + 57.0, 300.0, 20.0, look.soft);
                    y.set(top + 104.0);
                    c.fill(rect(left - 14.0, y.get(), right - left + 28.0, 74.0), 11.0, look.pill.alpha(0.6));
                    ui.text("CRÉDITOS", Font::Date, left, y.get() + 10.0, 300.0, 18.0, look.soft);
                    ui.text("Emi Montes y Leonardo Mack", Font::Title, left, y.get() + 30.0, 500.0, 32.0, look.text);
                    y.set(y.get() + 80.0);
                    if let Some(v) = &shared.newer {
                        let middle = row(&format!("Ya salió Brisa {v}"), "Ábrela al terminar de bajar: conserva tus ajustes");
                        if ui.button(rect(right - 110.0, middle - 15.0, 110.0, 30.0), "Descargar") {
                            actions.push(Action::Update);
                        }
                    }
                    toggle("Avisar cuando haya una versión nueva", "Lo pregunta una vez al día a GitHub", &mut config.updates);
                    let middle = row("Cerrar Brisa", "La barra de Windows vuelve a su sitio");
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), "Salir") {
                        actions.push(Action::Quit);
                    }
                    let middle = row("Reiniciar Brisa", "Una versión nueva se aplica al cerrar y abrir");
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), "Reiniciar") {
                        actions.push(Action::Restart);
                    }
                    let middle = row("Licencias", "Las bibliotecas de código abierto que usa Brisa");
                    if ui.button(rect(right - 100.0, middle - 15.0, 100.0, 30.0), "Ver")
                        && let Some(file) = crate::config::folder().map(|f| f.join("licencias.txt"))
                        && std::fs::write(&file, format!("\u{feff}{}", LICENSES.replace('\n', "\r\n"))).is_ok()
                    {
                        actions.push(Action::Launch(file.to_string_lossy().into_owned()));
                    }
                    for (i, t) in ["El clima viene de open-meteo.com: solo recibe la ciudad que elijas.", "GitHub solo recibe la pregunta por la versión. Brisa no envía ningún otro dato."].into_iter().enumerate() {
                        ui.text(t, Font::Date, left, y.get() + 4.0 + 20.0 * i as f32, 540.0, 20.0, look.soft);
                    }
                }
            }
        })?;
        if find {
            actions.extend(self.look_up());
        }
        if config != shared.config {
            actions.push(Action::Config(Box::new(config)));
        }
        Ok(actions)
    }
}

/// Un tema en miniatura: su barra sobre un fondo de colores, con sus datos y su acento.
fn sample(c: &Canvas, look: &Look, skin: Skin, r: D2D_RECT_F, on: bool, over: bool) {
    let p = skin.palette();
    let solid = |(r, g, b): (f32, f32, f32)| Color(r, g, b, 1.0);
    let base = p.map_or(Color(0.1, 0.105, 0.12, 1.0), |p| solid(p.base));
    let text = p.map_or(WHITE, |p| solid(p.text));
    let accent = p.map_or(if skin == Skin::Crystal { WHITE } else { Color(0.24, 0.58, 0.95, 1.0) }, |p| solid(p.accent));
    let hues = p.map_or([text; 4], |p| p.hues.map(solid));
    let edge = p.map_or(WHITE.alpha(0.22), |p| solid(p.edge.0).alpha(p.edge.1));
    c.fill_gradient(r, 13.0, mix(accent, Color(0.25, 0.3, 0.5, 1.0), 0.55), mix(base, accent, 0.28));
    // El panel de control de cada uno: módulos sueltos o una tarjeta.
    let (x, y) = (r.left + 12.0, r.top + 12.0);
    if skin == Skin::Crystal {
        for i in 0..4 {
            c.disc(x + 10.0 + 24.0 * i as f32, y + 11.0, 10.0, if i == 0 { text } else { base.alpha(0.8) });
        }
    } else {
        c.fill(rect(x, y, 96.0, 24.0), 7.0, base.alpha(0.84));
        for i in 0..3 {
            c.fill(rect(x + 5.0 + 30.0 * i as f32, y + 5.0, 26.0, 14.0), 4.5, if i == 0 { accent } else { text.alpha(0.16) });
        }
    }
    let bar = rect(r.left + 12.0, r.top + 44.0, r.right - r.left - 24.0, 20.0);
    c.fill(bar, 7.0, base.alpha(0.84));
    c.outline(grow(bar, -0.5), 6.5, 1.0, edge);
    c.fill(rect(bar.left + 6.0, bar.top + 5.0, 10.0, 10.0), 3.0, accent);
    for i in 0..3 {
        c.fill(rect(bar.left + 22.0 + 14.0 * i as f32, bar.top + 5.0, 10.0, 10.0), 3.0, text.alpha(0.35));
    }
    for (i, h) in hues.into_iter().enumerate() {
        c.fill(rect(bar.right - 74.0 + 18.0 * i as f32, bar.top + 8.0, 13.0, 4.0), 2.0, h);
    }
    let foot = rect(r.left, r.bottom - 32.0, r.right - r.left, 32.0);
    c.text(skin.name(), Font::Label, Align::Left, rect(foot.left + 13.0, foot.top, 130.0, 30.0), if p.is_some_and(|p| !p.dark) { text } else { WHITE });
    if on || over {
        c.outline(grow(r, if on { -1.0 } else { -0.5 }), 12.5, if on { 2.5 } else { 1.0 }, if on { look.text } else { look.soft });
    }
}
