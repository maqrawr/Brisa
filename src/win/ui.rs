//! Piezas de interfaz en modo inmediato: se dibujan y responden al ratón en la misma llamada.

use std::cell::Cell;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::draw::{Align, Canvas, Color, Font, grow, rect};
use crate::config::{Glass, Tone};
use crate::themes::{Palette, Rgb};
use crate::weather::Sky;

/// Colores del tema.
#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    pub glass: Color,
    pub panel: Color,
    /// Para lo que no lleva vidrio detrás, como las etiquetas.
    pub solid: Color,
    /// Brillo del borde del vidrio. 0: no hay vidrio.
    pub shine: f32,
    /// Detrás de las piezas del dock: con la barra muy transparente, el texto se sigue leyendo sobre fondos claros.
    pub under: Color,
    pub pill: Color,
    /// El fondo del dock: más firme que el de los paneles pequeños, porque el texto va directo encima.
    pub bar: Color,
    pub hover: Color,
    pub edge: Color,
    pub text: Color,
    pub soft: Color,
    pub accent: Color,
    /// La línea de color que rodea el vidrio en los temas que la tienen.
    pub rim: Option<Color>,
    /// Clima, volumen, Claude y hora.
    pub hues: [Color; 4],
    /// Los extremos del anillo del sonido.
    pub ring: (Color, Color),
    /// Deslizadores blancos en vez del color de acento.
    pub plain: bool,
}

fn solid((r, g, b): Rgb) -> Color {
    Color(r, g, b, 1.0)
}

/// Mezcla `a` con `b`; `k` = 1 es todo `b`.
pub fn mix(a: Color, b: Color, k: f32) -> Color {
    let f = |a: f32, b: f32| a + (b - a) * k;
    Color(f(a.0, b.0), f(a.1, b.1), f(a.2, b.2), f(a.3, b.3))
}

pub const WHITE: Color = Color(1.0, 1.0, 1.0, 1.0);

