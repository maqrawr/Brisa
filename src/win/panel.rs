//! El panel que sale del dock: búsqueda, clima, volumen, panel de control, calendario, iconos ocultos o uso de Claude.

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
use windows::core::Result;

use super::apps::{self, Installed};
use super::audio::{Output, Session};
use super::draw::{Align, Canvas, Color, Font, Present, grow, rect};
use super::files::File;
use super::media::Command;
use super::notch::{backdrop, cover, waves};
use super::quick::{Does, PowerDoes};
use super::shell;
use super::start::Start;
use super::claude::Reading;
use super::dock::{Part, heat};
use super::glass::{Glass, Spot};
use super::tray::{self, Click};
use super::ui::{Icon, Input, Look, QUIET, STOP, TIME, Ui, WHITE, draw_icon, draw_sky, gauge, inside};
use super::{Action, Shared, TimerDoes, quick};
use crate::anim::Spring;
use crate::usage::{self, Limit, Usage};
use crate::calendar;
use crate::config::{Edge, Quick};
use crate::layout::{self, Area};
use crate::{calc, search, timer};

pub const MARGIN: f32 = 14.0;
const ROW: f32 = 46.0;
/// Resultados a la vez.
const LIMIT: usize = 8;
const TABS: f32 = 40.0;
/// El buscador: ancho, alto del campo y tamaño de la ventana, que no cambia aunque la tarjeta crezca.
const WIDE: f32 = 680.0;
const FIELD: f32 = 66.0;
const TALLEST: f32 = FIELD + TABS + 8.0 + ROW * LIMIT as f32 + 34.0;
const COLUMNS: usize = 8;
/// Iconos ocultos: cinco por fila, como en Windows.
const TRAY_COLUMNS: usize = 5;
const TRAY_CELL: f32 = 46.0;
const CONTROL: f32 = CELL * 4.0 + GAP * 3.0;
const CALENDAR: f32 = 336.0;
const DAY: f32 = 40.0;
const CLAUDE_ROW: f32 = 62.0;

/// En qué se busca.
#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    All,
    Apps,
    Files,
    Actions,
    Web,
}

const TABS_ALL: [(Tab, &str); 5] = [(Tab::All, "Todo"), (Tab::Apps, "Apps"), (Tab::Files, "Archivos"), (Tab::Actions, "Acciones"), (Tab::Web, "Web")];

pub enum Kind {
    Search { query: String, picked: usize, tab: Tab, apps: Option<Arc<Vec<Installed>>>, pinned: Vec<Installed>, files: Vec<File>, doings: Vec<(Does, Icon, String)> },
    /// A cuántos meses de hoy.
    Calendar { shift: i32 },
    Weather,
    Volume { sessions: Vec<Session>, outputs: Vec<Output> },
    Quick,
    Share,
    /// Los minutos elegidos, antes de empezar.
    Timer { minutes: f32 },
    Launch(Box<Start>),
    /// Cuánto lleva pulsado el botón, de 0 a 1.
    Power { progress: f32 },
    Player,
    Tray,
    Claude,
}

pub enum Found {
    Sum(String),
    App(Installed),
    File(File),
    Do(Does, Icon, String),
    Web(String),
}

pub struct Panel {
    pub hwnd: HWND,
    pub kind: Kind,
    canvas: Canvas,
    /// De qué lado sale y el punto de la pantalla en que se apoya.
    from: Edge,
    anchor: (i32, i32),
    /// Se está cerrando.
    leaving: bool,
    /// La parte de la pantalla que puede usar.
    room: Area,
    pub scale: f32,
    pub open: Spring,
    /// Alto de la tarjeta del buscador: crece y encoge con los resultados.
    pub tall: Spring,
    /// Dónde va el resaltado del buscador, en resultados.
    pub mark: Spring,
    held: Cell<u32>,
    pointer: Option<(f32, f32)>,
    /// Acaba de usarse el botón derecho.
    pub right: bool,
    glass: Glass,
}

impl Drop for Panel {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Panel {
    pub fn new(hwnd: HWND, kind: Kind, (from, anchor): (Edge, (i32, i32)), room: Area, scale: f32, animate: bool) -> Result<Self> {
        let searching = matches!(kind, Kind::Search { .. });
        let mut open = if searching { Spring::new(0.0, 300.0, 0.72) } else { Spring::new(0.0, 420.0, 0.8) };
        open.target = 1.0;
        if !animate {
            open.snap();
        }
        let tall = Spring::new(0.0, 420.0, 0.95);
        Ok(Self { hwnd, kind, canvas: Canvas::new()?, from, anchor, leaving: false, room, scale, open, tall, mark: Spring::new(0.0, 700.0, 0.82), held: Cell::new(0), pointer: None, right: false, glass: Glass::default() })
    }

    pub fn found(&self) -> Vec<Found> {
        let Kind::Search { query, tab, apps, pinned, files, doings, .. } = &self.kind else { return vec![] };
        let (tab, all) = (*tab, *tab == Tab::All);
        let action = |(d, i, t): &(Does, Icon, String)| Found::Do(*d, *i, t.clone());
        if query.trim().is_empty() {
            return match tab {
                Tab::All | Tab::Apps => pinned.iter().take(COLUMNS).cloned().map(Found::App).collect(),
                Tab::Actions => doings.iter().take(LIMIT).map(action).collect(),
                _ => vec![],
            };
        }
        let mut out: Vec<Found> = Vec::new();
        if all {
            out.extend(calc::evaluate(query).map(|v| Found::Sum(calc::format(v))));
        }
        if all || tab == Tab::Apps {
            let found = apps.iter().flat_map(|a| search::best(a, query, |a| &a.name, if all { 3 } else { LIMIT }));
            out.extend(found.cloned().map(Found::App));
        }
        if all || tab == Tab::Actions {
            // Entre todo lo demás, solo las que empiezan por lo escrito.
            let found = search::best(doings, query, |d| &d.2, if all { 2 } else { LIMIT });
            out.extend(found.into_iter().filter(|d| !all || search::score(&d.2, query).is_some_and(|s| s >= 500)).map(action));
        }
        if all || tab == Tab::Files {
            // Los que llegaron para lo escrito antes solo siguen si aún coinciden.
            out.extend(files.iter().filter(|f| search::score(&f.name, query).is_some()).take(if all { 3 } else { LIMIT }).cloned().map(Found::File));
        }
        if all || tab == Tab::Web {
            out.truncate(LIMIT - 1);
            out.push(Found::Web(query.trim().into()));
        }
        out
    }

    /// Empieza a irse: más rápido de lo que llegó y sin rebote.
    pub fn leave(&mut self) {
        self.open = Spring::new(self.open.value.min(1.0), 700.0, 1.0);
        self.open.target = 0.0;
        (self.leaving, self.pointer) = (true, None);
    }

    /// Lo que se mueve mientras se mantiene pulsado o se desplaza. Devuelve si hay que dibujar otra vez.
    pub fn advance(&mut self, dt: f32, animate: bool) -> bool {
        match &mut self.kind {
            Kind::Power { progress } if self.held.get() != 0 => *progress = (*progress + dt / HOLD).min(1.0),
            Kind::Launch(start) => return start.advance(dt, animate),
            _ => return false,
        }
        true
    }

    /// Ya no se ve.
    pub fn gone(&self) -> bool {
        self.leaving && self.open.value < 0.02
    }

    /// Al dibujar se le pidió moverse.
    pub fn restless(&self) -> bool {
        if let Kind::Launch(start) = &self.kind
            && start.restless()
        {
            return true;
        }
        matches!(self.kind, Kind::Power { .. }) && self.held.get() != 0 || !(self.open.settled() && self.tall.settled() && self.mark.settled())
    }

    /// Escape primero deshace lo último dentro del panel. `false`: no hay nada que deshacer.
    pub fn back(&mut self) -> bool {
        if let Kind::Launch(start) = &mut self.kind { start.back() } else { false }
    }

    pub fn query(&self) -> Option<&str> {
        if let Kind::Search { query, .. } = &self.kind { Some(query) } else { None }
    }

    pub fn next_tab(&mut self, back: bool) {
        if let Kind::Search { tab, picked, .. } = &mut self.kind {
            let n = TABS_ALL.len();
            let at = TABS_ALL.iter().position(|t| t.0 == *tab).unwrap_or(0);
            (*tab, *picked) = (TABS_ALL[(at + if back { n - 1 } else { 1 }) % n].0, 0);
        }
    }

