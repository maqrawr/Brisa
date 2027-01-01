//! Las ventanas de una app, en miniatura sobre su icono. No toma el foco: aparece y se va con el ratón.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, IsIconic};
use windows::core::Result;

use super::draw::{Align, Canvas, Font, Present, grow, rect};
use super::glass::{Glass, Spot};
use super::panel::{app_picture, shadow, surface};
use super::thumb::{Thumb, title};
use super::ui::{Icon, Input, Ui, draw_icon, inside};
use super::{Action, Shared};
use crate::config::Edge;
use crate::layout::{self, Area};

const MARGIN: f32 = 14.0;
const PAD: f32 = 10.0;
const CELL: f32 = 214.0;
const HEAD: f32 = 28.0;
const PICTURE: f32 = 124.0;
const FOOT: f32 = 34.0;

/// Una ventana de otra app, lista para enseñarla.
pub struct Sight {
    pub hwnd: HWND,
    pub key: String,
    pub title: String,
    pub thumb: Option<Thumb>,
    minimized: bool,
}

impl Sight {
    pub fn new(hwnd: HWND, key: &str) -> Self {
        Self { hwnd, key: key.into(), title: title(hwnd), thumb: Thumb::new(hwnd), minimized: unsafe { IsIconic(hwnd) }.as_bool() }
    }
}

pub struct Peek {
    pub hwnd: HWND,
    canvas: Canvas,
    pub key: String,
    name: String,
    sights: Vec<Sight>,
    /// Las que no caben.
    more: usize,
    /// De qué lado sale, el punto en que se apoya y la parte de la pantalla que puede usar.
    edge: Edge,
    anchor: (i32, i32),
    room: Area,
    scale: f32,
    pointer: Option<(f32, f32)>,
    glass: Glass,
}

impl Drop for Peek {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Peek {
    pub fn new(hwnd: HWND, key: &str, name: &str, windows: &[HWND], (edge, anchor): (Edge, (i32, i32)), room: Area, scale: f32) -> Result<Self> {
        let fit = (((room.2 - room.0) as f32 / scale - MARGIN * 2.0 - PAD * 2.0) / CELL).floor().clamp(1.0, 7.0) as usize;
        Ok(Self {
            hwnd,
            canvas: Canvas::new()?,
            key: key.into(),
            name: name.into(),
            sights: windows.iter().take(fit).map(|w| Sight::new(*w, key)).collect(),
            more: windows.len().saturating_sub(fit),
            edge,
            anchor,
            room,
            scale,
            pointer: None,
            glass: Glass::default(),
        })
    }

    /// `true` si sigue enseñando justo estas ventanas.
    pub fn shows(&self, windows: &[HWND]) -> bool {
        windows.len() == self.sights.len() + self.more && windows.iter().zip(&self.sights).all(|(a, b)| *a == b.hwnd)
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
    }

