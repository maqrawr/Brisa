//! El dock: sus apps, sus widgets y cómo se ven.

use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{PCWSTR, Result, w};

use super::draw::{Align, Canvas, Color, Font, Present, grow, rect};
use super::media::Command;
use super::notch::{backdrop, cover, waves};
use super::glass::{Glass, Spot};
use super::panel::{shadow, surface};
use super::claude::Reading;
use super::ui::{Icon, Look, QUIET, TIME, WHITE, draw_icon, draw_sky, gauge, mix};
use super::{Action, Shared, apps, pictures};
use crate::anim::{BOUNCE_SECONDS, Spring, bounce};
use crate::config::{ClaudeLimit, ClaudeStyle, Config, Edge, MusicPlace, Piece};
use crate::layout::{self, Bar, CLOCK, Flow, Layout, MAX_SCALE, Placed, Slot};
use crate::timer;
use crate::usage::{self, Limit};
use crate::pins;

/// Lo que la ventana sobresale de la barra flotante: el icono aumentado que asoma y la etiqueta.
const ABOVE: f32 = 68.0;
/// Lo mismo cuando los iconos no crecen.
const ABOVE_FLAT: f32 = 44.0;
/// Hueco para las etiquetas con la barra a un costado, donde van al lado del icono.
const BESIDE: f32 = 250.0;
/// Hueco extra a cada lado para el aumento y las etiquetas largas.
const SIDE: f32 = 150.0;
const MUSIC: f32 = 262.0;
const MUSIC_LINE: f32 = 250.0;
const MUSIC_TALL: f32 = 76.0;
/// Cuánto hay que mover una app para que sea arrastrar y no un clic tembloroso.
const DRAG: f32 = 7.0;

struct App {
    key: String,
    name: String,
    windows: Vec<HWND>,
    pinned: bool,
    /// 0 = fuera, 1 = dentro: las apps entran y salen creciendo.
    presence: Spring,
    /// Distancia a su casilla: al reordenar, las demás se apartan deslizándose.
    shift: Spring,
    launched: Option<Instant>,
}

/// La app que se está moviendo con el ratón.
struct Drag {
    key: String,
    /// Dónde se pulsó, y a qué distancia de su centro.
    from: f32,
    grab: f32,
    moving: bool,
}

/// La pieza que se está cambiando de sitio, y a qué distancia de su borde se pulsó.
struct Carry {
    piece: Piece,
    from: f32,
    grab: f32,
    moving: bool,
}

impl App {
    fn wanted(&self) -> bool {
        self.pinned || !self.windows.is_empty()
    }
}

/// Cómo caen las medidas de la barra en su ventana. `along` recorre la barra; `deep` se aleja del borde de la pantalla.
#[derive(Clone, Copy)]
struct Plane {
    bar: Bar,
    /// Tamaño de la ventana.
    size: (f32, f32),
    /// Distancia del borde de la pantalla al de la barra: negativa mientras se esconde.
    off: f32,
}

impl Plane {
    fn at(&self, along: f32, length: f32, deep: f32, thick: f32) -> D2D_RECT_F {
        match self.bar.edge {
            Edge::Bottom => rect(along, self.size.1 - deep - thick, length, thick),
            Edge::Top => rect(along, deep, length, thick),
            Edge::Left => rect(deep, along, thick, length),
            Edge::Right => rect(self.size.0 - deep - thick, along, thick, length),
        }
    }

    fn whole(&self, l: &Layout) -> D2D_RECT_F {
        self.at(l.left, l.right - l.left, self.off, self.bar.thick)
    }

    /// El sitio de una pieza, con su aire.
    fn cell(&self, p: &Placed) -> D2D_RECT_F {
        let side = if self.bar.flow() == Flow::Line { 1.0 } else { 3.0 };
        self.at(p.left + side, (p.width - side * 2.0).max(1.0), self.off + self.bar.inset, self.bar.thick - self.bar.inset * 2.0)
    }

    fn length(&self) -> f32 {
        if self.bar.edge.upright() { self.size.1 } else { self.size.0 }
    }
}

fn middle(r: &D2D_RECT_F) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