    fn choose(f: Found) -> Action {
        match f {
            Found::Sum(v) => Action::Copy(v),
            Found::App(a) => Action::Launch(a.key),
            Found::File(f) => Action::Launch(f.path),
            Found::Do(d, ..) => Action::Do(d),
            Found::Web(q) => Action::Web(q),
        }
    }

    pub fn character(&mut self, c: char) -> Option<Action> {
        if let Kind::Timer { minutes } = &self.kind
            && c == '\r'
        {
            return Some(Action::Timer(TimerDoes::Start(*minutes as u32)));
        }
        if let Kind::Launch(start) = &mut self.kind {
            return start.character(c);
        }
        let found = self.found();
        let Kind::Search { query, picked, .. } = &mut self.kind else { return None };
        match c {
            '\r' => return found.into_iter().nth(*picked).map(Self::choose),
            '\u{8}' => drop(query.pop()),
            // Ctrl + Retroceso
            '\u{7f}' => query.truncate(query.trim_end().rfind(' ').map_or(0, |i| i + 1)),
            c if !c.is_control() && query.chars().count() < 120 => query.push(c),
            _ => return None,
        }
        *picked = 0;
        None
    }

    /// `line`: arriba o abajo; si no, a los lados.
    pub fn arrow(&mut self, down: bool, line: bool) {
        match &mut self.kind {
            Kind::Timer { minutes } => {
                *minutes = (*minutes + if down != line { 1.0 } else { -1.0 }).clamp(1.0, 180.0);
                return;
            }
            Kind::Launch(start) => return start.arrow(down, line),
            _ => {}
        }
        if let Kind::Calendar { shift } = &mut self.kind {
            *shift += if down { 1 } else { -1 };
            return;
        }
        let n = self.found().len().max(1);
        if let Kind::Search { picked, .. } = &mut self.kind {
            *picked = (*picked + if down { 1 } else { n - 1 }) % n;
        }
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
    }

    pub fn release(&self) {
        self.held.set(0);
    }

    fn size(&self, found: usize, shared: &Shared) -> (f32, f32) {
        match &self.kind {
            Kind::Search { query, tab, .. } => {
                let below = match (query.trim().is_empty(), found) {
                    (_, 0) => 34.0,
                    (true, _) if *tab != Tab::Actions => 128.0,
                    (_, n) => 8.0 + ROW * n as f32 + 34.0,
                };
                (WIDE, FIELD + TABS + below)
            }
            Kind::Weather => (440.0, 236.0),
            Kind::Volume { sessions, outputs } => (340.0, sound_height(outputs.len().min(OUTPUTS), sessions.len().min(PLAYING))),
            Kind::Quick if shared.config.control_grid => (GRID, grid_height(shared)),
            Kind::Quick => (CONTROL, modules(shared).1),
            Kind::Share => (SHARE, share_height(shared)),
            Kind::Timer { .. } => TIME_PANEL,
            Kind::Launch(start) => start.size(),
            Kind::Power { .. } => POWER,
            Kind::Player => PLAYER,
            Kind::Calendar { .. } => (CALENDAR, 86.0 + DAY * 6.0 + 24.0 + 50.0),
            Kind::Tray => {
                let icons = tray::with_icons(|all| all.iter().filter(|i| i.visible()).count());
                (TRAY_CELL * TRAY_COLUMNS as f32 + 24.0, 12.0 + TRAY_CELL * icons.div_ceil(TRAY_COLUMNS).max(1) as f32 + 36.0)
            }
            Kind::Claude => match &shared.claude {
                Reading::Known(u) => (330.0, 56.0 + CLAUDE_ROW * limits(u).len() as f32 + 48.0),
                _ => (330.0, 150.0),
            },
        }
    }

    pub fn draw(&mut self, shared: &Shared, pressed: bool, wheel: f32) -> Result<Vec<Action>> {
        let found = self.found();
        let (w, h) = self.size(found.len(), shared);
        let searching = matches!(self.kind, Kind::Search { .. });
        self.tall.target = h;
        if self.tall.value == 0.0 {
            self.tall.snap();
        }
        let h = if searching { self.tall.value } else { h };
        let (width, height) = (w + MARGIN * 2.0, if searching { TALLEST } else { h } + MARGIN * 2.0);
        let (pw, ph) = ((width * self.scale).ceil() as i32, (height * self.scale).ceil() as i32);
        let v = self.open.value;
        // Entra deslizándose desde la barra.
        let slide = if searching { 0 } else { ((1.0 - v) * 18.0 * self.scale) as i32 };
        let (x, y) = layout::beside(self.from, self.anchor, (pw, ph), self.room);
        let at = match self.from {
            Edge::Bottom => POINT { x, y: y + slide },
            Edge::Top => POINT { x, y: y - slide },
            Edge::Left => POINT { x: x - slide, y },
            Edge::Right => POINT { x: x + slide, y },
        };
        let hangs = self.from == Edge::Top;
        let alpha = (v * 1.7).clamp(0.0, 1.0);
        let input = Input { at: self.pointer, pressed, right: std::mem::take(&mut self.right), wheel };
        let mut actions = Vec::new();
        let look = shared.look;
        let glassy = look.shine > 0.0;
        let loose = matches!(self.kind, Kind::Quick) && !shared.config.control_grid;
        let modules = if loose { modules(shared).0 } else { vec![] };
        // Los módulos salen juntos de su esquina y se separan al llegar.
        let modules: Vec<_> = modules.into_iter().map(|(m, r)| {
            let (dx, dy) = ((MARGIN + w - r.right) * 0.12 * (1.0 - v), (if hangs { MARGIN - r.top } else { MARGIN + h - r.bottom }) * 0.12 * (1.0 - v));
            (m, D2D_RECT_F { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy })
        }).collect();
        let cards: Vec<(D2D_RECT_F, f32)> = match self.kind {
            Kind::Quick if loose => modules.iter().map(|(m, r)| (*r, module_radius(*m))).collect(),
            // El buscador nace como una cápsula y se abre: primero a lo ancho, luego hacia abajo.
            Kind::Search { .. } => {
                let (wide, tall) = (w * (0.55 + 0.45 * v), FIELD + (h - FIELD) * ((v - 0.45) / 0.55).max(0.0));
                vec![(rect(MARGIN + (w - wide) / 2.0, MARGIN, wide, tall), 30.0)]
            }
            _ => vec![(rect(MARGIN, MARGIN, w, h), 24.0)],
        };
        let screen_scale = self.scale;
        if let Kind::Search { picked, .. } = &self.kind {
            self.mark.target = *picked as f32;
            if !shared.animate {
                self.mark.snap();
            }
        }
        let mark = self.mark.value;
        let (kind, held) = (&mut self.kind, &self.held);
        self.canvas.frame(self.hwnd, Present::Layered { at, alpha }, pw, ph, self.scale, |c| {
            // Lo que solo se mira un momento deja pasar más: es casi todo vidrio.
            let color = if glassy && (loose || matches!(kind, Kind::Search { .. } | Kind::Power { .. } | Kind::Player)) {
                look.panel.alpha(0.9)
            } else if matches!(kind, Kind::Launch(_)) {
                // El mismo tono que el dock: se ven como una sola cosa.
                if look.bar.3 > look.panel.3 { look.bar } else { look.panel }
            } else {
                look.panel
            };
            for (card, radius) in &cards {
                shadow(c, *card, *radius);
                surface(c, *card, *radius, color, &look);
                if !glassy {
                    c.outline(grow(*card, -0.5), radius - 0.5, 1.0, look.edge);
                }
            }
            let ui = Ui { c, look, input, held };
            match kind {
                Kind::Search { query, picked, tab, apps, .. } => c.clip(cards[0].0, || search_box(&ui, cards[0].0.left, w, query, picked, mark, tab, apps.is_none(), found, &mut actions)),
                Kind::Calendar { shift } => month(&ui, w, h, shift, &mut actions),
                Kind::Weather => weather(&ui, w, shared, &mut actions),
                Kind::Volume { sessions, outputs } => sound(&ui, w, shared, sessions, outputs, &mut actions),
                Kind::Quick if shared.config.control_grid => grid(&ui, w, shared, &mut actions),
                Kind::Quick => control(&ui, shared, &modules, &mut actions),
                Kind::Timer { minutes } => countdown(&ui, shared, minutes, &mut actions),
                Kind::Launch(start) => start.draw(&ui, shared, &mut actions),
                Kind::Power { progress } => power(&ui, progress, &mut actions),
                Kind::Player => player(&ui, shared, &mut actions),
                Kind::Share => share(&ui, w, h, screen_scale, shared, &mut actions),
                Kind::Tray => tray_icons(&ui, w, h, screen_scale, &mut actions),
                Kind::Claude => claude_usage(&ui, w, h, shared, &mut actions),
            }
        })?;
        let spot = Spot { at, shapes: cards, scale: self.scale, alpha };
        self.glass.lay(shared.engine.as_ref(), self.hwnd, glassy.then_some(spot));
        Ok(if self.leaving { vec![] } else { actions })
    }
}

/// El fondo de una pieza: su color y, si hay vidrio, un reflejo suave arriba y el borde iluminado.
pub fn surface(c: &Canvas, r: D2D_RECT_F, radius: f32, color: Color, look: &Look) {
    c.fill(r, radius, color);
    if look.shine > 0.0 {
        c.sheen(r, radius, r, look.shine);
        match look.rim {
            Some(color) => c.outline(grow(r, -0.6), (radius - 0.6).max(0.0), 1.2, color),
            None => c.rim(grow(r, -0.6), (radius - 0.6).max(0.0), look.shine),
        }
    }
}

/// Anillos finos cada vez más tenues: mucho más barato que rellenar.
pub fn shadow(c: &Canvas, r: D2D_RECT_F, radius: f32) {
    for i in -1..=9 {
        let by = i as f32 - 0.5;
        let k = 1.0 - (i.max(0) as f32 / 10.0);
        let mut r = grow(r, by);
        r.top += 2.0;
        r.bottom += 2.0;
        c.outline(r, radius + by, 1.0, Color(0.0, 0.0, 0.0, 0.2 * k * k));
    }
}

/// La imagen de una app, o su inicial si no tiene.
pub fn app_picture(c: &Canvas, look: &Look, key: &str, name: &str, r: D2D_RECT_F, scale: f32) {
    let size = ((r.right - r.left) * scale).ceil() as i32;
    match c.cached(&format!("{key}|{size}"), || apps::icon(key, size)) {
        Some(b) => c.image(&b, r, 1.0),
        None => {
            c.fill(r, 7.0, look.accent);
            c.text(&name.chars().take(1).flat_map(char::to_uppercase).collect::<String>(), Font::Time, Align::Center, r, Color(1.0, 1.0, 1.0, 1.0));
        }
    }
}

/// Parte un nombre largo entre palabras; lo que no quepa en la segunda línea se corta al dibujar.
fn two_lines(name: &str, fits: impl Fn(&str) -> bool) -> (&str, &str) {
    if fits(name) {
        return (name, "");
    }
    let cut = name.match_indices(' ').map(|(i, _)| i).take_while(|i| fits(&name[..*i])).last();
    cut.map_or((name, ""), |i| (&name[..i], name[i..].trim_start()))
}

#[allow(clippy::too_many_arguments)]
fn search_box(ui: &Ui, start: f32, w: f32, query: &str, picked: &mut usize, mark: f32, tab: &mut Tab, loading: bool, found: Vec<Found>, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, start + 8.0);
    let middle = MARGIN + FIELD / 2.0;
    draw_icon(c, Icon::Search, start + 34.0, middle, 22.0, look.text);
    let field = rect(start + 62.0, MARGIN, w - 86.0, FIELD);
    // Si no cabe, se ve el final, que es donde se escribe.
    let mut shown = query;
    while c.text_width(shown, Font::Field) > w - 92.0 {
        shown = &shown[shown.chars().next().map_or(1, char::len_utf8)..];
    }
    if query.is_empty() {
        c.text("Busca apps y archivos, o haz una cuenta", Font::Field, Align::Left, field, look.soft.alpha(0.8));
    }
    c.text(shown, Font::Field, Align::Left, field, look.text);
    c.fill(rect(field.left + c.text_width(shown, Font::Field) + 1.0, middle - 13.0, 2.0, 26.0), 1.0, look.text);

