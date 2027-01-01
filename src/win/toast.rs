//! Los avisos de las descargas, en la esquina de abajo a la derecha. No toman el foco.

use std::cell::Cell;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
use windows::core::Result;

use super::draw::{Align, Canvas, Font, Present, grow, rect};
use super::glass::{Glass, Spot};
use super::panel::{app_picture, shadow, surface};
use super::ui::{Icon, Input, TIME, Ui, draw_icon, gauge};
use super::{Action, Shared, TimerDoes};
use crate::anim::Spring;
use crate::timer;
use crate::downloads::{Download, State, size};

const MARGIN: f32 = 14.0;
const WIDTH: f32 = 356.0;
const ROW: f32 = 96.0;

pub struct Toast {
    pub hwnd: HWND,
    canvas: Canvas,
    /// Esquina de abajo a la derecha.
    pub corner: (i32, i32),
    pub scale: f32,
    pub open: Spring,
    pointer: Option<(f32, f32)>,
    glass: Glass,
}

impl Drop for Toast {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Toast {
    pub fn new(hwnd: HWND, corner: (i32, i32), scale: f32, animate: bool) -> Result<Self> {
        let mut open = Spring::new(0.0, 320.0, 0.85);
        open.target = 1.0;
        if !animate {
            open.snap();
        }
        Ok(Self { hwnd, canvas: Canvas::new()?, corner, scale, open, pointer: None, glass: Glass::default() })
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        self.pointer = at.map(|(x, y)| (x as f32 / self.scale, y as f32 / self.scale));
    }

