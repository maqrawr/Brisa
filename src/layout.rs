//! Geometría del dock, sin nada de Windows. Todo en píxeles independientes (96 ppp).

use crate::config::{Edge, Shape};

pub const PAD: f32 = 8.0;
#[cfg(test)]
pub const SLOT: f32 = 50.0;
pub const CLOCK: f32 = 132.0;
/// Cuánto crece el icono bajo el cursor.
pub const MAX_SCALE: f32 = 1.6;
/// Distancia a la que deja de notarse el aumento.
pub const REACH: f32 = 150.0;

/// Las medidas de la barra según dónde va y qué forma tiene.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub edge: Edge,
    pub shape: Shape,
    /// De su borde de fuera al de dentro.
    pub thick: f32,
    pub icon: f32,
    pub slot: f32,
    /// Aire hasta el borde de la pantalla.
    pub margin: f32,
    pub radius: f32,
    /// Lo que se deja libre a cada lado de una pieza.
    pub inset: f32,
}

/// Cómo se reparten los datos dentro de cada pieza.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Flow {
    Wide,
    /// Una sola línea.
    Line,
    /// Apilados.
    Tall,
}

impl Bar {
    pub fn new(edge: Edge, shape: Shape) -> Self {
        let (thick, icon, slot, margin, radius, inset) = match (shape, edge.upright()) {
            (Shape::Floating, _) => (58.0, 40.0, 50.0, 12.0, 20.0, 6.0),
            (Shape::Full, _) => (56.0, 36.0, 46.0, 0.0, 0.0, 5.0),
            (Shape::Slim, false) => (32.0, 20.0, 32.0, 0.0, 0.0, 3.0),
            (Shape::Slim, true) => (46.0, 26.0, 38.0, 0.0, 0.0, 3.0),
        };
        Self { edge, shape, thick, icon, slot, margin, radius, inset }
    }

    pub fn floats(&self) -> bool {
        self.shape == Shape::Floating
    }

    pub fn flow(&self) -> Flow {
        match (self.edge.upright(), self.shape) {
            (true, _) => Flow::Tall,
            (_, Shape::Slim) => Flow::Line,
            _ => Flow::Wide,
        }
    }

    /// De la pantalla al borde de dentro de la barra.
    pub fn depth(&self) -> f32 {
        self.margin + self.thick
    }

    /// Lo que se reserva para que las ventanas no queden debajo.
    pub fn reserves(&self) -> f32 {
        self.depth() + if self.floats() { 6.0 } else { 0.0 }
    }
}

/// Un rectángulo de la pantalla: izquierda, arriba, derecha y abajo.
pub type Area = (i32, i32, i32, i32);

/// Lo que queda de `area` al quitarle una franja en ese borde.
pub fn without(area: Area, edge: Edge, strip: i32) -> Area {
    let (l, t, r, b) = area;
    match edge {
        Edge::Bottom => (l, t, r, b - strip),
        Edge::Top => (l, t + strip, r, b),
        Edge::Left => (l + strip, t, r, b),
        Edge::Right => (l, t, r - strip, b),
    }
}

/// Solo la franja de ese borde.
pub fn strip(area: Area, edge: Edge, size: i32) -> Area {
    let (l, t, r, b) = area;
    match edge {
        Edge::Bottom => (l, b - size, r, b),
        Edge::Top => (l, t, r, t + size),
        Edge::Left => (l, t, l + size, b),
        Edge::Right => (r - size, t, r, b),
    }
}

/// Dónde empieza una ventana de ese tamaño que sale de `edge` y toca `anchor`, sin pasarse de `room` a lo largo.
pub fn beside(edge: Edge, anchor: (i32, i32), (w, h): (i32, i32), room: Area) -> (i32, i32) {
    let along = |middle: i32, size: i32, low: i32, high: i32| (middle - size / 2).clamp(low, (high - size).max(low));
    let (x, y) = (along(anchor.0, w, room.0, room.2), along(anchor.1, h, room.1, room.3));
    match edge {
        Edge::Bottom => (x, anchor.1 - h),
        Edge::Top => (x, anchor.1),
        Edge::Left => (anchor.0, y),
        Edge::Right => (anchor.0 - w, y),
    }
}