    let mut left = start + 18.0;
    for (t, label) in TABS_ALL {
        let r = rect(left, MARGIN + FIELD - 4.0, c.text_width(label, Font::Label) + 26.0, 30.0);
        let on = t == *tab;
        c.fill(r, 15.0, if on { look.text.alpha(0.24) } else if ui.over(r) { look.hover } else { look.pill.alpha(0.0) });
        c.text(label, Font::Label, Align::Center, r, if on { look.text } else { look.soft });
        if ui.clicked(r) {
            (*tab, *picked) = (t, 0);
            actions.push(Action::Redraw);
        }
        left = r.right + 7.0;
    }
    let top = MARGIN + FIELD + TABS;
    if found.is_empty() {
        let hint = match (query.trim().is_empty(), *tab) {
            (true, Tab::Files) => "Escribe el nombre de un archivo. Salen los de las carpetas que Windows tiene indexadas.",
            (true, Tab::Web) => "Escribe lo que quieras buscar en la web.",
            (true, _) => "Escribe para buscar.",
            _ if loading => "Cargando tus apps…",
            _ => "Sin resultados aquí.",
        };
        return ui.text(hint, Font::Date, x + 13.0, top + 2.0, w - 40.0, 22.0, look.soft);
    }
    let picked = *picked;
    if query.trim().is_empty() && *tab != Tab::Actions {
        let step = (w - 24.0) / COLUMNS as f32;
        let spot = |i: f32| rect(start + 12.0 + step * i, top + 10.0, step - 4.0, 104.0);
        c.fill(spot(mark), 18.0, look.hover);
        for (i, f) in found.into_iter().enumerate() {
            let Found::App(a) = &f else { continue };
            let r = spot(i as f32);
            if i != picked && ui.over(r) {
                c.fill(r, 18.0, look.pill);
            }
            app_picture(c, &look, &a.key, &a.name, rect((r.left + r.right) / 2.0 - 22.0, r.top + 14.0, 44.0, 44.0), 2.0);
            let (first, second) = two_lines(&a.name, |t| c.text_width(t, Font::Date) <= step - 12.0);
            let line = |text: &str, y: f32| c.text(text, Font::Date, Align::Center, rect(r.left + 3.0, r.top + y, step - 10.0, 16.0), look.text);
            line(first, if second.is_empty() { 71.0 } else { 64.0 });
            line(second, 80.0);
            if ui.clicked(r) {
                actions.push(Panel::choose(f));
            }
        }
        return;
    }
    let bottom = top + 8.0 + ROW * found.len() as f32;
    let row = |i: f32| rect(x, top + 8.0 + ROW * i, w - 16.0, ROW - 2.0);
    c.fill(row(mark.min(found.len() as f32 - 1.0)), 16.0, look.hover);
    for (i, f) in found.into_iter().enumerate() {
        let r = row(i as f32);
        if i != picked && ui.over(r) {
            c.fill(r, 16.0, look.pill);
        }
        let tile = rect(r.left + 9.0, r.top + 6.0, 32.0, 32.0);
        let badge = |icon| {
            c.fill(tile, 10.0, look.hover);
            draw_icon(c, icon, tile.left + 16.0, tile.top + 16.0, 17.0, look.text);
        };
        let (title, note, does) = match &f {
            Found::Sum(v) => {
                badge(Icon::Calculator);
                (v.clone(), format!("{} =", query.trim().trim_end_matches('=').trim_end()), "Copiar")
            }
            Found::App(a) => {
                app_picture(c, &look, &a.key, &a.name, tile, 2.0);
                (a.name.clone(), "App".into(), "Abrir")
            }
            Found::File(file) => {
                app_picture(c, &look, &file.path, &file.name, tile, 2.0);
                (file.name.clone(), file.note.clone(), "Abrir")
            }
            Found::Do(_, icon, text) => {
                badge(*icon);
                (text.clone(), "Acción".into(), "Hacer")
            }
            Found::Web(q) => {
                badge(Icon::Globe);
                (format!("Buscar “{q}” en la web"), "Se abre en tu navegador".into(), "Buscar")
            }
        };
        let left = r.left + 52.0;
        let width = r.right - left - 90.0;
        ui.text(&title, Font::Label, left, r.top + 4.0, width, 20.0, look.text);
        ui.text(&note, Font::Date, left, r.top + 22.0, width, 17.0, look.soft);
        if i == picked {
            c.text(does, Font::Date, Align::Right, rect(r.right - 80.0, r.top, 66.0, ROW - 2.0), look.soft);
        }
        if ui.clicked_right(r)
            && let Found::File(file) = &f
        {
            actions.push(Action::Reveal(file.path.clone().into()));
        }
        if ui.clicked(r) {
            actions.push(Panel::choose(f));
        }
    }
    let hint = if loading { "Cargando tus apps…" } else { "↑↓ elegir  ·  Tab cambiar de sección  ·  Enter abrir  ·  Clic derecho en un archivo: su carpeta" };
    ui.text(hint, Font::Date, x + 9.0, bottom + 3.0, w - 30.0, 22.0, look.soft);
}

