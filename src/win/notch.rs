//! La música como una muesca en el borde superior de la pantalla. Crece al acercar el ratón.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::core::Result;

use super::draw::{Align, Canvas, Color, Font, Present, rect};
use super::glass::{Glass, Spot};
use super::media::{Command, Track};
use super::ui::{Icon, Input, Ui, draw_icon};
use super::{Action, Shared};
use crate::anim::Spring;
use crate::config::MusicPlace;

const WIDTH: f32 = 470.0;
const HEIGHT: f32 = 170.0;
const SMALL: (f32, f32) = (300.0, 36.0);
const LARGE: (f32, f32) = (430.0, 142.0);

pub struct Notch {
    pub hwnd: HWND,
    canvas: Canvas,
    pub area: RECT,
    pub scale: f32,
    /// 0 = escondida, 1 = a la vista.
    pub shown: Spring,
    pub grown: Spring,
    held: Cell<u32>,
    pointer: Option<(f32, f32)>,
    /// La última canción: se sigue viendo mientras la muesca se esconde.
    track: Option<Track>,
    pub glass: Glass,
}

/// La portada, o una nota si no hay.
pub fn cover(c: &Canvas, look: &super::ui::Look, t: &Track, r: D2D_RECT_F, radius: f32) {
    let picture = t.cover.as_ref().and_then(|v| c.cached_last("portada", v.id, || Some((*v.picture).clone())));
    match picture {
        Some(b) => c.image_rounded(&b, r, radius, 1.0),
        None => {
            c.fill(r, radius, look.hover);
            draw_icon(c, Icon::Note, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left) * 0.45, look.text);
        }
    }
}

/// El fondo de la música: vivo con los colores de la portada, o un color liso.
pub fn backdrop(c: &Canvas, shared: &Shared, r: D2D_RECT_F, radius: f32, opacity: f32, plain: Color) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let live = shared.aura.as_ref().filter(|_| shared.config.music_aura).and_then(|a| {
        let beat = shared.levels.iter().sum::<f32>() / 4.0;
        c.bitmap(&a.paint((w / 7.0).ceil().max(2.0) as u32, (h / 7.0).ceil().max(2.0) as u32, beat)).ok()
    });
    match live {
        Some(b) => c.image_rounded(&b, r, radius, opacity),
        None => c.fill(r, radius, plain),
    }
}

/// Barras que siguen la música.
pub fn waves(c: &Canvas, levels: &[f32; 4], x: f32, y: f32, height: f32, color: Color) {
    for (i, v) in levels.iter().enumerate() {
        let h = (height * v).max(3.0);
        c.fill(rect(x + i as f32 * 5.0, y - h / 2.0, 3.0, h), 1.5, color);
    }
}

impl Notch {
    pub fn new(hwnd: HWND, area: RECT, scale: f32) -> Result<Self> {
        Ok(Self {
            hwnd,
            canvas: Canvas::new()?,
            area,
            scale,
            shown: Spring::new(0.0, 260.0, 0.85),
            grown: Spring::new(0.0, 380.0, 0.78),
            held: Cell::new(0),
            pointer: None,
            track: None,
            glass: Glass::default(),
        })
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
        if self.held.get() == 0 {
            self.grown.target = if self.pointer.is_some() { 1.0 } else { 0.0 };
        }
    }

    pub fn release(&mut self) {
        self.held.set(0);
        self.pointer(self.pointer.map(|(x, y)| ((x * self.scale) as i32, (y * self.scale) as i32)));
    }

