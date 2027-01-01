//! Todas las ventanas a la vista, en miniatura. Se dibuja una vez y solo cambia al mover el ratón; el vuelo de las
//! miniaturas a su sitio lo pinta Windows.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetWindowRect};
use windows::core::Result;

use super::draw::{Align, Canvas, Color, Font, Present, grow, rect};
use super::glass::{Glass, Spot};
use super::panel::app_picture;
use super::peek::{Sight, close_mark, sight};
use super::ui::{Input, Ui, inside};
use super::{Action, Shared};
use crate::anim::Spring;
use crate::mosaic::{Tile, arrange};

const BELOW: f32 = 36.0;

pub struct Overview {
    pub hwnd: HWND,
    canvas: Canvas,
    sights: Vec<Sight>,
    /// Dónde está de verdad cada ventana: de ahí sale su miniatura.
    from: Vec<RECT>,
    tiles: Vec<Tile>,
    screen: RECT,
    /// La pantalla sin el dock, para no taparlo.
    room: RECT,
    scale: f32,
    pub open: Spring,
    pointer: Option<(f32, f32)>,
    picked: Option<usize>,
    /// Qué ventana, si es su aspa, y si es la franja de arriba.
    hot: (Option<usize>, bool, bool),
    pub dirty: bool,
    glass: Glass,
}

impl Drop for Overview {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Overview {
    /// `windows`, de delante hacia atrás.
    pub fn new(hwnd: HWND, windows: Vec<(HWND, String)>, screen: RECT, room: RECT, scale: f32, animate: bool) -> Result<Self> {
        let mut open = Spring::new(0.0, 260.0, 1.0);
        open.target = 1.0;
        if !animate {
            open.snap();
        }
        let sights = windows.iter().map(|(w, key)| Sight::new(*w, key)).collect();
        let from = windows
            .iter()
            .map(|(w, _)| {
                let mut r = RECT::default();
                let _ = unsafe { GetWindowRect(*w, &mut r) };
                r
            })
            .collect();
        let mut all = Self { hwnd, canvas: Canvas::new()?, sights, from, tiles: vec![], screen, room, scale, open, pointer: None, picked: None, hot: (None, false, false), dirty: true, glass: Glass::default() };
        all.lay_out();
        Ok(all)
    }

    /// La zona libre, en unidades del dibujo.
    fn free(&self) -> Tile {
        let k = self.scale;
        let (x, y) = ((self.room.left - self.screen.left) as f32 / k, (self.room.top - self.screen.top) as f32 / k);
        Tile { x, y, w: (self.room.right - self.room.left) as f32 / k, h: (self.room.bottom - self.room.top) as f32 / k }
    }

    fn lay_out(&mut self) {
        let f = self.free();
        let shapes: Vec<f32> = self.sights.iter().map(|s| s.thumb.as_ref().map_or(1.6, |t| t.shape)).collect();
        self.tiles = arrange(&shapes, Tile { x: f.x + 48.0, y: f.y + 70.0, w: f.w - 96.0, h: f.h - 90.0 }, 26.0, BELOW);
    }

    fn at(&self) -> Option<usize> {
        self.tiles.iter().position(|t| inside(rect(t.x, t.y, t.w, t.h + BELOW), self.pointer))
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
        // Toda la pantalla es mucho que dibujar: solo cuando cambia algo que se ve.
        let found = self.at();
        let close = found.is_some_and(|i| {
            let t = self.tiles[i];
            inside(rect(t.x + t.w - 27.0, t.y + t.h + 5.0, 26.0, 26.0), self.pointer)
        });
        let hot = (found, close, self.pointer.is_some_and(|p| p.1 < self.free().y + 60.0));
        self.dirty |= hot != self.hot || hot.2;
        (self.hot, self.picked) = (hot, found);
    }

    pub fn arrow(&mut self, by: i32) {
        let n = self.sights.len() as i32;
        if n > 0 {
            self.picked = Some(self.picked.map_or(0, |p| (p as i32 + by).rem_euclid(n) as usize));
            self.pointer = None;
            self.dirty = true;
        }
    }

    pub fn chosen(&self) -> Option<HWND> {
        Some(self.sights.get(self.picked?)?.hwnd)
    }

    /// Quita las ventanas que ya no existen.
    pub fn keep(&mut self, alive: impl Fn(HWND) -> bool, room: RECT) {
        let before = self.sights.len();
        let mut from = std::mem::take(&mut self.from).into_iter();
        self.sights.retain(|s| {
            let r = from.next().unwrap_or_default();
            let stays = alive(s.hwnd);
            if stays {
                self.from.push(r);
            }
            stays
        });
        if self.sights.len() != before || room != self.room {
            self.room = room;
            self.lay_out();
            self.picked = self.at();
            self.dirty = true;
        }
    }