/// Lo que se lee sobre el color de acento.
fn on_accent(look: &Look) -> Color {
    if look.dark { Color(0.05, 0.05, 0.07, 1.0) } else { Color(1.0, 1.0, 1.0, 1.0) }
}

/// Lo que se lee sobre un círculo del color del texto.
fn on_white(look: &Look) -> Color {
    if look.dark { Color(0.07, 0.09, 0.14, 1.0) } else { WHITE }
}

fn month(ui: &Ui, w: f32, h: f32, shift: &mut i32, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 18.0);
    let (today, first) = (shell::today(), shell::first_weekday());
    if ui.input.wheel != 0.0 {
        *shift -= ui.input.wheel.signum() as i32;
    }
    let of = calendar::month(today, *shift);
    ui.text(&format!("{} {}", calendar::MONTHS[of.month as usize - 1], of.year), Font::Title, x, MARGIN + 13.0, 210.0, 30.0, look.text);
    let now = format!("Hoy es {} {} de {}", calendar::DAYS[calendar::weekday(today)].to_lowercase(), today.day, calendar::MONTHS[today.month as usize - 1].to_lowercase());
    ui.text(&now, Font::Date, x, MARGIN + 42.0, 230.0, 18.0, look.soft);
    for (icon, at, by) in [(Icon::Left, 66.0, -1), (Icon::Right, 32.0, 1)] {
        if ui.icon_button(icon, MARGIN + w - at, MARGIN + 30.0, 30.0) {
            *shift += by;
            actions.push(Action::Redraw);
        }
    }
    let step = (w - 28.0) / 7.0;
    let left = MARGIN + 14.0;
    for i in 0..7 {
        c.text(calendar::LETTERS[(first + i) % 7], Font::Date, Align::Center, rect(left + step * i as f32, MARGIN + 72.0, step, 20.0), look.soft);
    }
    for (i, d) in calendar::grid(of, first).into_iter().enumerate() {
        let (cx, cy) = (left + step * ((i % 7) as f32 + 0.5), MARGIN + 96.0 + DAY * ((i / 7) as f32 + 0.5));
        let color = if d == today {
            c.disc(cx, cy, 16.0, look.accent);
            on_accent(&look)
        } else if d.month != of.month {
            look.soft.alpha(0.45)
        } else if calendar::weekday(d) >= 5 {
            look.soft
        } else {
            look.text
        };
        c.text(&d.day.to_string(), if d == today { Font::Label } else { Font::Body }, Align::Center, rect(cx - 20.0, cy - 12.0, 40.0, 24.0), color);
    }
    let foot = MARGIN + h - 44.0;
    if *shift != 0 && ui.button(rect(x - 4.0, foot, 62.0, 30.0), "Hoy") {
        *shift = 0;
        actions.push(Action::Redraw);
    }
    if ui.button(rect(MARGIN + w - 14.0 - 190.0, foot, 190.0, 30.0), "Notificaciones de Windows") {
        actions.push(Action::Notifications);
    }
}

fn weather(ui: &Ui, w: f32, shared: &Shared, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 18.0);
    let Some(city) = &shared.config.city else { return };
    ui.text(&city.name, Font::Time, x, MARGIN + 14.0, w - 90.0, 22.0, look.text);
    if ui.icon_button(Icon::Close, MARGIN + w - 26.0, MARGIN + 25.0, 26.0) {
        actions.push(Action::ClosePanel);
    }
    let Some(now) = &shared.weather else {
        ui.text("Sin conexión con el servicio del clima. Se reintentará en unos minutos.", Font::Body, x, MARGIN + 60.0, w - 36.0, 24.0, look.soft);
        return;
    };
    draw_sky(c, now.sky, now.day, x + 26.0, MARGIN + 75.0, 50.0, &look);
    let big = format!("{}°", now.degrees);
    ui.text(&big, Font::Big, x + 66.0, MARGIN + 48.0, 120.0, 54.0, look.text);
    let left = x + 80.0 + c.text_width(&big, Font::Big);
    ui.text(&format!("{}  ·  Máx {}°  Mín {}°", now.text, now.high, now.low), Font::Body, left, MARGIN + 64.0, w - (left - MARGIN) - 12.0, 24.0, look.soft);
    let strip = rect(MARGIN + 14.0, MARGIN + 118.0, w - 28.0, 102.0);
    c.fill(strip, 13.0, look.pill);
    let step = (strip.right - strip.left) / now.hours.len().max(1) as f32;
    for (i, hour) in now.hours.iter().enumerate() {
        let cell = |y: f32, h: f32| rect(strip.left + step * i as f32, strip.top + y, step, h);
        c.text(&hour.label, Font::Date, Align::Center, cell(10.0, 18.0), look.soft);
        draw_sky(c, hour.sky, hour.day, strip.left + step * (i as f32 + 0.5), strip.top + 50.0, 25.0, &look);
        c.text(&format!("{}°", hour.degrees), Font::Label, Align::Center, cell(73.0, 20.0), look.text);
    }
}

/// El título de cada parte de una tarjeta.
fn heading(ui: &Ui, text: &str, y: f32) {
    ui.text(text, Font::Label, MARGIN + 20.0, y, 220.0, 20.0, ui.look.soft);
}

/// Más de estas no caben con comodidad.
const OUTPUTS: usize = 6;
const PLAYING: usize = 6;
const SOUND_ROW: f32 = 44.0;

fn sound_height(outputs: usize, sessions: usize) -> f32 {
    let list = |n: usize| if n == 0 { 0.0 } else { 34.0 + SOUND_ROW * n as f32 + 6.0 };
    96.0 + list(outputs) + list(sessions) + 48.0
}

/// El dibujo que mejor le va a una salida, según su nombre.
fn output_icon(name: &str) -> Icon {
    let name = name.to_lowercase();
    let any = |all: &[&str]| all.iter().any(|w| name.contains(w));
    if any(&["audífono", "audifono", "auricular", "headphone", "headset", "airpods", "buds", "casco"]) {
        Icon::Headphones
    } else if any(&["monitor", "display", "hdmi", "nvidia", "amd high", "tv"]) {
        Icon::Screen
    } else {
        Icon::Speaker(1.0)
    }
}

/// "Altavoces (Realtek Audio)" se lee mejor sin el paréntesis, salvo que haya dos iguales.
fn output_name<'a>(all: &'a [Output], o: &'a Output) -> &'a str {
    let short = |o: &'a Output| o.name.split(" (").next().unwrap_or(&o.name);
    if all.iter().filter(|x| short(x) == short(o)).count() > 1 { &o.name } else { short(o) }
}