    pub fn draw(&mut self, shared: &Shared, pressed: bool, wheel: f32) -> Result<Vec<Action>> {
        if let Some(t) = &shared.track {
            self.track = Some(t.clone());
        }
        let mut actions = Vec::new();
        let Some(t) = &self.track else { return Ok(actions) };
        // Recogida, la ventana también es pequeña: se redibuja a menudo mientras suena música.
        let resting = self.grown.settled() && self.grown.target == 0.0;
        let (width, height) = if resting { (SMALL.0 + 40.0, SMALL.1 + 16.0) } else { (WIDTH, HEIGHT) };
        let (pw, ph) = ((width * self.scale).ceil() as i32, (height * self.scale).ceil() as i32);
        let at = POINT { x: (self.area.left + self.area.right - pw) / 2, y: self.area.top };
        let input = Input { at: self.pointer, pressed, wheel, ..Default::default() };
        let k = self.grown.value;
        let grow = |a: f32, b: f32| a + (b - a) * k;
        let (w, h) = (grow(SMALL.0, LARGE.0), grow(SMALL.1, LARGE.1));
        let up = (1.0 - self.shown.value) * (h + 14.0);
        let radius = grow(14.0, 26.0);
        let x = (width - w) / 2.0;
        let shine = shared.look_for_music.shine;
        self.canvas.frame(self.hwnd, Present::Layered { at, alpha: 1.0 }, pw, ph, self.scale, |c| {
            let look = shared.look_for_music;
            // La parte de arriba queda fuera de la pantalla: solo se redondea la de abajo.
            let body = rect(x, -radius * 2.0 - up, w, h + radius * 2.0);
            super::panel::shadow(c, body, radius);
            let live = shared.config.music_aura && shared.aura.is_some();
            // Con los colores de la portada encima, el vidrio necesita menos tinte.
            super::panel::surface(c, body, radius, if live && shine > 0.0 { look.panel.alpha(0.4) } else { look.panel }, &look);
            if live {
                backdrop(c, shared, rect(x, -up - radius, w, h + radius), radius, if shine > 0.0 { 0.62 } else { 1.0 }, look.panel);
            }
            let ui = Ui { c, look, input, held: &self.held };
            if wheel != 0.0 {
                actions.push(Action::Volume(shared.audio.volume + wheel * 0.04));
            }
            let toggle = if t.playing { Icon::Pause } else { Icon::Play };
            let mut run = |icon, x, y, size, command| {
                if ui.icon_button(icon, x, y, size) {
                    actions.push(Action::Media(command));
                }
            };
            if k < 0.45 {
                let y = h / 2.0 - 1.0 - up;
                let art = rect(x + 12.0, y - 11.0, 22.0, 22.0);
                cover(c, &look, t, art, 6.0);
                let end = x + w - if t.playing && shared.config.music_waves { 42.0 } else { 14.0 };
                ui.text(&t.title, Font::Label, x + 44.0, y - 11.0, end - x - 50.0, 22.0, look.text);
                if t.playing && shared.config.music_waves {
                    waves(c, &shared.levels, end + 4.0, y, 16.0, look.accent);
                }
            } else {
                let top = 16.0 - up;
                cover(c, &look, t, rect(x + 18.0, top, 62.0, 62.0), 12.0);
                ui.text(&t.title, Font::Time, x + 94.0, top + 8.0, w - 160.0, 22.0, look.text);
                ui.text(&t.artist, Font::Body, x + 94.0, top + 31.0, w - 160.0, 20.0, look.soft);
                if t.playing && shared.config.music_waves {
                    waves(c, &shared.levels, x + w - 40.0, top + 30.0, 24.0, look.accent);
                }
                let y = top + 98.0;
                let middle = x + w / 2.0;
                run(Icon::Previous, middle - 44.0, y, 34.0, Command::Previous);
                run(toggle, middle, y, 38.0, Command::Toggle);
                run(Icon::Next, middle + 44.0, y, 34.0, Command::Next);
                if ui.icon_button(Icon::Down, x + w - 30.0, y, 30.0) {
                    actions.push(Action::Music(MusicPlace::Dock));
                }
                if let (Some(p), Some((now, end))) = (t.progress(), t.times()) {
                    let line = rect(x + 60.0, top + 72.0, w - 120.0, 4.0);
                    c.fill(line, 2.0, look.hover);
                    c.fill(rect(line.left, line.top, (w - 120.0) * p, 4.0), 2.0, look.accent);
                    c.text(&now, Font::Date, Align::Right, rect(x + 10.0, top + 65.0, 42.0, 18.0), look.soft);
                    ui.text(&end, Font::Date, line.right + 8.0, top + 65.0, 42.0, 18.0, look.soft);
                    if ui.clicked(super::draw::grow(line, 6.0))
                        && let Some((mx, _)) = input.at
                    {
                        actions.push(Action::Media(Command::Seek((mx - line.left) / (w - 120.0))));
                    }
                }
            }
        })?;
        let away = self.shown.target == 0.0 && self.shown.settled();
        let spot = Spot { at, shapes: vec![(rect(x, -radius * 2.0 - up, w, h + radius * 2.0), radius)], scale: self.scale, alpha: 1.0 };
        self.glass.lay(shared.engine.as_ref(), self.hwnd, (shine > 0.0 && !away).then_some(spot));
        Ok(actions)
    }
}