    /// Mueve las miniaturas; no hace falta volver a dibujar el fondo.
    pub fn fly(&mut self) {
        let (k, v) = (self.scale, self.open.value.clamp(0.0, 1.0));
        // Las de delante se colocan al final: quedan encima mientras se cruzan.
        for i in (0..self.sights.len()).rev() {
            let (t, a) = (self.tiles[i], self.from[i]);
            let to = (self.screen.left as f32 + t.x * k, self.screen.top as f32 + t.y * k, t.w * k, t.h * k);
            let mix = |a: i32, b: f32| a as f32 + (b - a as f32) * v;
            let (x, y) = (mix(a.left, to.0).round() as i32, mix(a.top, to.1).round() as i32);
            let (w, h) = (mix(a.right - a.left, to.2).round() as i32, mix(a.bottom - a.top, to.3).round() as i32);
            if let Some(thumb) = &mut self.sights[i].thumb {
                thumb.place(RECT { left: x, top: y, right: x + w, bottom: y + h });
            }
        }
    }

    pub fn draw(&mut self, shared: &Shared, pressed: bool) -> Result<Vec<Action>> {
        self.dirty = false;
        let k = self.scale;
        let (pw, ph) = (self.screen.right - self.screen.left, self.screen.bottom - self.screen.top);
        let (w, h) = (pw as f32 / k, ph as f32 / k);
        let at = POINT { x: self.screen.left, y: self.screen.top };
        let (mut actions, held) = (Vec::new(), Cell::new(0));
        let input = Input { at: self.pointer, pressed, ..Default::default() };
        let free = self.free();
        let (sights, tiles, picked) = (&self.sights, &self.tiles, self.picked);
        self.canvas.frame(self.hwnd, Present::Layered { at, alpha: 1.0 }, pw, ph, k, |c| {
            let look = shared.look;
            let glass = look.shine > 0.0;
            c.fill(rect(0.0, 0.0, w, h), 0.0, look.solid.alpha(if glass { 0.5 } else { 0.92 }));
            let ui = Ui { c, look, input, held: &held };
            let label = match sights.len() {
                0 => "No hay ventanas abiertas".into(),
                1 => "1 ventana".into(),
                n => format!("{n} ventanas"),
            };
            c.text(&label, Font::Title, Align::Center, rect(free.x, free.y + 20.0, free.w, 32.0), look.text);
            let mut busy = false;
            let desks = rect(free.x + free.w - 206.0, free.y + 20.0, 166.0, 32.0);
            if ui.button(desks, "Escritorios de Windows") {
                actions.push(Action::Desktops);
                busy = true;
            }
            for (i, (s, t)) in sights.iter().zip(tiles).enumerate() {
                let r = rect(t.x, t.y, t.w, t.h);
                if picked == Some(i) {
                    c.fill(grow(rect(t.x, t.y, t.w, t.h + BELOW - 4.0), 8.0), 14.0, look.hover);
                    c.outline(grow(r, 2.0), 9.0, 2.5, look.accent);
                }
                if s.thumb.is_none() {
                    sight(c, shared, s, r, k);
                } else {
                    c.fill(r, 8.0, Color(0.0, 0.0, 0.0, 0.18));
                }
                let close = picked == Some(i) && input.at.is_some();
                let room = t.w - if close { 34.0 } else { 0.0 };
                let text = c.text_width(&s.title, Font::Label).min(room - 28.0).max(10.0);
                let left = t.x + (room - text - 26.0).max(0.0) / 2.0;
                app_picture(c, &look, &s.key, &s.title, rect(left, t.y + t.h + 9.0, 19.0, 19.0), 2.0 * k);
                ui.text(&s.title, Font::Label, left + 26.0, t.y + t.h + 7.0, text + 2.0, 23.0, look.text);
                if close && close_mark(&ui, t.x + t.w - 14.0, t.y + t.h + 18.0) {
                    actions.push(Action::CloseWindow(s.hwnd));
                    busy = true;
                } else if ui.clicked(rect(t.x, t.y, t.w, t.h + BELOW)) {
                    actions.push(Action::Activate(s.hwnd));
                    busy = true;
                }
            }
            if pressed && !busy {
                actions.push(Action::ClosePanel);
            }
        })?;
        let spot = Spot { at, shapes: vec![(rect(0.0, 0.0, w, h), 0.0)], scale: k, alpha: 1.0 };
        self.glass.lay(shared.engine.as_ref(), self.hwnd, (shared.look.shine > 0.0).then_some(spot));
        Ok(actions)
    }
}