fn sound(ui: &Ui, w: f32, shared: &Shared, sessions: &mut [Session], outputs: &[Output], actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 20.0);
    let (right, inner) = (MARGIN + w - 20.0, w - 40.0);
    let rule = |y: f32| c.fill(rect(x, y, inner, 1.0), 0.0, look.hover);
    ui.text("Sonido", Font::Time, x, MARGIN + 14.0, 200.0, 24.0, look.text);

    let audio = &shared.audio;
    let middle = MARGIN + 64.0;
    if ui.icon_button(if audio.muted { Icon::Muted } else { Icon::Speaker(0.0) }, x + 8.0, middle, 28.0) {
        actions.push(Action::Mute);
    }
    let mut v = audio.volume;
    if ui.glide(1, x + 28.0, middle, inner - 62.0, &mut v) {
        actions.push(Action::Volume(v));
    }
    draw_icon(c, Icon::Speaker(1.0), right - 10.0, middle, 17.0, look.soft);

    let mut y = MARGIN + 92.0;
    if !outputs.is_empty() {
        rule(y);
        heading(ui, "Salida", y + 10.0);
        y += 34.0;
        for o in outputs.iter().take(OUTPUTS) {
            let r = rect(MARGIN + 10.0, y, w - 20.0, SOUND_ROW - 2.0);
            if ui.over(r) {
                c.fill(r, 14.0, look.pill);
            }
            let (cx, cy) = (x + 15.0, y + (SOUND_ROW - 2.0) / 2.0);
            c.disc(cx, cy, 15.0, if o.on { look.ring.0 } else { look.hover });
            draw_icon(c, output_icon(&o.name), cx, cy, 15.0, if !o.on { look.text } else if look.rim.is_some() { on_accent(&look) } else { WHITE });
            ui.text(output_name(outputs, o), if o.on { Font::Label } else { Font::Body }, x + 42.0, y, inner - 46.0, SOUND_ROW - 2.0, look.text);
            if ui.clicked(r) && !o.on {
                actions.push(Action::Output(o.clone()));
            }
            y += SOUND_ROW;
        }
        y += 6.0;
    }
    if !sessions.is_empty() {
        rule(y);
        heading(ui, "Apps", y + 10.0);
        y += 34.0;
        for (i, s) in sessions.iter_mut().take(PLAYING).enumerate() {
            let cy = y + (SOUND_ROW - 2.0) / 2.0;
            let tile = rect(x, cy - 15.0, 30.0, 30.0);
            app_picture(c, &look, &s.key, &s.name, tile, 2.0);
            if s.muted || ui.over(tile) {
                c.fill(tile, 8.0, Color(0.0, 0.0, 0.0, 0.55));
                draw_icon(c, if s.muted { Icon::Muted } else { Icon::Speaker(1.0) }, x + 15.0, cy, 15.0, WHITE);
            }
            if ui.clicked(tile) {
                s.toggle_mute();
                actions.push(Action::Redraw);
            }
            let track = 132.0;
            ui.text(&s.name, Font::Body, x + 42.0, y, inner - track - 54.0, SOUND_ROW - 2.0, if s.muted { look.soft } else { look.text });
            let mut v = s.volume;
            if ui.glide(10 + i as u32, right - track, cy, track, &mut v) {
                s.set(v);
                actions.push(Action::Redraw);
            }
            y += SOUND_ROW;
        }
        y += 6.0;
    }
    rule(y);
    let r = rect(MARGIN + 10.0, y + 7.0, w - 20.0, 34.0);
    if ui.over(r) {
        c.fill(r, 12.0, look.pill);
    }
    ui.text("Ajustes de sonido…", Font::Body, x, r.top, inner, 34.0, look.text);
    if ui.clicked(r) {
        actions.push(Action::Launch("ms-settings:sound".into()));
    }
}

const GRID: f32 = 344.0;
const GRID_ROW: f32 = 84.0;
const GRID_LINE: f32 = 42.0;

/// Los botones del panel en cuadrícula: lo que esta PC no tiene no ocupa sitio, y compartir va siempre.
fn grid_buttons(shared: &Shared) -> Vec<Quick> {
    let here = |q: &Quick| *q != Quick::Share && !shared.quick.missing(*q);
    shared.config.quick.iter().copied().filter(here).chain([Quick::Share]).collect()
}

fn grid_height(shared: &Shared) -> f32 {
    let lines = 1.0 + shared.brightness.is_some() as u8 as f32;
    50.0 + GRID_ROW * grid_buttons(shared).len().div_ceil(3) as f32 + GRID_LINE * lines + 14.0
}

/// Los ajustes rápidos de siempre: una tarjeta, botones en cuadrícula con su nombre debajo y el volumen al final.
fn grid(ui: &Ui, w: f32, shared: &Shared, actions: &mut Vec<Action>) {
    let (c, look) = (ui.c, ui.look);
    ui.text("Ajustes rápidos", Font::Time, MARGIN + 18.0, MARGIN + 12.0, 220.0, 24.0, look.text);
    if ui.icon_button(Icon::Gear, MARGIN + w - 28.0, MARGIN + 25.0, 28.0) {
        actions.push(Action::EditQuick);
    }
    let gap = 8.0;
    let wide = (w - 32.0 - gap * 2.0) / 3.0;
    let all = grid_buttons(shared);
    for (i, q) in all.iter().enumerate() {
        let on = if *q == Quick::Share { shared.share.is_some() } else { shared.quick.of(*q).unwrap_or(false) };
        let (icon, name, _) = quick::face(*q, on);
        let r = rect(MARGIN + 16.0 + (wide + gap) * (i % 3) as f32, MARGIN + 50.0 + GRID_ROW * (i / 3) as f32, wide, 50.0);
        c.fill(r, 13.0, if on { look.accent } else { look.pill });
        if ui.over(r) {
            c.fill(r, 13.0, look.pill);
        }
        draw_icon(c, icon, (r.left + r.right) / 2.0, r.top + 25.0, 19.0, if on { on_accent(&look) } else { look.text });
        c.text(name, Font::Date, Align::Center, rect(r.left - 4.0, r.bottom + 3.0, wide + 8.0, 18.0), look.text);
        if ui.clicked(r) {
            actions.push(Action::Quick(*q));
        }
        if ui.clicked_right(r)
            && let Some(page) = quick::page(*q)
        {
            actions.push(Action::Launch(page.into()));
        }
    }
    let mut y = MARGIN + 50.0 + GRID_ROW * all.len().div_ceil(3) as f32 + GRID_LINE / 2.0;
    let (left, long) = (MARGIN + 54.0, w - 54.0 - 74.0);
    let percent = |v: f32, y: f32| c.text(&format!("{}%", (v * 100.0).round()), Font::Label, Align::Right, rect(MARGIN + w - 66.0, y - 11.0, 46.0, 22.0), look.text);
    if let Some(mut v) = shared.brightness {
        draw_icon(c, Icon::Sun, MARGIN + 27.0, y, 17.0, look.text);
        if ui.slider(2, left, y, long, &mut v) {
            actions.push(Action::Brightness(v));
        }
        percent(v, y);
        y += GRID_LINE;
    }
    let audio = &shared.audio;
    if ui.icon_button(if audio.muted { Icon::Muted } else { Icon::Speaker(audio.volume) }, MARGIN + 27.0, y, 30.0) {
        actions.push(Action::Mute);
    }
    let mut v = audio.volume;
    if ui.slider(1, left, y, long, &mut v) {
        actions.push(Action::Volume(v));
    }
    percent(v, y);
}

/// Una pieza del panel de control.
#[derive(Clone, Copy, PartialEq)]
enum Module {
    /// Con su nombre al lado.
    Wide(Quick),
    Small(Quick),
    Music,
    Light,
    Sound,
    Edit,
}

const CELL: f32 = 74.0;
const GAP: f32 = 12.0;

/// Las piezas y su sitio, y el alto de todo.
fn modules(shared: &Shared) -> (Vec<(Module, D2D_RECT_F)>, f32) {
    let list = &shared.config.quick;
    // Lo que esta PC no tiene no ocupa sitio.
    let here = |q: &Quick| *q != Quick::Share && !shared.quick.missing(*q);
    let (mut wide, mut small): (Vec<Quick>, Vec<Quick>) = list.iter().copied().filter(here).partition(|q| matches!(q, Quick::Wifi | Quick::Bluetooth));
    wide.push(Quick::Share);
    let mut last = Vec::new();
    for _ in 0..crate::modules::widen(4 + wide.len() * 2, small.len()) {
        // Mejor los que se encienden y apagan: a esos sí les sirve decir cómo están.
        let i = small.iter().rposition(|q| shared.quick.of(*q).is_some()).unwrap_or(small.len() - 1);
        last.insert(0, small.remove(i));
    }
    let mut all: Vec<(Module, (usize, usize))> = vec![];
    // La música se coloca antes para quedar arriba; las cápsulas llenan su izquierda.
    let column = wide.iter().take(1).map(|q| (Module::Wide(*q), (2, 1)));
    all.extend(column);
    all.push((Module::Music, (2, 2)));
    all.extend(wide.iter().skip(1).map(|q| (Module::Wide(*q), (2, 1))));
    all.extend(small.iter().map(|q| (Module::Small(*q), (1, 1))));
    all.extend(last.iter().map(|q| (Module::Wide(*q), (2, 1))));
    if shared.brightness.is_some() {
        all.push((Module::Light, (4, 1)));
    }
    all.push((Module::Sound, (4, 1)));
    let (at, rows) = crate::modules::pack(&all.iter().map(|m| m.1).collect::<Vec<_>>());
    let span = |n: usize| n as f32 * (CELL + GAP) - GAP;
    let mut out: Vec<_> = all.iter().zip(at).map(|((m, (w, h)), (col, row))| (*m, rect(MARGIN + col as f32 * (CELL + GAP), MARGIN + row as f32 * (CELL + GAP), span(*w), span(*h)))).collect();
    let top = span(rows) + GAP;
    out.push((Module::Edit, rect(MARGIN + CONTROL / 2.0 - 84.0, MARGIN + top, 168.0, 34.0)));
    (out, top + 34.0)
}