/// Alarga un hueco para que la barra llene `length`.
pub fn stretch(slots: &mut [Slot], gap: usize, length: f32) {
    let extra = length - rest_width(slots);
    if let Some(s) = slots.get_mut(gap) {
        s.width += extra.max(0.0);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub width: f32,
    pub magnifies: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub left: f32,
    pub width: f32,
    pub scale: f32,
}

impl Placed {
    pub fn center(&self) -> f32 {
        self.left + self.width / 2.0
    }
}

pub struct Layout {
    pub left: f32,
    pub right: f32,
    pub items: Vec<Placed>,
}

pub fn rest_width(slots: &[Slot]) -> f32 {
    slots.iter().map(|s| s.width).sum::<f32>() + PAD * 2.0
}

fn falloff(distance: f32) -> f32 {
    let d = (distance / REACH).abs().min(1.0);
    (d * std::f32::consts::FRAC_PI_2).cos().powi(2)
}

/// Coloca las casillas centradas en `center`. El aumento se calcula sobre las posiciones en reposo y luego se desplaza
/// todo para que el punto bajo el cursor no se mueva: así el icono señalado nunca "huye" ni tiembla.
pub fn layout(slots: &[Slot], center: f32, cursor: f32, amount: f32) -> Layout {
    let total = rest_width(slots);
    let rest_left = center - total / 2.0;
    let cursor = cursor.clamp(rest_left, rest_left + total);

    let mut rest_x = rest_left + PAD;
    let mut x = rest_x;
    let mut mapped = if cursor <= rest_x { Some(cursor) } else { None };
    let mut items = Vec::with_capacity(slots.len());
    for s in slots {
        let gain = if s.magnifies { (MAX_SCALE - 1.0) * amount * falloff(cursor - (rest_x + s.width / 2.0)) } else { 0.0 };
        let scale = 1.0 + gain;
        let width = s.width * scale;
        if mapped.is_none() && cursor <= rest_x + s.width {
            mapped = Some(x + (cursor - rest_x) * scale);
        }
        items.push(Placed { left: x, width, scale });
        rest_x += s.width;
        x += width;
    }
    let shift = cursor - mapped.unwrap_or(x + (cursor - rest_x));
    for p in &mut items {
        p.left += shift;
    }
    Layout { left: rest_left + shift, right: x + PAD + shift, items }
}

/// Casilla bajo `x`. Con el punto del cursor fijo, basta con mirar las posiciones en reposo.
#[cfg(test)]
pub fn hit(slots: &[Slot], center: f32, x: f32) -> Option<usize> {
    let mut left = center - rest_width(slots) / 2.0 + PAD;
    for (i, s) in slots.iter().enumerate() {
        if x >= left && x < left + s.width {
            return Some(i);
        }
        left += s.width;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(n: usize) -> Vec<Slot> {
        let mut v = vec![Slot { width: SLOT, magnifies: true }; n];
        v.push(Slot { width: CLOCK, magnifies: false });
        v
    }

    #[test]
    fn at_rest_it_is_centered_and_unscaled() {
        let s = slots(6);
        let l = layout(&s, 500.0, 480.0, 0.0);
        assert!(((l.left + l.right) / 2.0 - 500.0).abs() < 0.01);
        assert!(l.items.iter().all(|p| p.scale == 1.0));
    }

    #[test]
    fn what_is_drawn_under_the_cursor_is_what_gets_clicked() {
        let s = slots(8);
        for step in 0..600 {
            let x = 200.0 + step as f32;
            let l = layout(&s, 500.0, x, 1.0);
            if let Some(i) = hit(&s, 500.0, x) {
                let p = l.items[i];
                assert!(x >= p.left - 0.01 && x <= p.left + p.width + 0.01, "x={x} casilla={i} {p:?}");
            }
        }
    }

    #[test]
    fn slots_never_overlap_and_stay_inside_the_bar() {
        let s = slots(10);
        for x in (100..900).step_by(7) {
            let l = layout(&s, 500.0, x as f32, 1.0);
            for w in l.items.windows(2) {
                assert!((w[0].left + w[0].width - w[1].left).abs() < 0.01);
            }
            let last = l.items.last().unwrap();
            assert!((l.right - last.left - last.width - PAD).abs() < 0.01);
        }
    }

    #[test]
    fn moving_the_cursor_one_pixel_never_makes_a_jump() {
        let s = slots(8);
        let mut before: Option<Layout> = None;
        for x in 200..800 {
            let l = layout(&s, 500.0, x as f32, 1.0);
            if let Some(b) = before {
                for (p, q) in l.items.iter().zip(&b.items) {
                    assert!((p.left - q.left).abs() < 4.0);
                }
            }
            before = Some(l);
        }
    }

    #[test]
    fn the_clock_does_not_grow() {
        let s = slots(3);
        let l = layout(&s, 500.0, 590.0, 1.0);
        assert_eq!(l.items[3].scale, 1.0);
    }

    #[test]
    fn a_full_bar_touches_both_ends() {
        let mut s = slots(5);
        stretch(&mut s, 2, 1920.0);
        let l = layout(&s, 960.0, 400.0, 0.0);
        assert!(l.left.abs() < 0.01 && (l.right - 1920.0).abs() < 0.01);
        // Sin sitio de sobra, nada encoge.
        let before = rest_width(&s);
        stretch(&mut s, 2, 100.0);
        assert_eq!(rest_width(&s), before);
    }

    #[test]
    fn panels_never_cover_the_bar_nor_leave_the_screen() {
        let screen = (0, 0, 1920, 1080);
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let (bar, room) = (strip(screen, edge, 70), without(screen, edge, 70));
            for k in 0..=10 {
                let (x, y) = (192 * k, 108 * k);
                let anchor = match edge {
                    Edge::Bottom => (x, room.3),
                    Edge::Top => (x, room.1),
                    Edge::Left => (room.0, y),
                    Edge::Right => (room.2, y),
                };
                let (l, t) = beside(edge, anchor, (360, 500), room);
                let (r, b) = (l + 360, t + 500);
                assert!(l >= room.0 && t >= room.1 && r <= room.2 && b <= room.3, "{edge:?} {anchor:?}");
                assert!(r <= bar.0 || l >= bar.2 || b <= bar.1 || t >= bar.3);
            }
        }
    }

    #[test]
    fn an_empty_dock_does_not_fail() {
        assert_eq!(layout(&[], 10.0, 0.0, 1.0).items.len(), 0);
        assert_eq!(hit(&[], 10.0, 10.0), None);
    }
}