    pub fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub fn draw(&mut self, shared: &Shared, list: &[Download], pressed: bool) -> Result<Vec<Action>> {
        let (k, v) = (self.scale, self.open.value);
        let rang = shared.timer.filter(|t| t.rang);
        let offered = shared.offered();
        let above = rang.is_some() as usize;
        let first = above + offered.is_some() as usize;
        let h = ROW * (list.len() + first).max(1) as f32;
        let (pw, ph) = (((WIDTH + MARGIN * 2.0) * k).ceil() as i32, ((h + MARGIN * 2.0) * k).ceil() as i32);
        let at = POINT { x: self.corner.0 - pw + ((1.0 - v) * 40.0 * k) as i32, y: self.corner.1 - ph };
        let (mut actions, held) = (Vec::new(), Cell::new(0));
        let input = Input { at: self.pointer, pressed, ..Default::default() };
        self.canvas.frame(self.hwnd, Present::Layered { at, alpha: v }, pw, ph, k, |c| {
            let look = shared.look;
            let card = rect(MARGIN, MARGIN, WIDTH, h);
            shadow(c, card, 18.0);
            surface(c, card, 18.0, look.panel, &look);
            if look.shine == 0.0 {
                c.outline(grow(card, -0.5), 17.5, 1.0, look.edge);
            }
            let ui = Ui { c, look, input, held: &held };
            if let Some(t) = &rang {
                let y = MARGIN;
                gauge(c, MARGIN + 34.0, y + 32.0, 14.0, 6.0, 1.0, TIME);
                ui.text("Se acabó el tiempo", Font::Label, MARGIN + 64.0, y + 13.0, 220.0, 20.0, look.text);
                ui.text(&format!("Temporizador de {}", timer::text(t.total)), Font::Date, MARGIN + 64.0, y + 32.0, 220.0, 18.0, look.soft);
                let mut right = MARGIN + WIDTH - 12.0;
                for (label, does) in [("Listo", TimerDoes::Cancel), ("Repetir", TimerDoes::Again)] {
                    let w = c.text_width(label, Font::Label) + 26.0;
                    let r = rect(right - w, y + 58.0, w, 28.0);
                    right -= w + 6.0;
                    c.fill(r, 14.0, if ui.over(r) { look.hover } else { look.pill });
                    c.text(label, Font::Label, Align::Center, r, look.text);
                    if ui.clicked(r) {
                        actions.push(Action::Timer(does));
                    }
                }
            }
            if let Some(v) = offered {
                let y = MARGIN + ROW * above as f32;
                if above > 0 {
                    c.fill(rect(MARGIN + 16.0, y, WIDTH - 32.0, 1.0), 0.0, look.hover);
                }
                c.disc(MARGIN + 34.0, y + 32.0, 18.0, look.hover);
                draw_icon(c, Icon::Download, MARGIN + 34.0, y + 32.0, 19.0, look.text);
                ui.text(&format!("Ya salió Brisa {v}"), Font::Label, MARGIN + 64.0, y + 13.0, WIDTH - 80.0, 20.0, look.text);
                ui.text(&format!("Tienes la {}. Tus ajustes se conservan", super::install::VERSION), Font::Date, MARGIN + 64.0, y + 32.0, WIDTH - 80.0, 18.0, look.soft);
                let mut right = MARGIN + WIDTH - 12.0;
                for (label, skip) in [("Descargar", false), ("Ahora no", true)] {
                    let w = c.text_width(label, Font::Label) + 26.0;
                    let r = rect(right - w, y + 58.0, w, 28.0);
                    right -= w + 6.0;
                    c.fill(r, 14.0, if ui.over(r) { look.hover } else { look.pill });
                    c.text(label, Font::Label, Align::Center, r, look.text);
                    if ui.clicked(r) {
                        actions.push(if skip { Action::SkipUpdate } else { Action::Update });
                    }
                }
            }
            for (i, d) in list.iter().enumerate().map(|(i, d)| (i + first, d)) {
                let y = MARGIN + ROW * i as f32;
                if i > 0 {
                    c.fill(rect(MARGIN + 16.0, y, WIDTH - 32.0, 1.0), 0.0, look.hover);
                }
                let path = PathBuf::from(&d.file);
                let done = d.state == State::Done;
                let tile = rect(MARGIN + 16.0, y + 14.0, 36.0, 36.0);
                let title = d.title();
                let progress = d.progress().filter(|_| !done);
                if done {
                    app_picture(c, &look, &d.file, &title, tile, 2.0);
                } else {
                    c.disc(tile.left + 18.0, tile.top + 18.0, 18.0, look.hover);
                    draw_icon(c, if d.sender.is_some() { Icon::Share } else { Icon::Download }, tile.left + 18.0, tile.top + 18.0, 19.0, look.text);
                }
                let sender = d.sender.as_ref().map(|s| s.name.as_str());
                ui.text(&title, Font::Label, tile.right + 12.0, y + 13.0, WIDTH - 108.0, 20.0, look.text);
                let status = match (d.state, sender) {
                    (State::Done, Some(_)) => format!("Recibido  ·  {}", size(d.bytes)),
                    (State::Done, None) => format!("Descarga lista  ·  {}", size(d.bytes)),
                    (_, Some(name)) => format!("Recibiendo de {name}"),
                    _ if d.speed >= 1000.0 => format!("{}  ·  {}/s", size(d.bytes), size(d.speed as u64)),
                    _ => format!("Descargando  ·  {}", size(d.bytes)),
                };
                ui.text(&status, Font::Date, tile.right + 12.0, y + 32.0, WIDTH - 90.0, 18.0, look.soft);
                if progress.is_none() && ui.icon_button(Icon::Close, MARGIN + WIDTH - 24.0, y + 24.0, 24.0) {
                    actions.push(Action::DismissDownload(d.file.clone()));
                }
                let mut right = MARGIN + WIDTH - 12.0;
                let mut link = |label: &str| {
                    let w = c.text_width(label, Font::Label) + 22.0;
                    let r = rect(right - w, y + 58.0, w, 28.0);
                    right -= w + 6.0;
                    c.fill(r, 14.0, if ui.over(r) { look.hover } else { look.pill });
                    c.text(label, Font::Label, Align::Center, r, look.text);
                    ui.clicked(r)
                };
                if let (Some((k, left)), Some(s)) = (progress, &d.sender) {
                    if link("Cancelar") {
                        actions.push(Action::CancelShare(s.id));
                    }
                    let bar = rect(MARGIN + 16.0, y + 70.0, 150.0, 5.0);
                    c.fill(bar, 2.5, look.hover);
                    c.fill(rect(bar.left, bar.top, (150.0 * k).max(5.0), 5.0), 2.5, look.text);
                    let left = left.map_or(String::new(), |s| if s < 60 { format!("  ·  {s} s") } else { format!("  ·  {} min", s.div_ceil(60)) });
                    ui.text(&format!("{}%{left}", (k * 100.0).round()), Font::Date, bar.right + 10.0, y + 63.0, 90.0, 19.0, look.soft);
                    continue;
                }
                if done && link("Abrir") {
                    actions.push(Action::Launch(d.file.clone()));
                    actions.push(Action::DismissDownload(d.file.clone()));
                }
                if link("Mostrar en carpeta") {
                    actions.push(Action::Reveal(path));
                }
            }
        })?;
        let spot = Spot { at, shapes: vec![(rect(MARGIN, MARGIN, WIDTH, h), 18.0)], scale: k, alpha: v };
        self.glass.lay(shared.engine.as_ref(), self.hwnd, (shared.look.shine > 0.0).then_some(spot));
        Ok(actions)
    }
}