fn module_radius(m: Module) -> f32 {
    match m {
        Module::Music => 30.0,
        Module::Light | Module::Sound => 26.0,
        Module::Edit => 17.0,
        _ => CELL / 2.0,
    }
}

fn control(ui: &Ui, shared: &Shared, all: &[(Module, D2D_RECT_F)], actions: &mut Vec<Action>) {
    let (c, look) = (ui.c, ui.look);
    let on_ink = on_white(&look);
    let mut hint = None;
    let press = |q: Quick, r, actions: &mut Vec<Action>| {
        if ui.clicked(r) {
            actions.push(Action::Quick(q));
        }
        if ui.clicked_right(r)
            && let Some(page) = quick::page(q)
        {
            actions.push(Action::Launch(page.into()));
        }
    };
    let state = |q: Quick| if q == Quick::Share { shared.share.is_some() } else { shared.quick.of(q).unwrap_or(false) };
    for (m, r) in all {
        let (r, middle) = (*r, (r.top + r.bottom) / 2.0);
        let glow = |by: f32| {
            if ui.over(r) {
                c.fill(r, module_radius(*m), look.pill);
                c.fill(grow(r, by), module_radius(*m), look.pill);
            }
        };
        match *m {
            Module::Wide(q) => {
                glow(0.0);
                let on = state(q);
                let (icon, name, _) = quick::face(q, on);
                // Al lado del círculo caben pocas letras.
                let name = match q {
                    Quick::Dark => "Oscuro",
                    Quick::Awake => "Despierta",
                    Quick::Game => "Juego",
                    _ => name,
                };
                let cx = r.left + CELL / 2.0;
                c.disc(cx, middle, 24.0, if on { look.text } else { look.hover });
                draw_icon(c, icon, cx, middle, 21.0, if on { on_ink } else { look.text });
                let note = match q {
                    Quick::Share if on => "Abierto",
                    Quick::Share => "Con tu teléfono",
                    _ if shared.quick.of(q).is_none() => "",
                    _ if on => "Encendido",
                    _ => "Apagado",
                };
                let (left, width) = (r.left + CELL - 5.0, r.right - r.left - CELL - 4.0);
                if note.is_empty() {
                    ui.text(name, Font::Label, left, r.top, width, CELL, look.text);
                } else {
                    ui.text(name, Font::Label, left, middle - 19.0, width, 20.0, look.text);
                    ui.text(note, Font::Date, left, middle + 1.0, width, 18.0, look.soft);
                }
                press(q, r, actions);
            }
            Module::Small(q) => {
                let on = state(q);
                let (icon, name, _) = quick::face(q, on);
                let cx = (r.left + r.right) / 2.0;
                if on {
                    c.disc(cx, middle, CELL / 2.0, look.text);
                } else {
                    glow(0.0);
                }
                draw_icon(c, icon, cx, middle, 27.0, if on { on_ink } else { look.text });
                if ui.over(r) {
                    hint = Some(name);
                }
                press(q, r, actions);
            }
            Module::Music => {
                let track = shared.track.as_ref();
                let left = r.left + 16.0;
                let width = r.right - r.left - 32.0;
                match track {
                    Some(t) => {
                        cover(c, &look, t, rect(left, r.top + 16.0, 46.0, 46.0), 11.0);
                        ui.text(&t.title, Font::Label, left, r.top + 69.0, width, 19.0, look.text);
                        ui.text(&t.artist, Font::Date, left, r.top + 87.0, width, 17.0, look.soft);
                    }
                    None => {
                        c.fill(rect(left, r.top + 16.0, 46.0, 46.0), 11.0, look.pill);
                        draw_icon(c, Icon::Note, left + 23.0, r.top + 39.0, 20.0, look.soft);
                        ui.text("Nada sonando", Font::Label, left, r.top + 74.0, width, 20.0, look.soft);
                    }
                }
                let playing = track.is_some_and(|t| t.playing);
                for (i, (icon, does)) in [(Icon::Previous, Command::Previous), (if playing { Icon::Pause } else { Icon::Play }, Command::Toggle), (Icon::Next, Command::Next)].into_iter().enumerate() {
                    let (cx, cy) = ((r.left + r.right) / 2.0 + 46.0 * (i as f32 - 1.0), r.bottom - 28.0);
                    if track.is_none() {
                        draw_icon(c, icon, cx, cy, 18.0, look.soft.alpha(0.35));
                    } else if ui.icon_button(icon, cx, cy, 36.0) {
                        actions.push(Action::Media(does));
                    }
                }
                let open = rect(r.left, r.top, r.right - r.left, r.bottom - r.top - 50.0);
                if track.is_some() && ui.over(open) {
                    hint = Some("Abrir reproductor");
                    if ui.clicked(open) {
                        actions.push(Action::Player);
                    }
                }
            }
            Module::Light | Module::Sound => {
                let sound = *m == Module::Sound;
                let left = r.left + 18.0;
                ui.text(if sound { "Sonido" } else { "Pantalla" }, Font::Label, left, r.top + 9.0, 160.0, 20.0, look.text);
                let y = r.top + 49.0;
                let end = r.right - if sound { 62.0 } else { 18.0 };
                let audio = &shared.audio;
                if sound {
                    if ui.icon_button(if audio.muted { Icon::Muted } else { Icon::Speaker(0.0) }, left + 8.0, y, 28.0) {
                        actions.push(Action::Mute);
                    }
                    draw_icon(c, Icon::Speaker(1.0), end - 9.0, y, 16.0, look.soft);
                    let knob = rect(r.right - 53.0, middle - 20.0, 40.0, 40.0);
                    c.disc(r.right - 33.0, middle, 20.0, if ui.over(knob) { look.edge.alpha(0.3) } else { look.hover });
                    draw_icon(c, output_icon(audio.device_name()), r.right - 33.0, middle, 18.0, look.text);
                    if ui.over(knob) {
                        hint = Some("Salida y apps");
                    }
                    if ui.clicked(knob) {
                        actions.push(Action::Part(Part::Volume));
                    }
                } else {
                    draw_icon(c, Icon::Sun, left + 8.0, y, 13.0, look.soft);
                    draw_icon(c, Icon::Sun, end - 9.0, y, 19.0, look.soft);
                }
                let mut v = if sound { audio.volume } else { shared.brightness.unwrap_or_default() };
                if ui.glide(if sound { 1 } else { 2 }, left + 26.0, y, end - left - 52.0, &mut v) {
                    actions.push(if sound { Action::Volume(v) } else { Action::Brightness(v) });
                }
            }
            Module::Edit => {
                glow(0.0);
                c.text(hint.unwrap_or("Editar controles"), Font::Label, Align::Center, r, look.text);
                if ui.clicked(r) {
                    actions.push(Action::EditQuick);
                }
            }
        }
    }
}

const SHARE: f32 = 320.0;
const QR: f32 = 236.0;

fn share_height(shared: &Shared) -> f32 {
    match &shared.share {
        Some(s) => 60.0 + QR + 66.0 + if s.offers.is_empty() { 0.0 } else { 30.0 + 24.0 * s.offers.len().min(4) as f32 } + 58.0,
        None => 150.0,
    }
}