impl Look {
    /// `tint`: el color de la portada, con el tema de música.
    /// `palette`: los temas con colores propios no usan ni el acento de Windows, ni la portada, ni el tono.
    pub fn new(dark: bool, accent: Color, opacity: f32, tint: Option<Color>, tone: Tone, glass: Glass, palette: Option<Palette>) -> Self {
        let dark = palette.map_or(dark, |p| p.dark);
        let (tint, tone) = if palette.is_some() { (None, Tone::Plain) } else { (tint, tone) };
        let plain = if dark { Color(1.0, 1.0, 1.0, 1.0) } else { Color(0.05, 0.06, 0.08, 1.0) };
        let ink = palette.map_or(plain, |p| solid(p.text));
        let mut base = match palette {
            Some(p) => solid(p.base),
            None if dark => Color(0.075, 0.08, 0.09, 1.0),
            None => Color(0.96, 0.965, 0.975, 1.0),
        };
        let mut accent = match palette {
            Some(p) => solid(p.accent),
            None if dark => mix(accent, WHITE, 0.18),
            None => accent,
        };
        if let (None, Some(t)) = (tint, tone.color()) {
            base = mix(base, Color(t.0, t.1, t.2, 1.0), if dark { 0.3 } else { 0.22 });
        }
        if let Some(t) = tint {
            base = mix(base, t, if dark { 0.42 } else { 0.3 });
            accent = mix(t, WHITE, if dark { 0.45 } else { 0.0 });
        }
        // Con vidrio el fondo ya llega desenfocado: basta menos tinte para leer encima, y la opacidad elegida lo gradúa.
        let k = ((opacity - 0.4) / 0.6).clamp(0.0, 1.0);
        let (bar, panel, shine) = match glass {
            Glass::Off => (opacity, opacity.max(0.97), 0.0),
            Glass::Soft => (0.5 + 0.4 * k, 0.66 + 0.24 * k, 0.6),
            Glass::Strong => (0.34 + 0.4 * k, 0.52 + 0.24 * k, 1.0),
        };
        let opacity = if glass == Glass::Off { opacity } else { bar + (1.0 - bar) * 0.5 };
        Self {
            dark,
            glass: base.alpha(bar),
            bar: base.alpha(if glass == Glass::Strong { 0.58 + 0.34 * k } else { 0.72 + 0.24 * k }),
            panel: base.alpha(panel),
            solid: base.alpha(0.97),
            shine,
            under: base.alpha(((0.82 - opacity) / (1.0 - opacity).max(0.01)).clamp(0.0, 1.0)),
            pill: ink.alpha(if dark { 0.075 } else { 0.06 }),
            hover: ink.alpha(if dark { 0.13 } else { 0.10 }),
            edge: palette.map_or(ink.alpha(if dark { 0.09 } else { 0.10 }), |p| solid(p.edge.0).alpha(p.edge.1)),
            text: ink.alpha(0.96),
            soft: ink.alpha(if palette.is_some() { 0.68 } else { 0.6 }),
            accent,
            rim: palette.map(|p| solid(p.edge.0).alpha(p.edge.1)),
            hues: palette.map_or([ink.alpha(0.96); 4], |p| p.hues.map(solid)),
            ring: palette.map_or(SOUND, |p| (mix(solid(p.hues[1]), base, 0.22), mix(solid(p.hues[1]), ink, 0.25))),
            plain: false,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Input {
    pub at: Option<(f32, f32)>,
    pub pressed: bool,
    /// Botón derecho.
    pub right: bool,
    pub wheel: f32,
}

pub struct Ui<'a> {
    pub c: &'a Canvas,
    pub look: Look,
    pub input: Input,
    /// El deslizador que se está arrastrando.
    pub held: &'a Cell<u32>,
}

pub fn inside(r: D2D_RECT_F, at: Option<(f32, f32)>) -> bool {
    at.is_some_and(|(x, y)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

impl Ui<'_> {
    pub fn over(&self, r: D2D_RECT_F) -> bool {
        self.held.get() == 0 && inside(r, self.input.at)
    }

    pub fn clicked(&self, r: D2D_RECT_F) -> bool {
        self.input.pressed && self.over(r)
    }

    pub fn clicked_right(&self, r: D2D_RECT_F) -> bool {
        self.input.right && self.over(r)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, text: &str, font: Font, x: f32, y: f32, width: f32, height: f32, c: Color) {
        self.c.text(text, font, Align::Left, rect(x, y, width, height), c);
    }

    pub fn button(&self, r: D2D_RECT_F, label: &str) -> bool {
        self.c.fill(r, 8.0, if self.over(r) { self.look.hover } else { self.look.pill });
        self.c.text(label, Font::Body, Align::Center, r, self.look.text);
        self.clicked(r)
    }

    pub fn icon_button(&self, icon: Icon, x: f32, y: f32, size: f32) -> bool {
        let r = rect(x - size / 2.0, y - size / 2.0, size, size);
        if self.over(r) {
            self.c.fill(r, size * 0.3, self.look.hover);
        }
        draw_icon(self.c, icon, x, y, size * 0.5, self.look.text);
        self.clicked(r)
    }

    pub fn toggle(&self, x: f32, y: f32, value: &mut bool) -> bool {
        let r = rect(x, y, 42.0, 22.0);
        self.c.fill(r, 11.0, if *value { self.look.accent } else { self.look.hover });
        let knob = if *value { x + 31.0 } else { x + 11.0 };
        self.c.disc(knob, y + 11.0, 7.5, if *value && self.look.dark { Color(0.05, 0.05, 0.07, 1.0) } else { WHITE });
        let hit = self.clicked(grow(r, 5.0));
        *value ^= hit;
        hit
    }

    /// `id` distinto de cero y único en la ventana. Devuelve `true` si cambió.
    pub fn slider(&self, id: u32, x: f32, y: f32, width: f32, value: &mut f32) -> bool {
        let r = rect(x - 6.0, y - 11.0, width + 12.0, 22.0);
        if self.clicked(r) {
            self.held.set(id);
        }
        let mut changed = false;
        if self.held.get() == id
            && let Some((mx, _)) = self.input.at
        {
            let v = ((mx - x) / width).clamp(0.0, 1.0);
            changed = v != *value;
            *value = v;
        } else if self.input.wheel != 0.0 && self.over(r) {
            let v = (*value + self.input.wheel * 0.04).clamp(0.0, 1.0);
            changed = v != *value;
            *value = v;
        }
        let v = value.clamp(0.0, 1.0);
        self.c.fill(rect(x, y - 2.0, width, 4.0), 2.0, self.look.hover);
        self.c.fill(rect(x, y - 2.0, (width * v).max(4.0), 4.0), 2.0, self.look.accent);
        self.c.disc(x + width * v, y, 7.5, Color(0.0, 0.0, 0.0, 0.25));
        self.c.disc(x + width * v, y, 6.5, WHITE);
        changed
    }

    /// Como `slider`, con la pista blanca y el tirador alargado.
    pub fn glide(&self, id: u32, x: f32, y: f32, width: f32, value: &mut f32) -> bool {
        let r = rect(x - 6.0, y - 13.0, width + 12.0, 26.0);
        if self.clicked(r) {
            self.held.set(id);
        }
        let before = *value;
        if self.held.get() == id
            && let Some((mx, _)) = self.input.at
        {
            *value = ((mx - x - 11.0) / (width - 22.0)).clamp(0.0, 1.0);
        } else if self.input.wheel != 0.0 && self.over(r) {
            *value = (*value + self.input.wheel * 0.04).clamp(0.0, 1.0);
        }
        let knob = x + 11.0 + (width - 22.0) * value.clamp(0.0, 1.0);
        self.c.fill(rect(x, y - 2.5, width, 5.0), 2.5, self.look.hover);
        self.c.fill(rect(x, y - 2.5, knob - x, 5.0), 2.5, if self.look.plain { self.look.text } else { self.look.accent });
        self.c.fill(rect(knob - 12.0, y - 7.5, 24.0, 17.0), 8.5, Color(0.0, 0.0, 0.0, 0.22));
        self.c.fill(rect(knob - 11.0, y - 7.5, 22.0, 15.0), 7.5, WHITE);
        *value != before
    }

    /// Botones unidos, uno elegido.
    pub fn choice<T: Copy + PartialEq>(&self, right: f32, y: f32, options: &[(T, &str)], value: &mut T) -> bool {
        let widths: Vec<f32> = options.iter().map(|(_, l)| self.c.text_width(l, Font::Body) + 24.0).collect();
        let total: f32 = widths.iter().sum();
        let mut x = right - total;
        self.c.fill(rect(x - 3.0, y, total + 6.0, 30.0), 9.0, self.look.pill);
        let mut changed = false;
        for ((v, label), w) in options.iter().zip(widths) {
            let r = rect(x, y + 3.0, w, 24.0);
            let on = *v == *value;
            if on || self.over(r) {
                self.c.fill(r, 7.0, if on { self.look.hover } else { self.look.pill });
            }
            self.c.text(label, Font::Body, Align::Center, r, if on { self.look.text } else { self.look.soft });
            if !on && self.clicked(r) {
                *value = *v;
                changed = true;
            }
            x += w;
        }
        changed
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Search,
    Speaker(f32),
    Muted,
    Play,
    Pause,
    Previous,
    Next,
    Close,
    Gear,
    Sliders,
    Calculator,
    Globe,
    Down,
    Up,
    Note,
    Wifi,
    Bluetooth,
    Microphone(bool),
    Moon,
    Cup,
    Crop,
    Pulse,
    Lock,
    Grid,
    Gauge,
    Download,
    Left,
    Right,
    Sun,
    Windows,
    Share,
    Headphones,
    Screen,
    Clock,
    Power,
    Restart,
    Leave,
    Folder,
    Pencil,
    More,
    List,
    Start,
    Pin(bool),
    Gamepad,
}

/// Trazos centrados en `x`, `y` que ocupan `s`.
pub fn draw_icon(c: &Canvas, icon: Icon, x: f32, y: f32, s: f32, color: Color) {
    let h = s / 2.0;
    let w = (s * 0.1).max(1.3);
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| c.line(x + x1 * h, y + y1 * h, x + x2 * h, y + y2 * h, w, color);
    let shape = |p: &[(f32, f32)]| c.path(&p.iter().map(|(px, py)| (x + px * h, y + py * h)).collect::<Vec<_>>(), true, 0.0, color);
    let arc = |cx: f32, r: f32, from: f32, to: f32| {
        let p: Vec<_> = (0..=10).map(|i| (from + (to - from) * i as f32 / 10.0).to_radians()).map(|a| (x + (cx + r * a.cos()) * h, y + r * a.sin() * h)).collect();
        c.path(&p, false, w, color);
    };
    let curve = |cx: f32, cy: f32, r: f32, from: f32, to: f32| {
        let p: Vec<_> = (0..=14).map(|i| (from + (to - from) * i as f32 / 14.0).to_radians()).map(|a| (x + (cx + r * a.cos()) * h, y + (cy + r * a.sin()) * h)).collect();
        c.path(&p, false, w, color);
    };
    let trace = |p: &[(f32, f32)]| c.path(&p.iter().map(|(px, py)| (x + px * h, y + py * h)).collect::<Vec<_>>(), false, w, color);
    let speaker = || shape(&[(-0.95, -0.35), (-0.5, -0.35), (0.0, -0.85), (0.0, 0.85), (-0.5, 0.35), (-0.95, 0.35)]);
    match icon {
        Icon::Search => {
            c.ring(x - 0.15 * h, y - 0.15 * h, 0.6 * h, w, color);
            line(0.32, 0.32, 0.85, 0.85);
        }
        Icon::Speaker(v) => {
            speaker();
            if v > 0.0 {
                arc(0.0, 0.5, -45.0, 45.0);
            }
            if v > 0.5 {
                arc(0.0, 0.9, -48.0, 48.0);
            }
        }
        Icon::Muted => {
            speaker();
            line(0.35, -0.3, 0.95, 0.3);
            line(0.35, 0.3, 0.95, -0.3);
        }
        Icon::Play => shape(&[(-0.55, -0.85), (0.85, 0.0), (-0.55, 0.85)]),
        Icon::Pause => {
            c.fill(rect(x - 0.65 * h, y - 0.8 * h, 0.45 * h, 1.6 * h), 0.15 * h, color);
            c.fill(rect(x + 0.2 * h, y - 0.8 * h, 0.45 * h, 1.6 * h), 0.15 * h, color);
        }
        Icon::Previous => {
            shape(&[(0.8, -0.7), (-0.45, 0.0), (0.8, 0.7)]);
            line(-0.7, -0.65, -0.7, 0.65);
        }
        Icon::Next => {
            shape(&[(-0.8, -0.7), (0.45, 0.0), (-0.8, 0.7)]);
            line(0.7, -0.65, 0.7, 0.65);
        }
        Icon::Close => {
            line(-0.6, -0.6, 0.6, 0.6);
            line(-0.6, 0.6, 0.6, -0.6);
        }
        Icon::Gear => {
            c.ring(x, y, 0.55 * h, w, color);
            c.disc(x, y, 0.18 * h, color);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                line(cos * 0.65, sin * 0.65, cos * 0.92, sin * 0.92);
            }
        }
        Icon::Sliders => {
            for (row, knob) in [(-0.6, 0.35), (0.0, -0.35), (0.6, 0.1)] {
                line(-0.9, row, 0.9, row);
                c.disc(x + knob * h, y + row * h, 0.24 * h, color);
            }
        }
        Icon::Calculator => {
            c.outline(rect(x - 0.7 * h, y - 0.95 * h, 1.4 * h, 1.9 * h), 0.25 * h, w, color);
            line(-0.35, -0.5, 0.35, -0.5);
            for (px, py) in [(-0.35, 0.05), (0.0, 0.05), (0.35, 0.05), (-0.35, 0.5), (0.0, 0.5), (0.35, 0.5)] {
                c.disc(x + px * h, y + py * h, 0.1 * h, color);
            }
        }
        Icon::Globe => {
            c.ring(x, y, 0.85 * h, w, color);
            line(-0.85, 0.0, 0.85, 0.0);
            arc(-0.75, 1.1, -48.0, 48.0);
            arc(0.75, 1.1, 132.0, 228.0);
        }
        Icon::Down => c.path(&[(x - 0.65 * h, y - 0.3 * h), (x, y + 0.3 * h), (x + 0.65 * h, y - 0.3 * h)], false, w, color),
        Icon::Up => c.path(&[(x - 0.65 * h, y + 0.3 * h), (x, y - 0.3 * h), (x + 0.65 * h, y + 0.3 * h)], false, w, color),
        Icon::Wifi => {
            c.disc(x, y + 0.65 * h, 0.15 * h, color);
            for r in [0.6, 1.05, 1.5] {
                curve(0.0, 0.65, r, -135.0, -45.0);
            }
        }
        Icon::Bluetooth => trace(&[(-0.5, -0.45), (0.5, 0.45), (0.0, 0.92), (0.0, -0.92), (0.5, -0.45), (-0.5, 0.45)]),
        Icon::Microphone(on) => {
            c.outline(rect(x - 0.3 * h, y - 0.95 * h, 0.6 * h, 1.15 * h), 0.3 * h, w, color);
            curve(0.0, -0.05, 0.62, 0.0, 180.0);
            line(0.0, 0.57, 0.0, 0.92);
            line(-0.3, 0.92, 0.3, 0.92);
            if !on {
                line(-0.85, -0.8, 0.85, 0.8);
            }
        }
        Icon::Moon => {
            let side = |cx: f32, cy: f32, r: f32, from: f32, to: f32| (0..=14).map(move |i| (from + (to - from) * i as f32 / 14.0).to_radians()).map(move |a| (cx + r * a.cos(), cy + r * a.sin()));
            shape(&side(0.0, 0.0, 0.85, -75.0, -285.0).chain(side(0.45, -0.2, 0.65, 111.0, 249.0)).collect::<Vec<_>>());
        }
        Icon::Cup => {
            trace(&[(-0.75, -0.2), (-0.62, 0.65), (-0.45, 0.8), (0.2, 0.8), (0.37, 0.65), (0.5, -0.2), (-0.75, -0.2)]);
            curve(0.47, 0.2, 0.32, -80.0, 100.0);
            line(-0.35, -0.85, -0.35, -0.55);
            line(0.1, -0.85, 0.1, -0.55);
        }
        Icon::Gamepad => {
            c.outline(rect(x - 0.95 * h, y - 0.6 * h, 1.9 * h, 1.2 * h), 0.55 * h, w, color);
            line(-0.66, 0.0, -0.14, 0.0);
            line(-0.4, -0.26, -0.4, 0.26);
            c.disc(x + 0.26 * h, y + 0.17 * h, 0.13 * h, color);
            c.disc(x + 0.56 * h, y - 0.17 * h, 0.13 * h, color);
        }
        Icon::Crop => {
            trace(&[(-0.95, -0.55), (0.55, -0.55), (0.55, 0.95)]);
            trace(&[(-0.55, -0.95), (-0.55, 0.55), (0.95, 0.55)]);
        }
        Icon::Pulse => trace(&[(-0.95, 0.05), (-0.45, 0.05), (-0.15, -0.75), (0.2, 0.75), (0.45, 0.05), (0.95, 0.05)]),
        Icon::Lock => {
            c.outline(rect(x - 0.65 * h, y - 0.1 * h, 1.3 * h, 0.98 * h), 0.2 * h, w, color);
            curve(0.0, -0.45, 0.4, 180.0, 360.0);
            line(-0.4, -0.45, -0.4, -0.1);
            line(0.4, -0.45, 0.4, -0.1);
            c.disc(x, y + 0.38 * h, 0.13 * h, color);
        }
        Icon::Grid => {
            for (px, py) in [(-0.85, -0.85), (0.08, -0.85), (-0.85, 0.08), (0.08, 0.08)] {
                c.fill(rect(x + px * h, y + py * h, 0.77 * h, 0.77 * h), 0.12 * h, color);
            }
        }
        // Un medidor: el arco y su aguja.
        Icon::Gauge => {
            curve(0.0, 0.25, 0.85, -205.0, 25.0);
            line(0.0, 0.25, 0.38, -0.25);
            c.disc(x, y + 0.25 * h, 0.14 * h, color);
        }
        Icon::Download => {
            line(0.0, -0.9, 0.0, 0.3);
            trace(&[(-0.5, -0.15), (0.0, 0.35), (0.5, -0.15)]);
            trace(&[(-0.8, 0.45), (-0.8, 0.85), (0.8, 0.85), (0.8, 0.45)]);
        }
        Icon::Folder => trace(&[(-0.9, -0.7), (-0.2, -0.7), (0.05, -0.42), (0.9, -0.42), (0.9, 0.72), (-0.9, 0.72), (-0.9, -0.7)]),
        Icon::Pencil => {
            trace(&[(-0.85, 0.85), (-0.72, 0.3), (0.45, -0.87), (0.87, -0.45), (-0.3, 0.72), (-0.85, 0.85)]);
            line(0.15, -0.57, 0.57, -0.15);
        }
        Icon::More => [-0.7, 0.0, 0.7].into_iter().for_each(|px| c.disc(x + px * h, y, 0.17 * h, color)),
        Icon::List => {
            for row in [-0.65, 0.0, 0.65] {
                c.disc(x - 0.8 * h, y + row * h, 0.14 * h, color);
                line(-0.4, row, 0.9, row);
            }
        }
        // Las cuatro ventanas del menú de Windows.
        Icon::Start => {
            for (px, py) in [(-0.85, -0.85), (0.07, -0.85), (-0.85, 0.07), (0.07, 0.07)] {
                c.fill(rect(x + px * h, y + py * h, 0.78 * h, 0.78 * h), 0.06 * h, color);
            }
        }
        Icon::Pin(on) => {
            let p: Vec<_> = [(-0.45, -0.9), (0.45, -0.9), (0.32, -0.15), (0.65, 0.2), (-0.65, 0.2), (-0.32, -0.15), (-0.45, -0.9)].iter().map(|(px, py)| (x + px * h, y + py * h)).collect();
            c.path(&p, on, if on { 0.0 } else { w }, color);
            line(0.0, 0.2, 0.0, 0.92);
        }
        Icon::Left => trace(&[(0.3, -0.65), (-0.3, 0.0), (0.3, 0.65)]),
        Icon::Right => trace(&[(-0.3, -0.65), (0.3, 0.0), (-0.3, 0.65)]),
        Icon::Sun => {
            c.disc(x, y, 0.42 * h, color);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                line(cos * 0.7, sin * 0.7, cos * 0.95, sin * 0.95);
            }
        }
        Icon::Windows => {
            c.outline(rect(x - 0.95 * h, y - 0.75 * h, 1.3 * h, 1.0 * h), 0.18 * h, w, color);
            trace(&[(0.62, -0.2), (0.95, -0.2), (0.95, 0.8), (-0.35, 0.8), (-0.35, 0.52)]);
        }
        // Ondas que salen de un punto.
        Icon::Share => {
            c.disc(x, y + 0.1 * h, 0.17 * h, color);
            for r in [0.5, 0.88] {
                curve(0.0, 0.1, r, 140.0, 400.0);
            }
            line(0.0, 0.4, 0.0, 0.95);
        }
        Icon::Headphones => {
            curve(0.0, 0.05, 0.78, -180.0, 0.0);
            for side in [-0.95, 0.55] {
                c.fill(rect(x + side * h, y + 0.05 * h, 0.4 * h, 0.8 * h), 0.18 * h, color);
            }
        }
        Icon::Screen => {
            c.outline(rect(x - 0.95 * h, y - 0.75 * h, 1.9 * h, 1.2 * h), 0.18 * h, w, color);
            line(-0.4, 0.85, 0.4, 0.85);
            line(0.0, 0.45, 0.0, 0.85);
        }
        Icon::Clock => {
            c.ring(x, y, 0.88 * h, w, color);
            line(0.0, -0.5, 0.0, 0.0);
            line(0.0, 0.0, 0.38, 0.22);
        }
        Icon::Power => {
            curve(0.0, 0.08, 0.82, -55.0, 235.0);
            line(0.0, -0.95, 0.0, -0.05);
        }
        Icon::Restart => {
            curve(0.0, 0.0, 0.8, -40.0, 250.0);
            shape(&[(0.95, -0.95), (0.95, -0.2), (0.25, -0.45)]);
        }
        Icon::Leave => {
            trace(&[(0.0, -0.85), (-0.85, -0.85), (-0.85, 0.85), (0.0, 0.85)]);
            line(-0.25, 0.0, 0.9, 0.0);
            trace(&[(0.5, -0.45), (0.95, 0.0), (0.5, 0.45)]);
        }
        Icon::Note => {
            c.disc(x - 0.4 * h, y + 0.6 * h, 0.3 * h, color);
            line(-0.13, 0.6, -0.13, -0.8);
            line(-0.13, -0.8, 0.6, -0.5);
        }
    }
}

/// Los colores de un anillo: donde empieza y donde termina.
const SOUND: (Color, Color) = (Color(0.12, 0.42, 1.0, 1.0), Color(0.47, 0.84, 1.0, 1.0));
pub const TIME: (Color, Color) = (Color(0.96, 0.45, 0.1, 1.0), Color(1.0, 0.82, 0.36, 1.0));
pub const STOP: (Color, Color) = (Color(0.86, 0.16, 0.26, 1.0), Color(1.0, 0.55, 0.55, 1.0));
pub const QUIET: (Color, Color) = (Color(0.49, 0.51, 0.59, 1.0), Color(0.66, 0.68, 0.75, 1.0));

/// Un anillo grueso que se llena con `k` (0 a 1) desde arriba: la pista es su mismo color apagado, se aclara al avanzar y
/// la punta lleva sombra cuando casi cierra la vuelta.
pub fn gauge(c: &Canvas, x: f32, y: f32, radius: f32, width: f32, k: f32, colors: (Color, Color)) {
    let k = k.clamp(0.0, 1.0);
    c.ring(x, y, radius, width, colors.0.alpha(0.3));
    if k <= 0.0 {
        return;
    }
    let at = |t: f32| {
        let (sin, cos) = (t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2).sin_cos();
        (x + radius * cos, y + radius * sin)
    };
    let steps = ((14.0 + radius * 1.1) * k).ceil().max(1.0) as usize;
    let tip = |t: f32, r: f32, color: Color| {
        let (px, py) = at(t);
        c.disc(px, py, r, color);
    };
    for i in 0..steps {
        let t = |i: usize| i as f32 / steps as f32 * k;
        if i + 1 == steps && k > 0.86 {
            tip(k + width * 0.12 / (radius * std::f32::consts::TAU), width / 2.0, Color(0.0, 0.0, 0.0, 0.3));
        }
        // Cada tramo empieza un poco antes, para que no se vea la unión.
        let ((x1, y1), (x2, y2)) = (at((t(i) - 0.006).max(0.0)), at(t(i + 1)));
        if i == 0 {
            tip(0.0, width / 2.0, colors.0);
        }
        c.line(x1, y1, x2, y2, width, mix(colors.0, colors.1, (i + 1) as f32 / steps as f32));
    }
    tip(k, width / 2.0, colors.1);
}

pub fn draw_sky(c: &Canvas, sky: Sky, day: bool, x: f32, y: f32, s: f32, look: &Look) {
    let h = s / 2.0;
    let sun = Color(1.0, 0.76, 0.28, 1.0);
    let water = Color(0.38, 0.68, 1.0, 1.0);
    let line = mix(look.text, look.panel.alpha(0.0), 0.05);
    let w = (s * 0.07).max(1.3);
    let star = |cx: f32, cy: f32, r: f32| {
        if day {
            c.ring(cx, cy, r, w, sun);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                c.line(cx + cos * r * 1.5, cy + sin * r * 1.5, cx + cos * r * 1.95, cy + sin * r * 1.95, w, sun);
            }
        } else {
            // Luna: un arco grande y otro que lo muerde.
            let p = |ox: f32, oy: f32, r: f32, from: f32, to: f32| (0..=14).map(move |i| (from + (to - from) * i as f32 / 14.0).to_radians()).map(move |a| (cx + ox + r * a.cos(), cy + oy + r * a.sin()));
            let points: Vec<_> = p(0.0, 0.0, r * 1.4, -70.0, -290.0).chain(p(r * 0.75, -r * 0.35, r * 1.1, 122.0, 283.0)).collect();
            c.path(&points, true, 0.0, mix(sun, WHITE, 0.45));
        }
    };
    // El contorno de tres círculos y una base plana, trazado de una vez.
    let cloud = |cx: f32, cy: f32, k: f32| {
        let mut p = Vec::new();
        for (ox, oy, r, from, to) in [(-0.45f32, 0.1f32, 0.35f32, 90.0f32, 250.0f32), (0.0, -0.15, 0.45, 200.0, 335.0), (0.5, 0.12, 0.33, 285.0, 450.0)] {
            p.extend((0..=12).map(|i| (from + (to - from) * i as f32 / 12.0).to_radians()).map(|a| (cx + (ox + r * a.cos()) * k, cy + (oy + r * a.sin()) * k)));
        }
        p.push(p[0]);
        c.path(&p, true, 0.0, look.panel);
        c.path(&p, false, w, line);
    };
    match sky {
        Sky::Clear => star(x, y, h * 0.42),
        Sky::Partly => {
            star(x - h * 0.3, y - h * 0.3, h * 0.33);
            cloud(x + h * 0.15, y + h * 0.3, h * 0.85);
        }
        Sky::Cloudy => cloud(x, y, h),
        Sky::Fog => {
            for (i, k) in [0.6, 0.9, 0.7].into_iter().enumerate() {
                let y = y + (i as f32 - 1.0) * h * 0.5;
                c.line(x - h * k, y, x + h * k, y, w, line);
            }
        }
        Sky::Rain | Sky::Snow | Sky::Storm => {
            cloud(x, y - h * 0.25, h * 0.9);
            match sky {
                Sky::Rain => (-1..=1).for_each(|i| c.line(x + i as f32 * h * 0.4 + h * 0.08, y + h * 0.45, x + i as f32 * h * 0.4 - h * 0.08, y + h * 0.85, w, water)),
                Sky::Snow => (-1..=1).for_each(|i| c.disc(x + i as f32 * h * 0.4, y + h * 0.65, w * 0.9, water)),
                _ => c.path(&[(x + h * 0.1, y + h * 0.05), (x - h * 0.25, y + h * 0.55), (x + h * 0.02, y + h * 0.55), (x - h * 0.1, y + h), (x + h * 0.32, y + h * 0.4), (x + h * 0.05, y + h * 0.4)], true, 0.0, sun),
            }
        }
    }
}