/// Los botones de la música y su centro. `p` es la casilla entera.
fn music_buttons(flow: Flow, r: &D2D_RECT_F, left: f32) -> [(Command, f32, f32); 3] {
    let all = [Command::Previous, Command::Toggle, Command::Next];
    let (x, y, step) = match flow {
        Flow::Wide => (left + MUSIC - 53.0, r.top + 22.0, 30.0),
        Flow::Line => (left + MUSIC_LINE - 40.0, middle(r).1, 23.0),
        Flow::Tall => (middle(r).0, r.bottom - 12.0, 13.5),
    };
    let mut i = -1.0;
    all.map(|c| {
        let at = x + step * i;
        i += 1.0;
        (c, at, y)
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Start,
    Search,
    App(usize),
    Line,
    Music,
    Tray,
    Claude,
    Weather,
    Volume,
    Control,
    Clock,
    Desktop,
    Timer,
}

impl Part {
    fn piece(self) -> Option<Piece> {
        Some(match self {
            Self::Music => Piece::Music,
            Self::Tray => Piece::Tray,
            Self::Claude => Piece::Claude,
            Self::Weather => Piece::Weather,
            Self::Volume => Piece::Volume,
            Self::Control => Piece::Control,
            Self::Clock => Piece::Clock,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub enum Choice {
    Game,
    Overview,
    Open(usize),
    Pin(usize),
    Close(usize),
    Settings,
    Update,
    Quit,
}

pub struct Dock {
    hwnd: HWND,
    canvas: Canvas,
    pub area: RECT,
    dpi: f32,
    size: f32,
    bar: Bar,
    /// Escala real: pantalla por tamaño elegido, o menos si no cabe todo.
    pub scale: f32,
    apps: Vec<App>,
    windows: apps::Windows,
    active: HWND,
    /// El ratón, a lo largo de la barra.
    pointer: Option<f32>,
    /// El ratón, en la ventana.
    mouse: (f32, f32),
    /// Última posición con el ratón encima: el aumento se desvanece desde ahí.
    last_x: f32,
    zoom: Spring,
    /// 0 = escondido bajo el borde, 1 = a la vista.
    pub shown: Spring,
    music: Spring,
    clock: Clock,
    picture: Vec<(ID2D1Bitmap, u32)>,
    frame: usize,
    /// Texto que sustituye a la etiqueta mientras se gira la rueda.
    note: Option<(Part, String)>,
    animate: bool,
    pub dirty: bool,
    /// Piezas que se animan solas: se redibujan sin tocar el resto.
    touched: Vec<Part>,
    drag: Option<Drag>,
    carry: Option<Carry>,
    /// Distancia de cada pieza a su sitio, para que se deslicen al reordenar.
    slides: [Spring; Piece::ALL.len()],
    /// El orden que eligió el usuario, con las apps cerradas incluidas.
    order: Vec<String>,
    glass: Glass,
}

impl Dock {
    pub fn new(hwnd: HWND, shared: &Shared, area: RECT, dpi: f32) -> Result<Self> {
        let mut dock = Self {
            hwnd,
            canvas: Canvas::new()?,
            area,
            dpi,
            size: shared.config.size,
            bar: Bar::new(shared.config.edge, shared.config.shape),
            scale: dpi,
            apps: Vec::new(),
            windows: Default::default(),
            active: HWND::default(),
            pointer: None,
            mouse: (0.0, 0.0),
            last_x: 0.0,
            zoom: Spring::new(0.0, 420.0, 0.85),
            shown: Spring::new(0.0, 210.0, 0.78),
            music: Spring::new(0.0, 260.0, 0.85),
            clock: clock(shared.config.seconds),
            picture: Vec::new(),
            frame: 0,
            note: None,
            animate: shared.animate,
            dirty: true,
            touched: Vec::new(),
            drag: None,
            carry: None,
            slides: Piece::ALL.map(|_| Spring::new(0.0, 480.0, 1.0)),
            order: Vec::new(),
            glass: Glass::default(),
        };
        let saved = pins::load().unwrap_or_else(|| {
            let found = apps::taskbar_pins();
            let _ = pins::save(&found);
            found
        });
        for key in saved.iter().map(|k| pins::resolve(k)) {
            if !dock.apps.iter().any(|a| pins::same_app(&a.key, &key)) {
                dock.add(key, true);
            }
        }
        dock.order = pins::load_order();
        dock.scan();
        dock.apps.iter_mut().for_each(|a| a.presence.snap());
        dock.load_picture(&shared.config);
        dock.shown.target = 1.0;
        Ok(dock)
    }

    /// Devuelve su posición.
    fn add(&mut self, key: String, pinned: bool) -> usize {
        let mut presence = Spring::new(0.0, 300.0, 0.9);
        presence.target = 1.0;
        let name = apps::display_name(&key);
        let now: Vec<&str> = self.apps.iter().map(|a| a.key.as_str()).collect();
        let at = pins::place(&self.order, &now, &key);
        self.apps.insert(at, App { key, name, windows: Vec::new(), pinned, presence, shift: Spring::new(0.0, 480.0, 1.0), launched: None });
        at
    }

    pub fn load_picture(&mut self, config: &Config) {
        self.picture.clear();
        self.frame = 0;
        self.dirty = true;
        let Some(path) = &config.start_picture else { return };
        let px = |v: f32| (v * self.dpi * self.size).ceil() as u32;
        let frames = pictures::load(path, px(config.start_width), px(44.0)).unwrap_or_default();
        self.picture = frames.iter().filter_map(|f| Some((self.canvas.bitmap(&f.picture).ok()?, f.millis))).collect();
    }

    /// Cuánto dura el fotograma actual del GIF; `None` si no hay nada que animar.
    pub fn frame_time(&self, config: &Config) -> Option<u32> {
        let moving = self.picture.len() > 1 && self.animate && self.shown.target > 0.0;
        (moving && (!config.start_only_hover || self.pointer.is_some())).then(|| self.picture[self.frame].1)
    }

    pub fn next_frame(&mut self) {
        if !self.picture.is_empty() {
            self.frame = (self.frame + 1) % self.picture.len();
            self.touch(Part::Start);
        }
    }

    pub fn touch(&mut self, part: Part) {
        if !self.touched.contains(&part) {
            self.touched.push(part);
        }
    }

    pub fn needs_drawing(&self) -> bool {
        self.dirty || !self.touched.is_empty()
    }

    /// Las apps ancladas, para el buscador.
    pub fn pinned(&self) -> Vec<apps::Installed> {
        self.apps.iter().filter(|a| a.pinned).map(|a| apps::Installed { name: a.name.clone(), key: a.key.clone() }).collect()
    }

    /// Vuelve a mirar qué ventanas hay. Devuelve `true` si cambió la de delante.
    pub fn scan(&mut self) -> bool {
        // Casi todos los avisos son de menús y globos de ayuda de otras apps: si nada cambió, no se redibuja.
        let before = self.open_windows();
        for app in &mut self.apps {
            app.windows.clear();
        }
        for (hwnd, key) in self.windows.scan() {
            let i = self.apps.iter().position(|a| pins::same_app(&a.key, &key)).unwrap_or_else(|| self.add(key, false));
            self.apps[i].windows.push(hwnd);
        }
        for app in &mut self.apps {
            app.presence.target = if app.wanted() { 1.0 } else { 0.0 };
        }
        let active = apps::foreground();
        let front_changed = active != self.active;
        self.dirty |= front_changed || before != self.open_windows();
        self.active = active;
        front_changed
    }

    fn open_windows(&self) -> Vec<(usize, HWND)> {
        self.apps.iter().enumerate().flat_map(|(i, a)| a.windows.iter().map(move |w| (i, *w))).collect()
    }

    pub fn place(&mut self, area: RECT, dpi: f32, shared: &Shared) {
        let changed = (self.dpi, self.size) != (dpi, shared.config.size);
        let bar = Bar::new(shared.config.edge, shared.config.shape);
        if bar != self.bar {
            // El ratón estaba sobre la barra de antes.
            (self.bar, self.pointer, self.zoom.target) = (bar, None, 0.0);
            self.zoom.snap();
            self.cancel_drag();
        }
        (self.area, self.dpi, self.size, self.animate) = (area, dpi, shared.config.size, shared.animate);
        if changed {
            self.canvas.forget_pictures();
        }
        self.dirty = true;
    }

    pub fn refresh_clock(&mut self, seconds: bool) {
        let now = clock(seconds);
        self.dirty |= now != self.clock;
        self.clock = now;
    }

    /// Solo cambia el reloj: se redibuja solo ese trozo.
    pub fn tick_clock(&mut self) {
        let now = clock(true);
        if now != self.clock {
            self.clock = now;
            self.touch(Part::Clock);
        }
    }

    pub fn set_music(&mut self, shared: &Shared) {
        self.music.target = if shared.track.is_some() && shared.config.music_place() == MusicPlace::Dock { 1.0 } else { 0.0 };
        self.dirty = true;
    }

    fn parts(&self, s: &Shared) -> Vec<(Part, Slot)> {
        let c = &s.config;
        let (bar, flow) = (self.bar, self.bar.flow());
        // El largo de cada pieza: con todo, en una línea y apilada.
        let long = |wide: f32, line: f32, tall: f32| match flow {
            Flow::Wide => wide,
            Flow::Line => line,
            Flow::Tall => tall,
        };
        let square = bar.slot + 2.0;
        let mut out = Vec::with_capacity(self.apps.len() + 10);
        let fixed = |part, width| (part, Slot { width, magnifies: false });
        if self.picture.is_empty() {
            out.push((Part::Start, Slot { width: bar.slot, magnifies: true }));
        } else {
            out.push(fixed(Part::Start, long(c.start_width + 8.0, c.start_width * 0.6 + 6.0, square)));
        }
        if c.search {
            out.push(fixed(Part::Search, long(196.0, 32.0, bar.slot)));
        }
        out.extend(self.apps.iter().enumerate().map(|(i, a)| (Part::App(i), Slot { width: bar.slot * a.presence.value.max(0.0), magnifies: true })));
        out.push(fixed(Part::Line, 14.0));
        if let Some(t) = &s.timer {
            let hours = t.total.as_secs() >= 3600;
            out.push(fixed(Part::Timer, long(if hours { 116.0 } else { 100.0 }, if hours { 92.0 } else { 76.0 }, 54.0)));
        }
        let music = self.music.value.max(0.0);
        for piece in &c.order {
            let (part, width) = match piece {
                Piece::Music if music > 0.0 && s.track.is_some() => (Part::Music, long(MUSIC, MUSIC_LINE, MUSIC_TALL) * music),
                Piece::Tray if c.tray => (Part::Tray, long(42.0, 28.0, 34.0)),
                // Quien no usa Claude Code no necesita un hueco vacío en el dock.
                Piece::Claude if c.claude == ClaudeStyle::Hidden || s.claude == Reading::NoProgram => continue,
                Piece::Claude if c.claude == ClaudeStyle::Numbers && matches!(s.claude, Reading::Known(_)) => (Part::Claude, long(120.0, if c.claude_limit == ClaudeLimit::Both { 104.0 } else { 66.0 }, 58.0)),
                Piece::Claude => (Part::Claude, long(54.0, 32.0, 44.0)),
                Piece::Weather if c.weather => (Part::Weather, if s.weather.is_some() { long(92.0, 62.0, 52.0) } else { long(54.0, 32.0, 44.0) }),
                Piece::Volume if c.volume => (Part::Volume, long(54.0, 68.0, 44.0)),
                Piece::Control if c.control => (Part::Control, long(54.0, 32.0, 42.0)),
                Piece::Clock if c.clock => (Part::Clock, long(CLOCK, if c.seconds { 158.0 } else { 136.0 }, if c.seconds { 88.0 } else { 74.0 })),
                _ => continue,
            };
            out.push(fixed(part, width));
        }
        out.push(fixed(Part::Desktop, 16.0));
        out
    }

    /// Cuánto mide la pantalla a lo largo de la barra, en píxeles.
    fn run(&self) -> i32 {
        if self.bar.edge.upright() { self.area.bottom - self.area.top } else { self.area.right - self.area.left }
    }

    /// Largo de la ventana en unidades del dibujo; el centro nunca cambia de sitio.
    fn width(&self, rest: f32) -> f32 {
        if self.bar.floats() { ((rest + SIDE * 2.0) / 64.0).ceil() * 64.0 } else { self.run() as f32 / self.scale }
    }

    fn layout(&self, s: &Shared) -> (Vec<Part>, Layout, f32) {
        let (parts, mut slots): (Vec<Part>, Vec<Slot>) = self.parts(s).into_iter().unzip();
        let width = self.width(layout::rest_width(&slots));
        if !self.bar.floats()
            && let Some(gap) = parts.iter().position(|p| *p == Part::Line)
        {
            // Las apps a un extremo y los datos al otro.
            layout::stretch(&mut slots, gap, width);
        }
        // De extremo a extremo no hay a dónde empujar a los vecinos: los iconos no crecen.
        let grow = if self.bar.floats() { self.zoom.value.max(0.0) * s.config.zoom } else { 0.0 };
        let l = layout::layout(&slots, width / 2.0, self.last_x, grow);
        (parts, l, width)
    }

    /// Lo que la ventana ocupa desde el borde de la pantalla hacia dentro.
    fn deep(&self) -> f32 {
        let out = match (self.bar.edge.upright(), self.bar.floats()) {
            (true, _) => BESIDE + if self.bar.floats() { 30.0 } else { 0.0 },
            (_, true) => ABOVE,
            _ => ABOVE_FLAT,
        };
        self.bar.depth() + out
    }

    fn plane(&self, width: f32) -> Plane {
        let (bar, deep) = (self.bar, self.deep());
        let size = if bar.edge.upright() { (deep, width) } else { (width, deep) };
        Plane { bar, size, off: bar.margin - (1.0 - self.shown.value) * (bar.depth() + 12.0) }
    }

    fn along(&self, (x, y): (f32, f32)) -> f32 {
        if self.bar.edge.upright() { y } else { x }
    }

    /// Lo que hay bajo el ratón, en píxeles de la ventana.
    pub fn hit(&self, s: &Shared, at: (i32, i32)) -> Option<Part> {
        let x = self.along((at.0 as f32, at.1 as f32)) / self.scale;
        let (parts, l, _) = self.layout(s);
        parts.into_iter().zip(l.items).find(|(_, p)| x >= p.left && x < p.left + p.width).map(|(part, _)| part)
    }

    /// El punto de la pantalla a esa distancia del borde, al lado de una pieza.
    fn beside(&self, s: &Shared, part: Part, deep: i32) -> (i32, i32) {
        let (parts, l, width) = self.layout(s);
        let x = parts.iter().position(|p| *p == part).map_or(width / 2.0, |i| l.items[i].center());
        let by = ((x - width / 2.0) * self.scale) as i32;
        let (across, down) = ((self.area.left + self.area.right) / 2 + by, (self.area.top + self.area.bottom) / 2 + by);
        match self.bar.edge {
            Edge::Bottom => (across, self.area.bottom - deep),
            Edge::Top => (across, self.area.top + deep),
            Edge::Left => (self.area.left + deep, down),
            Edge::Right => (self.area.right - deep, down),
        }
    }

    /// Dónde apoya el panel de una pieza: a un paso de la barra, porque su ventana ya trae aire para la sombra.
    pub fn anchor(&self, s: &Shared, part: Part) -> (i32, i32) {
        self.beside(s, part, self.depth() - 4)
    }

    fn depth(&self) -> i32 {
        (self.bar.depth() * self.scale) as i32
    }

    pub fn edge(&self) -> Edge {
        self.bar.edge
    }

    /// La escala de los paneles. A un costado la barra encoge mucho si no cabe todo; ellos no tienen por qué.
    pub fn panel_scale(&self) -> f32 {
        if self.bar.edge.upright() { self.dpi * self.size } else { self.scale }
    }

    /// La pantalla sin la barra, para abrir ahí menús y paneles.
    pub fn room(&self) -> RECT {
        let a = self.area;
        let (left, top, right, bottom) = layout::without((a.left, a.top, a.right, a.bottom), self.bar.edge, self.depth());
        RECT { left, top, right, bottom }
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        let at = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
        let x = at.map(|p| self.along(p));
        let moved = at.is_some_and(|p| p != self.mouse);
        self.mouse = at.unwrap_or(self.mouse);
        if x == self.pointer {
            // A lo ancho solo importan los botones de la música.
            self.dirty |= moved && self.bar.edge.upright();
            return;
        }
        if let Some(x) = x {
            self.last_x = x;
        }
        self.pointer = x;
        self.zoom.target = if x.is_some() { 1.0 } else { 0.0 };
        self.dirty = true;
    }

    pub fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub fn press(&mut self, s: &Shared) {
        let Some(x) = self.pointer else { return };
        let (parts, l, _) = self.layout(s);
        let found = parts.into_iter().zip(l.items).find(|(_, p)| x >= p.left && x < p.left + p.width);
        if let Some((Part::App(i), p)) = found {
            self.drag = Some(Drag { key: self.apps[i].key.clone(), from: x, grab: x - p.center(), moving: false });
        } else if let Some((part, p)) = found
            && let Some(piece) = part.piece()
        {
            self.carry = Some(Carry { piece, from: x, grab: x - p.left, moving: false });
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moving) || self.carry.as_ref().is_some_and(|c| c.moving)
    }

    pub fn cancel_drag(&mut self) {
        self.dirty |= self.drag.take().is_some() | self.carry.take().is_some();
    }

    /// Con el botón pulsado, la app sigue al ratón y las demás le hacen sitio.
    pub fn drag(&mut self, s: &Shared) {
        let (Some(x), Some(d)) = (self.pointer, &mut self.drag) else { return };
        if !d.moving && (x - d.from).abs() < DRAG {
            return;
        }
        d.moving = true;
        let wanted = x - d.grab;
        let Some(from) = self.apps.iter().position(|a| a.key == d.key) else { return self.cancel_drag() };
        self.zoom.target = 0.0;
        self.dirty = true;
        let (parts, l, _) = self.layout(s);
        let slots = parts.iter().zip(&l.items).filter_map(|(part, p)| if let Part::App(i) = part { Some((*i, (p.center() - wanted).abs())) } else { None });
        let Some((to, _)) = slots.min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
        if to != from {
            let app = self.apps.remove(from);
            self.apps.insert(to, app);
            let (moved, by) = if to > from { (from..to, self.bar.slot) } else { (to + 1..from + 1, -self.bar.slot) };
            for a in &mut self.apps[moved] {
                a.shift.value += by;
            }
        }
    }

    /// Lo mismo con una pieza. Devuelve el orden nuevo si pasó por encima de otra.
    pub fn carry(&mut self, s: &Shared) -> Option<Vec<Piece>> {
        let (x, c) = (self.pointer?, self.carry.as_mut()?);
        if !c.moving && (x - c.from).abs() < DRAG {
            return None;
        }
        c.moving = true;
        let (piece, left) = (c.piece, x - c.grab);
        self.zoom.target = 0.0;
        self.dirty = true;
        let (parts, l, _) = self.layout(s);
        let all: Vec<(Piece, layout::Placed)> = parts.iter().zip(&l.items).filter_map(|(part, p)| Some((part.piece()?, *p))).collect();
        let at = all.iter().position(|(p, _)| *p == piece)?;
        let width = all[at].1.width;
        // Cambia de sitio cuando su borde pasa del centro de la vecina.
        let (other, after) = match (at.checked_sub(1).map(|i| all[i]), all.get(at + 1)) {
            (Some((p, r)), _) if left < r.center() => (p, false),
            (_, Some((p, r))) if left + width > r.center() => (*p, true),
            _ => return None,
        };
        let mut order: Vec<Piece> = s.config.order.iter().copied().filter(|p| *p != piece).collect();
        let to = order.iter().position(|p| *p == other)? + after as usize;
        order.insert(to, piece);
        self.slides[other as usize].value += if after { width } else { -width };
        Some(order)
    }

    /// Suelta la pieza. `false` si no se había movido.
    pub fn drop_piece(&mut self, s: &Shared) -> bool {
        let Some(c) = self.carry.take().filter(|c| c.moving) else { return false };
        self.dirty = true;
        let (parts, l, _) = self.layout(s);
        if let (Some(x), Some((_, p))) = (self.pointer, parts.iter().zip(&l.items).find(|(part, _)| part.piece() == Some(c.piece))) {
            self.slides[c.piece as usize].value = x - c.grab - p.left;
        }
        true
    }

    /// Una app abierta: su clave, su nombre, sus ventanas y dónde está.
    pub fn open_app(&self, part: Part) -> Option<(&str, &str, &[HWND])> {
        let Part::App(i) = part else { return None };
        let a = self.apps.get(i)?;
        (!a.windows.is_empty()).then_some((a.key.as_str(), a.name.as_str(), a.windows.as_slice()))
    }

    pub fn part_of(&self, key: &str) -> Option<Part> {
        self.apps.iter().position(|a| a.key == key).map(Part::App)
    }

    /// Todas las ventanas de este escritorio, de delante hacia atrás.
    pub fn all_windows(&mut self) -> Vec<(HWND, String)> {
        self.windows.scan()
    }

    /// Junto a un icono con todo su aumento.
    pub fn above_icons(&self, s: &Shared, part: Part) -> (i32, i32) {
        let (bar, zoom) = (self.bar, if self.bar.floats() { s.config.zoom } else { 0.0 });
        let grown = bar.icon * (1.0 + (MAX_SCALE - 1.0) * zoom);
        let deep = bar.margin + bar.thick.max((bar.thick - bar.icon) / 2.0 + grown) + 4.0;
        self.beside(s, part, (deep * self.scale) as i32)
    }

    /// Suelta la app donde está. `false` si no se había movido: entonces era un clic.
    pub fn drop_app(&mut self, s: &Shared) -> bool {
        let Some(d) = self.drag.take().filter(|d| d.moving) else { return false };
        self.dirty = true;
        let (parts, l, _) = self.layout(s);
        if let (Some(i), Some(x)) = (self.apps.iter().position(|a| a.key == d.key), self.pointer)
            && let Some((_, p)) = parts.iter().zip(&l.items).find(|(part, _)| **part == Part::App(i))
        {
            self.apps[i].shift.value = x - d.grab - p.center();
        }
        self.save_order();
        true
    }

    fn save_order(&mut self) {
        let mut all: Vec<String> = self.apps.iter().map(|a| a.key.clone()).collect();
        // Las que ahora están cerradas conservan su sitio entre las demás.
        for key in &self.order {
            if all.len() < 200 && !all.iter().any(|k| pins::same_app(k, key)) {
                let now: Vec<&str> = all.iter().map(String::as_str).collect();
                all.insert(pins::place(&self.order, &now, key), key.clone());
            }
        }
        self.order = all;
        let _ = pins::save_order(&self.order);
        self.save_pins();
    }

    /// Ancla una carpeta, un archivo o un programa. Si ya estaba, no lo repite.
    pub fn pin(&mut self, path: String) {
        let i = self.apps.iter().position(|a| pins::same_app(&a.key, &path)).unwrap_or_else(|| self.add(path, true));
        self.apps[i].pinned = true;
        self.save_order();
        self.scan();
        self.dirty = true;
    }

    fn save_pins(&self) {
        let list: Vec<String> = self.apps.iter().filter(|a| a.pinned).map(|a| a.key.clone()).collect();
        let _ = pins::save(&list);
    }

    pub fn note(&mut self, part: Part, text: String) {
        self.note = Some((part, text));
        self.dirty = true;
    }

    pub fn click(&mut self, s: &Shared, at: (i32, i32)) -> Option<Action> {
        let part = self.hit(s, at)?;
        match part {
            Part::App(i) => {
                let app = &self.apps[i];
                match app.windows.as_slice() {
                    [] => self.launch(i),
                    [only] if *only == apps::foreground() => apps::minimize(*only),
                    [first, .., last] if *first == apps::foreground() => apps::activate(*last),
                    [first, ..] => apps::activate(*first),
                }
                None
            }
            Part::Music => {
                let (parts, l, width) = self.layout(s);
                let p = &l.items[parts.iter().position(|p| *p == Part::Music)?];
                let (x, y) = (at.0 as f32 / self.scale, at.1 as f32 / self.scale);
                let flow = self.bar.flow();
                let found = music_buttons(flow, &self.plane(width).cell(p), p.left).into_iter().find(|b| over_button(flow, b, (x, y)));
                Some(match found {
                    Some((command, ..)) => Action::Media(command),
                    // Arriba el notch no tiene sitio: la canción se abre en grande.
                    None if self.bar.edge == Edge::Top => Action::Player,
                    None => Action::Music(MusicPlace::Notch),
                })
            }
            Part::Line => None,
            other => Some(Action::Part(other)),
        }
    }

    /// Clic central: otra ventana de la misma app.
    pub fn open_new(&mut self, s: &Shared, at: (i32, i32)) {
        if let Some(Part::App(i)) = self.hit(s, at) {
            self.launch(i);
        }
    }

    fn launch(&mut self, i: usize) {
        apps::launch(&pins::resolve(&self.apps[i].key));
        if self.animate {
            self.apps[i].launched = Some(Instant::now());
            self.dirty = true;
        }
    }

    /// El programa de una app abierta, para encontrar su volumen.
    pub fn program(&self, i: usize) -> Option<(String, String)> {
        let app = self.apps.get(i)?;
        Some((apps::window_program(*app.windows.first()?)?, app.name.clone()))
    }

    pub fn menu_at(&self, s: &Shared, at: (i32, i32)) -> Vec<Option<(Choice, String)>> {
        let mut items = Vec::new();
        if let Some(Part::App(i)) = self.hit(s, at) {
            let app = &self.apps[i];
            items.push(Some((Choice::Open(i), if app.windows.is_empty() { "Abrir" } else { "Abrir otra ventana" }.into())));
            items.push(Some((Choice::Pin(i), if app.pinned { "Desanclar de Brisa" } else { "Anclar a Brisa" }.into())));
            match app.windows.len() {
                0 => {}
                1 => items.push(Some((Choice::Close(i), "Cerrar ventana".into()))),
                n => items.push(Some((Choice::Close(i), format!("Cerrar las {n} ventanas")))),
            }
            items.push(None);
        }
        items.push(Some((Choice::Overview, "Ver todas las ventanas".into())));
        items.push(Some((Choice::Game, if s.config.game { "Quitar el modo juego" } else { "Activar el modo juego" }.into())));
        items.push(Some((Choice::Settings, "Ajustes de Brisa".into())));
        if let Some(v) = &s.newer {
            items.push(Some((Choice::Update, format!("Descargar Brisa {v}"))));
        }
        items.push(Some((Choice::Quit, "Salir de Brisa".into())));
        items
    }

    pub fn choose(&mut self, choice: Choice) {
        match choice {
            Choice::Open(i) => self.launch(i),
            Choice::Close(i) => self.apps[i].windows.iter().for_each(|w| apps::close(*w)),
            Choice::Pin(i) => {
                self.apps[i].pinned ^= true;
                self.save_pins();
                self.scan();
                self.dirty = true;
            }
            Choice::Overview | Choice::Game | Choice::Settings | Choice::Update | Choice::Quit => {}
        }
    }

    /// Avanza las animaciones. Devuelve `true` mientras quede alguna en marcha.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        let own = [&mut self.zoom, &mut self.shown, &mut self.music];
        for s in own.into_iter().chain(&mut self.slides).chain(self.apps.iter_mut().flat_map(|a| [&mut a.presence, &mut a.shift])) {
            if s.settled() {
                continue;
            }
            if !self.animate {
                s.snap();
            }
            self.dirty = true;
            moving |= s.step(dt);
        }
        for app in &mut self.apps {
            if let Some(t) = app.launched {
                self.dirty = true;
                if t.elapsed().as_secs_f32() < BOUNCE_SECONDS {
                    moving = true;
                } else {
                    app.launched = None;
                }
            }
        }
        let before = self.apps.len();
        self.apps.retain(|a| a.wanted() || !a.presence.settled());
        self.dirty |= before != self.apps.len();
        moving
    }

    pub fn draw(&mut self, s: &Shared) -> Result<()> {
        let rest: f32 = self.parts(s).iter().map(|p| p.1.width).sum::<f32>() + layout::PAD * 2.0;
        let spare = if self.bar.floats() { 60.0 } else { 0.0 };
        self.scale = (self.dpi * self.size).min(self.run() as f32 / (rest + spare));
        let (parts, mut l, width) = self.layout(s);
        for (part, p) in parts.iter().zip(&mut l.items) {
            let Some(piece) = part.piece() else { continue };
            p.left += self.slides[piece as usize].value;
            if let (Some(c), Some(x)) = (self.carry.as_ref().filter(|c| c.moving && c.piece == piece), self.pointer) {
                p.left = (x - c.grab).clamp(l.left + 4.0, (l.right - p.width - 4.0).max(l.left + 4.0));
            }
        }
        let plane = self.plane(width);
        let px = |v: f32| (v * self.scale).ceil() as i32;
        let long = if self.bar.floats() { px(width) } else { self.run() };
        let (px_w, px_h) = if self.bar.edge.upright() { (px(plane.size.0), long) } else { (long, px(plane.size.1)) };
        let touched = std::mem::take(&mut self.touched);
        // Con algo levantado, los trozos se taparían unos a otros.
        self.dirty |= self.dragging();
        if !std::mem::take(&mut self.dirty) && self.shown.value > 0.98 {
            let over = self.over(&parts, &l);
            let all_done = parts.iter().zip(&l.items).filter(|(p, _)| touched.contains(p)).try_fold(true, |done, (part, p)| {
                let area = plane.at(p.left, p.width, plane.off + self.bar.inset, self.bar.thick - self.bar.inset * 2.0);
                let drawn = self.canvas.patch(self.hwnd, px_w, px_h, self.scale, area, |c| {
                    // Este trozo no toca las esquinas ni el borde: basta un rectángulo.
                    // Un poco más allá del borde: si cae entre dos píxeles, no queda una raya clara.
                    let whole = grow(area, 1.0);
                    c.fill(whole, 0.0, if s.config.tiles { s.look.glass } else { s.look.bar });
                    if s.look.shine > 0.0 {
                        c.sheen(whole, 0.0, plane.whole(&l), s.look.shine);
                    }
                    self.paint_part(c, s, *part, p, &plane, over == Some(*part));
                })?;
                Ok::<bool, windows::core::Error>(done && drawn)
            })?;
            if all_done {
                return Ok(());
            }
        }
        let a = self.area;
        let middle = |low: i32, high: i32, size: i32| (low + high - size) / 2;
        let at = match self.bar.edge {
            Edge::Bottom => POINT { x: middle(a.left, a.right, px_w), y: a.bottom - px_h },
            Edge::Top => POINT { x: middle(a.left, a.right, px_w), y: a.top },
            Edge::Left => POINT { x: a.left, y: middle(a.top, a.bottom, px_h) },
            Edge::Right => POINT { x: a.right - px_w, y: middle(a.top, a.bottom, px_h) },
        };
        let present = Present::Layered { at, alpha: 1.0 };
        self.canvas.frame(self.hwnd, present, px_w, px_h, self.scale, |c| self.paint(c, s, &parts, &l, &plane))?;
        let away = self.shown.target == 0.0 && self.shown.settled();
        let spot = Spot { at, shapes: vec![(plane.whole(&l), self.bar.radius)], scale: self.scale, alpha: 1.0 };
        self.glass.lay(s.engine.as_ref(), self.hwnd, (s.look.shine > 0.0 && !away).then_some(spot));
        Ok(())
    }

    pub fn glass(&mut self) -> &mut Glass {
        &mut self.glass
    }

    /// La pieza bajo el ratón, si no se está arrastrando nada.
    fn over(&self, parts: &[Part], l: &Layout) -> Option<Part> {
        let x = self.pointer.filter(|_| !self.dragging())?;
        parts.iter().zip(&l.items).find(|(_, p)| x >= p.left && x < p.left + p.width).map(|(part, _)| *part)
    }

    fn paint(&self, c: &Canvas, s: &Shared, parts: &[Part], l: &Layout, plane: &Plane) {
        let (look, bar) = (s.look, self.bar);
        if self.shown.target == 0.0 || self.shown.value < 0.98 {
            // Una franja casi invisible en el borde: al tocarla, el dock vuelve. Sobra por fuera para llenar la última fila
            // de píxeles aunque la escala no sea exacta.
            c.fill(plane.at(l.left, l.right - l.left, -3.0, 6.0), 0.0, Color(0.0, 0.0, 0.0, 0.01));
        }
        if self.shown.target == 0.0 && self.shown.settled() {
            return;
        }
        let whole = plane.whole(l);
        shadow(c, whole, bar.radius);
        surface(c, whole, bar.radius, if s.config.tiles { look.glass } else { look.bar }, &look);
        if look.shine == 0.0 {
            c.outline(grow(whole, -0.5), (bar.radius - 0.5).max(0.0), 1.0, look.edge);
        }

        let floor = plane.off + (bar.thick - bar.icon) / 2.0;
        let carried = self.drag.as_ref().filter(|d| d.moving);
        let held = self.carry.as_ref().filter(|c| c.moving).map(|c| c.piece);
        let over = self.over(parts, l);

        // La pieza que se lleva con el ratón va encima de las demás.
        let lifted = |part: &Part| held.is_some() && part.piece() == held;
        let all = || parts.iter().zip(&l.items);
        for (part, p) in all().filter(|(part, _)| !lifted(part)).chain(all().filter(|(part, _)| lifted(part))) {
            if lifted(part) {
                c.fill(plane.cell(p), bar.inset + 8.0, look.solid);
            }
            self.paint_part(c, s, *part, p, plane, over == Some(*part));
        }

        if let (Some(d), Some(x)) = (carried, self.pointer)
            && let Some(app) = self.apps.iter().find(|a| a.key == d.key)
        {
            let held = Placed { left: x - d.grab - bar.slot / 2.0, width: bar.slot, scale: 1.15 };
            self.paint_app(c, &look, app, &held, plane, floor + if bar.floats() { 6.0 } else { 0.0 });
            // El icono asoma sobre la barra: que el ratón no "salga" de la ventana.
            return;
        }

        // La etiqueta de lo que está bajo el ratón.
        let Some((part, p)) = over.and_then(|o| parts.iter().zip(&l.items).find(|(part, _)| **part == o)) else { return };
        let small = bar.flow() != Flow::Wide;
        let label = match (&self.note, *part) {
            (Some((for_part, text)), part) if *for_part == part => text.clone(),
            (_, Part::App(i)) => self.apps[i].name.clone(),
            (_, Part::Start) => "Inicio".into(),
            (_, Part::Search) if small => "Buscar".into(),
            (_, Part::Music) if bar.flow() == Flow::Tall => s.track.as_ref().map_or(String::new(), |t| format!("{}  ·  {}", t.title, t.artist)),
            (_, Part::Clock) => self.clock.date.clone(),
            (_, Part::Volume) => format!("{}%", (s.audio.volume * 100.0).round()),
            (_, Part::Weather) if s.config.city.is_none() => "Elige tu ciudad".into(),
            (_, Part::Control) => "Panel de control".into(),
            (_, Part::Desktop) => "Escritorio".into(),
            (_, Part::Tray) => "Iconos ocultos".into(),
            (_, Part::Claude) => claude_label(&s.claude),
            _ => return,
        };
        if s.panel_open || s.peek_open {
            return;
        }
        let shown = self.zoom.value.clamp(0.0, 1.0);
        let height = bar.icon * p.scale;
        if p.scale > 1.0 {
            // Zona casi invisible: el ratón no "sale" por los huecos transparentes del icono aumentado.
            let inner = plane.off + bar.thick - 1.0;
            c.fill(plane.at(p.left, p.width, inner, (floor + height - inner).max(0.0)), 0.0, Color(0.0, 0.0, 0.0, 0.01));
        }
        let room = if bar.edge.upright() { BESIDE - 20.0 } else { SIDE * 2.0 - 20.0 };
        let w = (c.text_width(&label, Font::Label) + 24.0).min(room);
        let grows = bar.floats() && (matches!(part, Part::App(_)) || *part == Part::Start && self.picture.is_empty());
        let rise = if grows { bar.icon * (1.0 + (MAX_SCALE - 1.0) * s.config.zoom) } else { bar.icon };
        let deep = floor + rise.max(bar.icon + 9.0) + 7.0;
        let bubble = if bar.edge.upright() {
            plane.at((p.center() - 13.5).clamp(2.0, (plane.length() - 29.0).max(2.0)), 27.0, deep, w)
        } else {
            plane.at((p.center() - w / 2.0).clamp(2.0, (plane.length() - w - 2.0).max(2.0)), w, deep, 27.0)
        };
        c.fill(bubble, 10.0, look.solid.alpha(shown));
        c.outline(grow(bubble, -0.5), 9.5, 1.0, look.edge.alpha(shown));
        c.text(&label, Font::Label, Align::Center, rect(bubble.left + 6.0, bubble.top, w - 12.0, 27.0), look.text.alpha(shown));
    }

    /// Una pieza en su sitio. Dibuja lo mismo en un fotograma entero que al rehacer solo su trozo.
    fn paint_part(&self, c: &Canvas, s: &Shared, part: Part, p: &Placed, plane: &Plane, over: bool) {
        let (look, bar, flow) = (s.look, self.bar, self.bar.flow());
        let (along, r) = (p.center(), plane.cell(p));
        let (x, y) = middle(&r);
        let back = || pill(c, s, r, bar, over);
        match part {
            Part::Start => {
                if !bar.floats() {
                    back();
                }
                match self.picture.get(self.frame) {
                    Some((b, _)) => paint_picture(c, b, p, plane),
                    None => start_logo(c, &look, p, plane),
                }
            }
            Part::Search => {
                back();
                if flow != Flow::Wide {
                    return draw_icon(c, Icon::Search, x, y, if flow == Flow::Line { 13.0 } else { 17.0 }, look.text);
                }
                draw_icon(c, Icon::Search, r.left + 20.0, y, 15.0, look.soft);
                let text = rect(r.left + 38.0, r.top, r.right - r.left - 50.0, r.bottom - r.top);
                c.text("Buscar", Font::Body, Align::Left, text, look.soft);
                if s.config.game {
                    c.text("Modo juego", Font::Date, Align::Right, text, look.accent);
                } else if s.config.search_shortcut && !s.hotkey_taken {
                    c.text("Ctrl Espacio", Font::Date, Align::Right, text, look.soft.alpha(0.6));
                }
            }
            Part::App(i) => {
                let app = &self.apps[i];
                if self.drag.as_ref().is_some_and(|d| d.moving && d.key == app.key) {
                    return;
                }
                let active = app.windows.contains(&self.active);
                if !bar.floats() && (over || active) && app.presence.value > 0.5 {
                    c.fill(r, bar.inset + 3.0, if over { look.hover } else { look.pill });
                    if active && flow != Flow::Wide {
                        // La app de delante, en su recuadro.
                        c.outline(grow(r, -0.7), bar.inset + 2.3, 1.4, look.accent);
                    }
                }
                self.paint_app(c, &look, app, &Placed { left: p.left + app.shift.value, ..*p }, plane, plane.off + (bar.thick - bar.icon) / 2.0);
            }
            // De extremo a extremo, el hueco ya separa.
            Part::Line if !bar.floats() => {}
            Part::Line => c.fill(plane.at(along - 0.5, 1.0, plane.off + 17.0, bar.thick - 34.0), 0.5, look.hover),
            Part::Music => self.paint_music(c, s, p, plane),
            Part::Tray => {
                back();
                let icon = match bar.edge {
                    Edge::Bottom => Icon::Up,
                    Edge::Top => Icon::Down,
                    Edge::Left => Icon::Right,
                    Edge::Right => Icon::Left,
                };
                draw_icon(c, icon, x, y, if flow == Flow::Line { 12.0 } else { 15.0 }, look.text);
            }
            Part::Claude => {
                back();
                if flow == Flow::Wide { paint_claude(c, s, &look, r) } else { paint_claude_small(c, s, &look, r, flow) }
            }
            Part::Weather => {
                back();
                let Some(w) = &s.weather else {
                    return draw_sky(c, crate::weather::Sky::Partly, true, x, y, if flow == Flow::Line { 18.0 } else { 25.0 }, &look);
                };
                let text = format!("{}°", w.degrees);
                match flow {
                    Flow::Wide => {
                        draw_sky(c, w.sky, w.day, r.left + 24.0, y, 26.0, &look);
                        c.text(&text, Font::Time, Align::Left, rect(r.left + 44.0, r.top, 44.0, r.bottom - r.top), look.hues[0]);
                    }
                    Flow::Line => {
                        draw_sky(c, w.sky, w.day, r.left + 17.0, y, 18.0, &look);
                        c.text(&text, Font::Label, Align::Left, rect(r.left + 30.0, r.top, 32.0, r.bottom - r.top), look.hues[0]);
                    }
                    Flow::Tall => {
                        draw_sky(c, w.sky, w.day, x, y - 8.0, 22.0, &look);
                        c.text(&text, Font::Label, Align::Center, rect(r.left, y + 5.0, r.right - r.left, 18.0), look.hues[0]);
                    }
                }
            }
            Part::Volume => {
                back();
                let icon = if s.audio.muted { Icon::Muted } else { Icon::Speaker(s.audio.volume) };
                if flow == Flow::Line {
                    draw_icon(c, icon, r.left + 15.0, y, 13.0, look.hues[1]);
                    let text = if s.audio.muted { "—".into() } else { format!("{}%", (s.audio.volume * 100.0).round()) };
                    return c.text(&text, Font::Label, Align::Left, rect(r.left + 27.0, r.top, 42.0, r.bottom - r.top), look.hues[1]);
                }
                let (k, colors) = if s.audio.muted { (0.0, QUIET) } else { (s.audio.volume, look.ring) };
                gauge(c, x, y, 15.0, 5.0, k, colors);
                draw_icon(c, icon, x - 0.5, y, 12.0, look.text);
            }
            Part::Control => {
                back();
                draw_icon(c, Icon::Sliders, x, y, if flow == Flow::Line { 14.0 } else { 18.0 }, look.text);
            }
            Part::Clock => {
                back();
                self.paint_clock(c, &look, r, flow);
            }
            Part::Timer => {
                back();
                paint_timer(c, s, r, flow);
            }
            Part::Desktop => {
                let long = if flow == Flow::Line { 12.0 } else { 18.0 };
                c.fill(plane.at(along - 1.0, 2.5, plane.off + (bar.thick - long) / 2.0, long), 1.25, if over { look.text } else { look.soft });
            }
        }
    }

    fn paint_app(&self, c: &Canvas, look: &Look, app: &App, p: &Placed, plane: &Plane, floor: f32) {
        let bar = self.bar;
        let shown = app.presence.value.clamp(0.0, 1.0);
        let size = bar.icon * p.scale * shown;
        let hop = app.launched.map_or(0.0, |t| bounce(t.elapsed().as_secs_f32())) * if bar.floats() { 22.0 } else { 8.0 };
        // Encogido, sigue centrado en la barra si no crece con el ratón.
        let rest = if bar.floats() { 0.0 } else { (bar.icon - size).max(0.0) / 2.0 };
        let r = plane.at(p.center() - size / 2.0, size, floor + hop + rest, size);
        // Al mayor tamaño que se va a mostrar, para que nunca se vea borroso.
        let px = (40.0 * MAX_SCALE * self.dpi * self.size).ceil() as i32;
        match c.cached(&app.key, || apps::icon(&app.key, px)) {
            Some(icon) => c.image(&icon, r, shown),
            None => {
                c.fill(r, size * 0.25, look.accent.alpha(shown));
                let letter: String = app.name.chars().take(1).flat_map(char::to_uppercase).collect();
                c.text(&letter, Font::Time, Align::Center, r, if look.rim.is_some() && look.dark { look.solid } else { WHITE }.alpha(shown));
            }
        }
        if !app.windows.is_empty() {
            let active = app.windows.contains(&self.active);
            let (w, color) = if active { (14.0, look.accent) } else { (4.0, look.soft) };
            let (deep, thick) = if bar.floats() { (3.0, 3.0) } else { (1.0, 2.0) };
            c.fill(plane.at(p.center() - w / 2.0, w, plane.off + deep, thick), thick / 2.0, color.alpha(shown));
        }
    }

    fn paint_clock(&self, c: &Canvas, look: &Look, r: D2D_RECT_F, flow: Flow) {
        let Clock { hour, half, second, weekday, day, .. } = &self.clock;
        let red = match look.rim {
            Some(_) => look.accent,
            None if look.dark => Color(1.0, 0.42, 0.4, 1.0),
            None => Color(0.8, 0.12, 0.12, 1.0),
        };
        let time = look.hues[3];
        let (high, wide) = (r.bottom - r.top, r.right - r.left);
        match flow {
            Flow::Wide => {}
            Flow::Line => {
                let date = format!("{weekday} {day}");
                let now = format!("{hour}{second}{}{half}", if half.is_empty() { "" } else { " " });
                let (a, b) = (c.text_width(&date, Font::Label), c.text_width(&now, Font::Label));
                let left = r.left + ((wide - a - b - 10.0) / 2.0).max(2.0);
                c.text(&date, Font::Label, Align::Left, rect(left, r.top, a + 2.0, high), red);
                return c.text(&now, Font::Label, Align::Left, rect(left + a + 10.0, r.top, b + 2.0, high), time);
            }
            Flow::Tall => {
                let rows = [(weekday, Font::Tiny, 13.0, red), (day, Font::Time, 18.0, look.text), (hour, Font::Label, 17.0, time), (half, Font::Tiny, 13.0, look.soft), (second, Font::Tiny, 13.0, look.soft)];
                let rows = rows.iter().filter(|row| !row.0.is_empty());
                let mut y = (r.top + r.bottom - rows.clone().map(|row| row.2).sum::<f32>()) / 2.0;
                for (text, font, height, color) in rows {
                    c.text(text, *font, Align::Center, rect(r.left - 4.0, y, wide + 8.0, *height), *color);
                    y += height;
                }
                return;
            }
        }
        let top = middle(&r).1 - 29.0;
        let side = 30.0;
        let tail = if half.is_empty() && second.is_empty() { 0.0 } else { 27.0 };
        let wide = c.text_width(hour, Font::Clock);
        let left = (r.left + r.right - side - wide - tail) / 2.0;
        c.text(weekday, Font::Tiny, Align::Center, rect(left - 4.0, top + 13.0, side, 14.0), red);
        c.text(day, Font::Time, Align::Center, rect(left - 4.0, top + 27.0, side, 18.0), look.text);
        let up = if second.is_empty() { 0.0 } else { 3.0 };
        c.text(hour, Font::Clock, Align::Left, rect(left + side, top + 15.0 - up, wide + 2.0, 28.0), time);
        // Segundos arriba y "a. m." abajo, o lo que haya.
        let x = left + side + wide + 3.0;
        match (half.is_empty(), second.is_empty()) {
            (false, false) => {
                c.text(second, Font::Tiny, Align::Left, rect(x, top + 13.0, 30.0, 13.0), look.text);
                c.text(half, Font::Tiny, Align::Left, rect(x, top + 25.0, 30.0, 13.0), look.soft);
            }
            (false, true) => c.text(half, Font::Tiny, Align::Left, rect(x, top + 25.0, 30.0, 14.0), look.soft),
            _ => c.text(second, Font::Tiny, Align::Left, rect(x, top + 22.0, 30.0, 14.0), look.soft),
        }
        if let Ok(n) = second.trim_start_matches(':').parse::<f32>() {
            let line = wide + tail - 4.0;
            c.fill(rect(left + side, top + 42.0, line, 3.0), 1.5, look.hover);
            c.fill(rect(left + side, top + 42.0, (line * (n + 1.0) / 60.0).max(3.0), 3.0), 1.5, look.accent);
        }
    }

    fn paint_music(&self, c: &Canvas, s: &Shared, p: &Placed, plane: &Plane) {
        let Some(t) = &s.track else { return };
        let (flow, r) = (self.bar.flow(), plane.cell(p));
        let live = s.config.music_aura && s.aura.is_some();
        let look = if live && s.config.tiles { s.look_for_music } else { s.look };
        let tint = t.cover.as_ref().map_or(look.accent, |v| Color(v.color.0, v.color.1, v.color.2, 1.0));
        if s.config.tiles {
            backdrop(c, s, r, self.bar.inset + 8.0, if s.look.shine > 0.0 { 0.78 } else { 1.0 }, tint.alpha(if look.dark { 0.34 } else { 0.24 }));
        }
        let waving = t.playing && s.config.music_waves;
        let ink = if look.dark { mix(tint, WHITE, 0.45) } else { mix(tint, Color(0.0, 0.0, 0.0, 1.0), 0.25) };
        // Entra creciendo: lo que aún no cabe queda recortado.
        c.clip(r, || {
            match flow {
                Flow::Wide => {
                    cover(c, &look, t, rect(r.left + 6.0, r.top + 6.0, 34.0, 34.0), 9.0);
                    let left = r.left + 49.0;
                    let end = p.left + MUSIC - 104.0;
                    c.text(&t.title, Font::Label, Align::Left, rect(left, r.top + 6.0, end - left, 18.0), look.text);
                    c.text(&t.artist, Font::Date, Align::Left, rect(left, r.top + 22.0, end - left - if waving { 24.0 } else { 0.0 }, 16.0), look.soft);
                    if waving {
                        waves(c, &s.levels, end - 20.0, r.top + 31.0, 12.0, ink);
                    }
                }
                Flow::Line => {
                    let y = middle(&r).1;
                    cover(c, &look, t, rect(r.left + 4.0, y - 10.0, 20.0, 20.0), 5.0);
                    let end = p.left + MUSIC_LINE - 80.0 - if waving { 24.0 } else { 0.0 };
                    c.text(&format!("{}  ·  {}", t.title, t.artist), Font::Label, Align::Left, rect(r.left + 31.0, r.top, end - r.left - 31.0, r.bottom - r.top), look.text);
                    if waving {
                        waves(c, &s.levels, end + 3.0, y, 12.0, ink);
                    }
                }
                Flow::Tall => {
                    let size = (r.right - r.left - 4.0).min(42.0);
                    cover(c, &look, t, rect(middle(&r).0 - size / 2.0, r.bottom - 24.0 - size, size, size), 10.0);
                }
            }
            let size = if flow == Flow::Wide { 14.0 } else { 11.0 };
            for b in music_buttons(flow, &r, p.left) {
                let (command, x, y) = &b;
                if self.pointer.is_some() && over_button(flow, &b, self.mouse) {
                    c.fill(rect(x - size, y - size, size * 2.0, size * 2.0), size * 0.64, look.hover);
                }
                let icon = match command {
                    Command::Previous => Icon::Previous,
                    Command::Next => Icon::Next,
                    _ if t.playing => Icon::Pause,
                    _ => Icon::Play,
                };
                draw_icon(c, icon, *x, *y, size, look.text);
            }
            if let (Some(k), true) = (t.progress(), flow != Flow::Tall) {
                let (x, w, h) = if flow == Flow::Wide { (r.left + 14.0, MUSIC - 34.0, 2.0) } else { (r.left + 31.0, MUSIC_LINE - 116.0, 1.5) };
                let y = r.bottom - if flow == Flow::Wide { 3.5 } else { 1.5 };
                c.fill(rect(x, y, w, h), h / 2.0, look.hover);
                c.fill(rect(x, y, w * k, h), h / 2.0, look.accent);
            }
        });
    }
}

fn over_button(flow: Flow, (_, x, y): &(Command, f32, f32), at: (f32, f32)) -> bool {
    let (w, h) = match flow {
        Flow::Wide => (15.0, 23.0),
        Flow::Line => (11.5, 16.0),
        Flow::Tall => (6.7, 11.0),
    };
    (at.0 - x).abs() < w && (at.1 - y).abs() <= h
}

/// El fondo de una pieza. Sin cuadros, solo se nota al pasar el ratón.
fn pill(c: &Canvas, s: &Shared, r: D2D_RECT_F, bar: Bar, over: bool) {
    let (look, radius) = (&s.look, bar.inset + if bar.flow() == Flow::Line { 4.0 } else { 8.0 });
    if s.config.tiles {
        if look.under.3 > 0.0 {
            c.fill(r, radius, look.under);
        }
        c.fill(r, radius, if over { look.hover } else { look.pill });
    } else if over {
        c.fill(r, radius, look.pill);
    }
}

/// El color avisa: tranquilo hasta tres cuartos, ámbar después y rojo al final.
pub fn heat(look: &Look, percent: f32) -> Color {
    match percent {
        p if p >= 90.0 => Color(1.0, 0.36, 0.34, 1.0),
        p if p >= 75.0 => Color(1.0, 0.69, 0.25, 1.0),
        _ => look.accent,
    }
}

fn claude_label(reading: &Reading) -> String {
    let Reading::Known(u) = reading else { return "Uso de Claude".into() };
    let u = u.clone().at(usage::now());
    let part = |name: &str, l: Option<Limit>| l.map(|l| format!("{name} {}%", l.percent.round()));
    format!("Claude: {}", [part("sesión", u.session), part("semana", u.week)].into_iter().flatten().collect::<Vec<_>>().join(", "))
}

fn paint_claude(c: &Canvas, s: &Shared, look: &Look, r: D2D_RECT_F) {
    let middle = (r.top + r.bottom) / 2.0;
    let numbers = s.config.claude == ClaudeStyle::Numbers;
    let Reading::Known(u) = &s.claude else {
        return draw_icon(c, Icon::Gauge, (r.left + r.right) / 2.0, middle, 20.0, look.soft);
    };
    let now = usage::now();
    let u = u.clone().at(now);
    let x = if numbers { r.left + 23.0 } else { (r.left + r.right) / 2.0 };
    let ring = |l: Limit, radius: f32, width: f32| gauge(c, x, middle, radius, width, l.percent / 100.0, { let h = heat(look, l.percent); (h, mix(h, WHITE, 0.45)) });
    let line = |text: &str, font, y: f32, color| c.text(text, font, Align::Left, rect(r.left + 45.0, middle + y, r.right - r.left - 48.0, 17.0), color);
    let one = match s.config.claude_limit {
        ClaudeLimit::Session => u.session.or(u.week),
        ClaudeLimit::Week => u.week.or(u.session),
        ClaudeLimit::Both => None,
    };
    if let Some(l) = one {
        ring(l, 12.0, 3.6);
        if numbers {
            line(&format!("{}%", l.percent.round()), Font::Time, -17.0, look.text);
            line(&l.resets.map_or("sin usar".into(), |t| usage::span(t - now)), Font::Date, 1.0, look.soft);
        }
        return;
    }
    // Fuera la sesión, dentro la semana.
    for (l, radius, name, y) in [(u.session, 13.5, "5 h", -17.0), (u.week, 8.2, "Sem", 0.0)] {
        let Some(l) = l else { continue };
        ring(l, radius, 3.2);
        if numbers {
            line(name, Font::Date, y, look.soft);
            c.text(&format!("{}%", l.percent.round()), Font::Label, Align::Right, rect(r.left + 45.0, middle + y, r.right - r.left - 55.0, 17.0), look.text);
        }
    }
}

/// Lo mismo en una línea o apilado: los anillos y, si se piden, sus porcentajes.
fn paint_claude_small(c: &Canvas, s: &Shared, look: &Look, r: D2D_RECT_F, flow: Flow) {
    let (x, y) = middle(&r);
    let Reading::Known(u) = &s.claude else {
        return draw_icon(c, Icon::Gauge, x, y, if flow == Flow::Line { 16.0 } else { 20.0 }, look.soft);
    };
    let u = u.clone().at(usage::now());
    let numbers = s.config.claude == ClaudeStyle::Numbers;
    let list: Vec<Limit> = match s.config.claude_limit {
        ClaudeLimit::Session => vec![u.session.or(u.week)],
        ClaudeLimit::Week => vec![u.week.or(u.session)],
        ClaudeLimit::Both => vec![u.session, u.week],
    }.into_iter().flatten().collect();
    let text = list.iter().map(|l| format!("{}%", l.percent.round())).collect::<Vec<_>>();
    let (cx, cy, big) = match (flow, numbers) {
        (Flow::Line, true) => (r.left + 15.0, y, 8.5),
        (Flow::Line, false) => (x, y, 8.5),
        (_, true) => (x, y - 8.0, 12.0),
        _ => (x, y, 13.0),
    };
    for (i, l) in list.iter().enumerate() {
        let color = heat(look, l.percent);
        gauge(c, cx, cy, big - i as f32 * if flow == Flow::Line { 4.0 } else { 5.0 }, if flow == Flow::Line { 2.6 } else { 3.2 }, l.percent / 100.0, (color, mix(color, WHITE, 0.45)));
    }
    if numbers && flow == Flow::Line {
        c.text(&text.join(" · "), Font::Label, Align::Left, rect(r.left + 29.0, r.top, r.right - r.left - 30.0, r.bottom - r.top), look.hues[2]);
    } else if numbers && let Some(first) = text.first() {
        c.text(first, Font::Tiny, Align::Center, rect(r.left - 2.0, y + 9.0, r.right - r.left + 4.0, 15.0), look.hues[2]);
    }
}

fn paint_picture(c: &Canvas, b: &ID2D1Bitmap, p: &Placed, plane: &Plane) {
    let (thick, off) = (plane.bar.thick, plane.off);
    let (r, radius) = match plane.bar.flow() {
        Flow::Wide => (plane.at(p.left + 1.0, p.width - 6.0, off + 7.0, thick - 14.0), 14.0),
        Flow::Line => (plane.at(p.left + 3.0, p.width - 6.0, off + 3.0, thick - 6.0), 7.0),
        Flow::Tall => (plane.at(p.left + 3.0, p.width - 6.0, off + (thick - p.width + 6.0) / 2.0, p.width - 6.0), 12.0),
    };
    c.image_rounded(b, r, radius, 1.0);
}

/// Cuatro cristales con el color de acento.
fn start_logo(c: &Canvas, look: &Look, p: &Placed, plane: &Plane) {
    let bar = plane.bar;
    let size = bar.icon * p.scale;
    let pane = size * 0.33;
    let gap = size * 0.07;
    let whole = plane.at(p.center() - size / 2.0, size, plane.off + (bar.thick - bar.icon) / 2.0, size);
    let (x, y) = (middle(&whole).0 - pane - gap / 2.0, middle(&whole).1 - pane - gap / 2.0);
    for (col, row) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let r = rect(x + col * (pane + gap), y + row * (pane + gap), pane, pane);
        c.fill_gradient(r, pane * 0.24, mix(look.accent, WHITE, 0.35), look.accent);
    }
}

fn paint_timer(c: &Canvas, s: &Shared, r: D2D_RECT_F, flow: Flow) {
    let Some(t) = &s.timer else { return };
    let now = Instant::now();
    let (k, colors) = (t.fraction(now), if t.paused() { QUIET } else { TIME });
    let text = if t.rang { "Listo".into() } else { timer::text(t.left(now)) };
    let (x, y) = middle(&r);
    match flow {
        Flow::Wide => {
            gauge(c, r.left + 23.0, y, 13.0, 5.0, k, colors);
            c.text(&text, Font::Time, Align::Left, rect(r.left + 45.0, y - 11.0, r.right - r.left - 46.0, 22.0), s.look.text);
        }
        Flow::Line => {
            gauge(c, r.left + 15.0, y, 7.5, 3.4, k, colors);
            c.text(&text, Font::Label, Align::Left, rect(r.left + 29.0, r.top, r.right - r.left - 30.0, r.bottom - r.top), s.look.text);
        }
        Flow::Tall => {
            gauge(c, x, y - 7.0, 11.0, 4.4, k, colors);
            c.text(&text, Font::Tiny, Align::Center, rect(r.left - 4.0, y + 8.0, r.right - r.left + 8.0, 15.0), s.look.text);
        }
    }
}

/// El reloj ya partido en lo que se dibuja, con el formato de hora que tenga Windows.
#[derive(Clone, PartialEq)]
struct Clock {
    hour: String,
    /// "a. m." o "p. m."; vacío con 24 horas.
    half: String,
    /// ":39", si se muestran.
    second: String,
    weekday: String,
    day: String,
    /// La fecha entera, para la etiqueta.
    date: String,
}

fn clock(seconds: bool) -> Clock {
    let mut buf = [0u16; 80];
    let text = |buf: &[u16], n: i32| String::from_utf16_lossy(&buf[..(n - 1).max(0) as usize]);
    unsafe {
        let at = GetLocalTime();
        let n = GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&at), None, Some(&mut buf));
        let time = text(&buf, n);
        // Un espacio, a veces de los que no se parten, separa la hora de "a. m.".
        let (hour, half) = time.trim().split_once(char::is_whitespace).unwrap_or((time.trim(), ""));
        let hour = hour.strip_prefix('0').filter(|_| !half.is_empty()).unwrap_or(hour).to_string();
        let half = half.split_whitespace().collect::<Vec<_>>().join(" ");
        let n = GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&at), w!("ddd"), Some(&mut buf), None);
        let weekday = text(&buf, n).trim_end_matches('.').chars().take(3).flat_map(char::to_uppercase).collect();
        let n = GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, Some(&at), None, Some(&mut buf), None);
        let date = text(&buf, n);
        Clock { hour, half, second: if seconds { format!(":{:02}", at.wSecond) } else { String::new() }, weekday, day: at.wDay.to_string(), date }
    }
}