fn share(ui: &Ui, w: f32, h: f32, scale: f32, shared: &Shared, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 20.0);
    let inner = w - 40.0;
    ui.text("Compartir", Font::Time, x, MARGIN + 14.0, 200.0, 24.0, look.text);
    if ui.icon_button(Icon::Close, MARGIN + w - 26.0, MARGIN + 26.0, 26.0) {
        actions.push(Action::ClosePanel);
    }
    let Some(s) = &shared.share else {
        for (i, line) in ["No pude abrir la conexión.", "Revisa que esta PC esté conectada a tu red."].into_iter().enumerate() {
            ui.text(line, Font::Body, x, MARGIN + 54.0 + 22.0 * i as f32, inner, 22.0, look.soft);
        }
        return;
    };
    // El código, siempre negro sobre blanco y con cada cuadro en píxeles enteros: así lo lee cualquier cámara.
    let tile = rect(MARGIN + (w - QR) / 2.0, MARGIN + 50.0, QR, QR);
    c.fill(tile, 20.0, WHITE);
    let n = s.code.size();
    let step = ((QR - 40.0) * scale / n as f32).floor().max(1.0) / scale;
    let snap = |v: f32| (v * scale).round() / scale;
    let (left, top) = (snap(tile.left + (QR - step * n as f32) / 2.0), snap(tile.top + (QR - step * n as f32) / 2.0));
    for row in 0..n {
        let mut col = 0;
        while col < n {
            let from = col;
            while col < n && s.code.get_module(col, row) {
                col += 1;
            }
            if col > from {
                c.fill(rect(left + step * from as f32, top + step * row as f32, step * (col - from) as f32, step), 0.0, Color(0.0, 0.0, 0.0, 1.0));
            }
            col += 1;
        }
    }
    let y = tile.bottom + 14.0;
    let lines = match &s.visitor {
        Some(who) => [who.clone(), "Conectado y cifrado. Lo que mande llega a Descargas.".into()],
        None => ["Escanéalo con la cámara del teléfono".to_string(), "En la misma red. Si Windows pregunta, permítelo.".into()],
    };
    c.text(&lines[0], Font::Label, Align::Center, rect(x, y, inner, 20.0), look.text);
    c.text(&lines[1], Font::Date, Align::Center, rect(MARGIN + 8.0, y + 21.0, w - 16.0, 18.0), look.soft);
    let mut y = y + 52.0;
    if !s.offers.is_empty() {
        c.fill(rect(x, y - 4.0, inner, 1.0), 0.0, look.hover);
        heading(ui, "Listos para el teléfono", y + 4.0);
        y += 28.0;
        let more = s.offers.len().saturating_sub(4);
        for (i, name) in s.offers.iter().take(4).enumerate() {
            let text = if i == 3 && more > 0 { format!("y {} más", more + 1) } else { name.clone() };
            ui.text(&text, Font::Body, x, y + 24.0 * i as f32, inner, 22.0, look.text);
        }
    }
    let foot = MARGIN + h - 46.0;
    let half = (inner - 8.0) / 2.0;
    for (i, (label, action)) in [("Enviar archivos", Action::ShareFiles), ("Terminar", Action::ShareEnd)].into_iter().enumerate() {
        let r = rect(x + (half + 8.0) * i as f32, foot, half, 32.0);
        c.fill(r, 16.0, if ui.over(r) { look.hover } else { look.pill });
        c.text(label, Font::Label, Align::Center, r, look.text);
        if ui.clicked(r) {
            actions.push(action);
        }
    }
}

/// Color del tiempo en los anillos.
const TIME_PANEL: (f32, f32) = (300.0, 372.0);
const RING: f32 = 92.0;

/// Los minutos que marca un punto alrededor de un centro, como en un reloj de una hora.
fn minutes_at(x: f32, y: f32) -> f32 {
    let turn = (x.atan2(-y) / std::f32::consts::TAU).rem_euclid(1.0);
    (turn * 60.0).round().max(1.0)
}

fn countdown(ui: &Ui, shared: &Shared, minutes: &mut f32, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 20.0);
    let (w, _) = TIME_PANEL;
    ui.text("Temporizador", Font::Time, x, MARGIN + 14.0, 200.0, 24.0, look.text);
    let (cx, cy) = (MARGIN + w / 2.0, MARGIN + 156.0);
    let now = std::time::Instant::now();
    let center = |big: &str, note: &str| {
        c.text(big, Font::Big, Align::Center, rect(cx - 74.0, cy - 30.0, 148.0, 50.0), look.text);
        c.text(note, Font::Date, Align::Center, rect(cx - 60.0, cy + 20.0, 120.0, 18.0), look.soft);
    };
    let chip = |r: D2D_RECT_F, label: &str, strong: bool| {
        c.fill(r, (r.bottom - r.top) / 2.0, if strong { look.text } else if ui.over(r) { look.hover } else { look.pill });
        c.text(label, Font::Label, Align::Center, r, if strong { on_white(&look) } else { look.text });
        ui.clicked(r)
    };
    let inner = w - 40.0;
    if let Some(t) = shared.timer.filter(|t| !t.rang) {
        gauge(c, cx, cy, RING, 20.0, t.fraction(now), if t.paused() { QUIET } else { TIME });
        center(&timer::text(t.left(now)), if t.paused() { "En pausa" } else { "Restante" });
        let third = (inner - 16.0) / 3.0;
        let labels = [(if t.paused() { "Seguir" } else { "Pausa" }, TimerDoes::Toggle), ("+1 min", TimerDoes::Add), ("Cancelar", TimerDoes::Cancel)];
        for (i, (label, does)) in labels.into_iter().enumerate() {
            if chip(rect(x + (third + 8.0) * i as f32, MARGIN + 312.0, third, 38.0), label, i == 0) {
                actions.push(Action::Timer(does));
            }
        }
        return;
    }
    // Se pone girando el anillo, con la rueda o con los tiempos de siempre.
    if ui.input.pressed
        && let Some((mx, my)) = ui.input.at
        && (RING - 26.0..RING + 26.0).contains(&((mx - cx).hypot(my - cy)))
    {
        ui.held.set(5);
    }
    if ui.held.get() == 5
        && let Some((mx, my)) = ui.input.at
    {
        *minutes = minutes_at(mx - cx, my - cy);
    } else if ui.input.wheel != 0.0 {
        *minutes = (*minutes + ui.input.wheel.signum()).clamp(1.0, 180.0);
    }
    gauge(c, cx, cy, RING, 20.0, (*minutes / 60.0).min(1.0), TIME);
    center(&timer::text(Duration::from_secs(*minutes as u64 * 60)), "Gira el anillo");
    let fifth = (inner - 24.0) / 5.0;
    for (i, m) in [5, 10, 15, 25, 45].into_iter().enumerate() {
        if chip(rect(x + (fifth + 6.0) * i as f32, MARGIN + 272.0, fifth, 30.0), &m.to_string(), false) {
            *minutes = m as f32;
            actions.push(Action::Redraw);
        }
    }
    if chip(rect(x, MARGIN + 312.0, inner, 38.0), "Empezar", true) {
        actions.push(Action::Timer(TimerDoes::Start(*minutes as u32)));
    }
}

/// Cuánto hay que mantener pulsado, en segundos.
pub const HOLD: f32 = 0.9;
const POWER: (f32, f32) = (416.0, 138.0);
const POWERS: [(PowerDoes, Icon, &str); 5] = [
    (PowerDoes::Lock, Icon::Lock, "Bloquear"),
    (PowerDoes::Sleep, Icon::Moon, "Suspender"),
    (PowerDoes::Leave, Icon::Leave, "Cerrar sesión"),
    (PowerDoes::Restart, Icon::Restart, "Reiniciar"),
    (PowerDoes::Off, Icon::Power, "Apagar"),
];

fn power(ui: &Ui, progress: &mut f32, actions: &mut Vec<Action>) {
    let (c, look) = (ui.c, ui.look);
    let step = (POWER.0 - 16.0) / POWERS.len() as f32;
    let mut held = false;
    for (i, (does, icon, name)) in POWERS.into_iter().enumerate() {
        let (cx, cy) = (MARGIN + 8.0 + step * (i as f32 + 0.5), MARGIN + 48.0);
        let r = rect(cx - 30.0, cy - 30.0, 60.0, 60.0);
        let id = 40 + i as u32;
        if ui.clicked(r) {
            if does == PowerDoes::Lock {
                actions.push(Action::Power(does));
            } else {
                *progress = 0.0;
                ui.held.set(id);
            }
        }
        let mine = ui.held.get() == id;
        if mine && !inside(r, ui.input.at) {
            // Salirse es arrepentirse.
            ui.held.set(0);
        }
        let mine = ui.held.get() == id;
        held |= mine;
        c.disc(cx, cy, 27.0, if ui.over(r) || mine { look.hover } else { look.pill });
        draw_icon(c, icon, cx, cy, 22.0, look.text);
        if mine {
            gauge(c, cx, cy, 28.0, 5.0, *progress, if does == PowerDoes::Off { STOP } else { ui.look.ring });
            if *progress >= 1.0 {
                ui.held.set(0);
                actions.push(Action::Power(does));
            }
        }
        c.text(name, Font::Date, Align::Center, rect(cx - step / 2.0, cy + 34.0, step, 18.0), look.text);
    }
    if !held {
        *progress = 0.0;
    }
    c.text("Mantén pulsado para confirmar", Font::Date, Align::Center, rect(MARGIN, MARGIN + POWER.1 - 30.0, POWER.0, 18.0), look.soft);
}

const PLAYER: (f32, f32) = (316.0, 470.0);