    pub fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub fn draw(&mut self, shared: &Shared, pressed: bool) -> Result<Vec<Action>> {
        let (w, h) = (CELL * self.sights.len() as f32 + PAD * 2.0, PAD + HEAD + PICTURE + FOOT);
        let k = self.scale;
        let (pw, ph) = (((w + MARGIN * 2.0) * k).ceil() as i32, ((h + MARGIN * 2.0) * k).ceil() as i32);
        let (x, y) = layout::beside(self.edge, self.anchor, (pw, ph), self.room);
        let at = POINT { x, y };
        let mut actions = Vec::new();
        let (sights, held) = (&self.sights, Cell::new(0));
        let input = Input { at: self.pointer, pressed, ..Default::default() };
        let places = self.canvas.frame(self.hwnd, Present::Layered { at, alpha: 1.0 }, pw, ph, k, |c| {
            let look = shared.look;
            let card = rect(MARGIN, MARGIN, w, h);
            shadow(c, card, 18.0);
            surface(c, card, 18.0, look.panel, &look);
            if look.shine == 0.0 {
                c.outline(grow(card, -0.5), 17.5, 1.0, look.edge);
            }
            let ui = Ui { c, look, input, held: &held };
            let mut places = Vec::new();
            for (i, s) in sights.iter().enumerate() {
                let cell = rect(MARGIN + PAD + CELL * i as f32, MARGIN + PAD - 4.0, CELL, HEAD + PICTURE + 10.0);
                let over = inside(cell, input.at);
                if over {
                    c.fill(grow(cell, -1.0), 12.0, look.hover);
                }
                let close = rect(cell.right - 30.0, cell.top + 3.0, 24.0, 24.0);
                ui.text(&s.title, Font::Label, cell.left + 10.0, cell.top + 2.0, CELL - if over { 44.0 } else { 20.0 }, HEAD - 2.0, look.text);
                let area = rect(cell.left + 8.0, cell.top + HEAD + 2.0, CELL - 16.0, PICTURE);
                places.push(sight(c, shared, s, area, k));
                if over && ui.icon_button(Icon::Close, (close.left + close.right) / 2.0, (close.top + close.bottom) / 2.0, 24.0) {
                    actions.push(Action::CloseWindow(s.hwnd));
                } else if ui.clicked(cell) {
                    actions.push(Action::Activate(s.hwnd));
                }
            }
            let foot = MARGIN + h - FOOT + 5.0;
            let name = if self.more > 0 { format!("{}  ·  {} más", self.name, self.more) } else { self.name.clone() };
            ui.text(&name, Font::Date, MARGIN + PAD + 10.0, foot, w - 110.0, 24.0, look.soft);
            let all = rect(MARGIN + w - PAD - 74.0, foot, 74.0, 24.0);
            if ui.over(all) {
                c.fill(all, 8.0, look.hover);
            }
            c.text("Ver todas", Font::Date, Align::Center, all, look.text);
            if ui.clicked(all) {
                actions.push(Action::Overview);
            }
            places
        })?;
        for (s, r) in self.sights.iter_mut().zip(places) {
            if let Some(t) = &mut s.thumb {
                let px = |v: f32, o: i32| o + (v * k).round() as i32;
                t.place(RECT { left: px(r.left, at.x), top: px(r.top, at.y), right: px(r.right, at.x), bottom: px(r.bottom, at.y) });
            }
        }
        let spot = Spot { at, shapes: vec![(rect(MARGIN, MARGIN, w, h), 18.0)], scale: k, alpha: 1.0 };
        self.glass.lay(shared.engine.as_ref(), self.hwnd, (shared.look.shine > 0.0).then_some(spot));
        Ok(actions)
    }
}

type Rect = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

/// El sitio de la miniatura dentro de `area`. Si no hay, dibuja el icono de la app.
pub fn sight(c: &Canvas, shared: &Shared, s: &Sight, area: Rect, scale: f32) -> Rect {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if let Some(t) = &s.thumb {
        let (tw, th) = if t.shape > w / h { (w, w / t.shape) } else { (h * t.shape, h) };
        return rect(area.left + (w - tw) / 2.0, area.top + (h - th) / 2.0, tw, th);
    }
    let look = shared.look;
    c.fill(area, 9.0, look.pill);
    let (x, y, size) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0, (h * 0.42).clamp(30.0, 72.0));
    app_picture(c, &look, &s.key, &s.title, rect(x - size / 2.0, y - size / 2.0 - 8.0, size, size), scale);
    if s.minimized {
        c.text("Minimizada", Font::Date, Align::Center, rect(area.left, y + size / 2.0 - 4.0, w, 20.0), look.soft);
    }
    area
}

/// Un aspa sobre una miniatura.
pub fn close_mark(ui: &Ui, x: f32, y: f32) -> bool {
    let r = rect(x - 13.0, y - 13.0, 26.0, 26.0);
    ui.c.fill(r, 13.0, if ui.over(r) { ui.look.hover } else { ui.look.pill });
    draw_icon(ui.c, Icon::Close, x, y, 12.0, ui.look.text);
    ui.clicked(r)
}