fn player(ui: &Ui, shared: &Shared, actions: &mut Vec<Action>) {
    let look = shared.look_for_music;
    let ui = &Ui { c: ui.c, look, input: ui.input, held: ui.held };
    let c = ui.c;
    let (w, h) = PLAYER;
    if shared.config.music_aura && shared.aura.is_some() {
        backdrop(c, shared, rect(MARGIN, MARGIN, w, h), 24.0, if look.shine > 0.0 { 0.62 } else { 1.0 }, look.panel);
    } else {
        c.fill(rect(MARGIN, MARGIN, w, h), 24.0, look.panel);
    }
    let (x, inner) = (MARGIN + 24.0, w - 48.0);
    let Some(t) = &shared.track else {
        return c.text("Nada sonando", Font::Time, Align::Center, rect(MARGIN, MARGIN, w, h), look.soft);
    };
    cover(c, &look, t, rect(x, MARGIN + 24.0, inner, inner), 20.0);
    let y = MARGIN + 24.0 + inner + 14.0;
    ui.text(&t.title, Font::Title, x, y, inner - 30.0, 28.0, look.text);
    ui.text(&t.artist, Font::Body, x, y + 27.0, inner - 30.0, 20.0, look.soft);
    if t.playing && shared.config.music_waves {
        waves(c, &shared.levels, x + inner - 20.0, y + 24.0, 24.0, look.text);
    }
    let line = rect(x, y + 60.0, inner, 5.0);
    if let (Some(p), Some((now, end))) = (t.progress(), t.times()) {
        c.fill(line, 2.5, look.hover);
        c.fill(rect(x, line.top, (inner * p).max(5.0), 5.0), 2.5, look.text);
        ui.text(&now, Font::Date, x, line.top + 8.0, 60.0, 16.0, look.soft);
        c.text(&end, Font::Date, Align::Right, rect(x + inner - 60.0, line.top + 8.0, 60.0, 16.0), look.soft);
        if ui.clicked(grow(line, 7.0))
            && let Some((mx, _)) = ui.input.at
        {
            actions.push(Action::Media(Command::Seek(((mx - x) / inner).clamp(0.0, 1.0))));
        }
    }
    let y = y + 104.0;
    let middle = MARGIN + w / 2.0;
    for (icon, at, size, does) in [(Icon::Previous, -62.0, 42.0, Command::Previous), (if t.playing { Icon::Pause } else { Icon::Play }, 0.0, 54.0, Command::Toggle), (Icon::Next, 62.0, 42.0, Command::Next)] {
        if ui.icon_button(icon, middle + at, y, size) {
            actions.push(Action::Media(does));
        }
    }
    if ui.input.wheel != 0.0 {
        actions.push(Action::Volume(shared.audio.volume + ui.input.wheel * 0.04));
    }
}

fn tray_icons(ui: &Ui, w: f32, h: f32, scale: f32, actions: &mut Vec<Action>) {
    let (c, look) = (ui.c, ui.look);
    let mut label = String::from("Iconos ocultos");
    let mut none = true;
    tray::with_icons(|all| {
        for (i, icon) in all.iter().filter(|i| i.visible()).enumerate() {
            let Some(picture) = &icon.picture else { continue };
            none = false;
            let r = rect(MARGIN + 12.0 + TRAY_CELL * (i % TRAY_COLUMNS) as f32, MARGIN + 12.0 + TRAY_CELL * (i / TRAY_COLUMNS) as f32, TRAY_CELL, TRAY_CELL);
            if ui.over(r) {
                c.fill(grow(r, -2.0), 11.0, look.hover);
                if !icon.tip.is_empty() {
                    label.clone_from(&icon.tip);
                }
            }
            // A su tamaño exacto en píxeles se ve nítido; los grandes se reducen.
            let size = (picture.width as f32 / scale).clamp(16.0, 22.0);
            let (x, y) = (((r.left + r.right - size) / 2.0 * scale).round() / scale, ((r.top + r.bottom - size) / 2.0 * scale).round() / scale);
            if let Some(b) = c.cached_last(&format!("{}-{}:", icon.window, icon.id), icon.stamp, || Some(picture.clone())) {
                c.image(&b, rect(x, y, size, size), 1.0);
            }
            if ui.clicked(r) {
                actions.push(Action::Tray(icon.window, icon.id, Click::Left));
            }
            if ui.clicked_right(r) {
                actions.push(Action::Tray(icon.window, icon.id, Click::Right));
            }
        }
    });
    if none {
        c.text("Ningún programa tiene iconos aquí", Font::Date, Align::Center, rect(MARGIN, MARGIN + 22.0, w, 24.0), look.soft);
    }
    c.fill(rect(MARGIN + 14.0, MARGIN + h - 34.0, w - 28.0, 1.0), 0.0, look.hover);
    c.text(&label, Font::Date, Align::Center, rect(MARGIN + 12.0, MARGIN + h - 31.0, w - 24.0, 26.0), look.soft);
}

fn limits(u: &Usage) -> Vec<(String, Limit)> {
    let own = [("Sesión de 5 horas", u.session), ("Semana", u.week)];
    own.into_iter().filter_map(|(n, l)| Some((n.to_string(), l?))).chain(u.others.iter().map(|(n, l)| (format!("Semana, solo {n}"), *l))).collect()
}

fn claude_usage(ui: &Ui, w: f32, h: f32, shared: &Shared, actions: &mut Vec<Action>) {
    let (c, look, x) = (ui.c, ui.look, MARGIN + 18.0);
    let (right, foot) = (MARGIN + w - 18.0, MARGIN + h - 42.0);
    ui.text("Uso de Claude", Font::Time, x, MARGIN + 14.0, 200.0, 22.0, look.text);
    if ui.icon_button(Icon::Close, MARGIN + w - 26.0, MARGIN + 25.0, 26.0) {
        actions.push(Action::ClosePanel);
    }
    let now = usage::now();
    let lines = match &shared.claude {
        Reading::Known(u) => {
            let u = u.clone().at(now);
            for (i, (name, l)) in limits(&u).into_iter().enumerate() {
                let y = MARGIN + 48.0 + CLAUDE_ROW * i as f32;
                ui.text(&name, Font::Body, x, y, w - 100.0, 20.0, look.text);
                c.text(&format!("{}%", l.percent.round()), Font::Label, Align::Right, rect(right - 60.0, y, 60.0, 20.0), look.text);
                let bar = rect(x, y + 25.0, right - x, 6.0);
                c.fill(bar, 3.0, look.hover);
                if l.percent > 0.0 {
                    c.fill(rect(x, y + 25.0, ((right - x) * l.percent / 100.0).max(6.0), 6.0), 3.0, heat(&look, l.percent));
                }
                let when = l.resets.map_or(String::new(), |t| format!("Se reinicia en {}", usage::span(t - now)));
                ui.text(&when, Font::Date, x, y + 34.0, w - 40.0, 17.0, look.soft);
            }
            let age = if now - u.read_at < 90 { "Actualizado ahora".into() } else { format!("Hace {}", usage::span(now - u.read_at)) };
            ui.text(&age, Font::Date, x, foot, 130.0, 30.0, look.soft);
            [None, None]
        }
        Reading::Loading => [Some("Preguntando a Claude Code…"), None],
        Reading::NoProgram => [Some("No encontré Claude Code en esta PC."), Some("Es de donde sale el dato, con tu propia sesión.")],
        Reading::NoSession => [Some("Claude Code no dio tu uso."), Some("Suele faltar iniciar sesión en Claude Code.")],
    };
    for (i, text) in lines.into_iter().flatten().enumerate() {
        ui.text(text, Font::Body, x, MARGIN + 50.0 + 22.0 * i as f32, w - 30.0, 22.0, look.soft);
    }
    let help = match shared.claude {
        Reading::NoSession => Some(("Iniciar sesión", Action::ClaudeSignIn)),
        Reading::NoProgram => Some(("Cómo instalarlo", Action::Launch("https://code.claude.com/docs/en/setup".into()))),
        _ => None,
    };
    if let Some((label, action)) = help
        && ui.button(rect(x, foot, 120.0, 30.0), label)
    {
        actions.push(action);
    }
    if ui.button(rect(right - 152.0, foot, 72.0, 30.0), "Detalles") {
        actions.push(Action::Launch("https://claude.ai/settings/usage".into()));
    }
    if ui.button(rect(right - 74.0, foot, 74.0, 30.0), if shared.claude_busy { "…" } else { "Actualizar" }) {
        actions.push(Action::ClaudeRefresh);
    }
}
