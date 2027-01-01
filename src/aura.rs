//! El fondo vivo de la música: los colores de la portada, muy desenfocados, girando despacio unos sobre otros.
//!
//! Se calcula en una imagen diminuta que luego se amplía: todo es tan suave que no se nota, y apenas cuesta.

use crate::gifs::Picture;

/// Lado de la portada reducida.
const SIDE: usize = 20;
/// Más claro que esto, el texto blanco dejaría de leerse bien.
const LIGHTEST: f32 = 0.42;

type Rgb = [f32; 3];

pub struct Aura {
    now: Vec<Rgb>,
    /// La portada actual: `now` se acerca a ella poco a poco, y así una canción se funde con la siguiente.
    goal: Vec<Rgb>,
    time: f32,
    id: u32,
}

fn luma(c: Rgb) -> f32 {
    c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11
}

fn soften(p: &Picture) -> Vec<Rgb> {
    let small = crate::gifs::cover(&p.pixels, p.width, p.height, SIDE as u32, SIDE as u32);
    let mut out: Vec<Rgb> = small.pixels.chunks_exact(4).map(|c| [c[2], c[1], c[0]].map(|v| v as f32 / 255.0)).collect();
    for _ in 0..6 {
        let from = out.clone();
        for y in 0..SIDE {
            for x in 0..SIDE {
                let near = |d: usize, v: usize| (v + d).saturating_sub(1).min(SIDE - 1);
                let mut sum = [0.0; 3];
                for (dy, dx) in (0..3).flat_map(|a| (0..3).map(move |b| (a, b))) {
                    let c = from[near(dy, y) * SIDE + near(dx, x)];
                    (0..3).for_each(|i| sum[i] += c[i] / 9.0);
                }
                out[y * SIDE + x] = sum;
            }
        }
    }
    // Desenfocar apaga los colores: se avivan, y se oscurece lo que pase de claro.
    for c in &mut out {
        let l = luma(*c);
        let vivid = c.map(|v| (l + (v - l) * 1.4).clamp(0.0, 1.0));
        let dim = (LIGHTEST / luma(vivid).max(0.001)).min(0.92);
        *c = vivid.map(|v| v * dim + 0.03);
    }
    out
}

impl Aura {
    pub fn new(id: u32, picture: &Picture) -> Self {
        let goal = soften(picture);
        Self { now: goal.clone(), goal, time: 0.0, id }
    }

    pub fn change(&mut self, id: u32, picture: &Picture) {
        if id != self.id {
            (self.id, self.goal) = (id, soften(picture));
        }
    }

    pub fn advance(&mut self, seconds: f32) {
        self.time += seconds;
        let k = 1.0 - (-seconds * 2.2).exp();
        for (now, goal) in self.now.iter_mut().zip(&self.goal) {
            (0..3).for_each(|i| now[i] += (goal[i] - now[i]) * k);
        }
    }

    pub fn settle(&mut self) {
        self.now.clone_from(&self.goal);
    }

    /// Un punto de la portada; fuera de ella, su reflejo.
    fn sample(&self, x: f32, y: f32) -> Rgb {
        let place = |v: f32| {
            let v = (v + 0.5).rem_euclid(2.0);
            (if v > 1.0 { 2.0 - v } else { v }) * (SIDE - 1) as f32
        };
        let (x, y) = (place(x), place(y));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(SIDE - 1), (y0 + 1).min(SIDE - 1));
        let (fx, fy) = (x.fract(), y.fract());
        let at = |x: usize, y: usize| self.now[y * SIDE + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }

    /// El fondo en este instante. `beat` (0 a 1) lo aviva un poco con la música.
    pub fn paint(&self, width: u32, height: u32, beat: f32) -> Picture {
        let t = self.time;
        // Raíz: en un fondo muy ancho, los extremos girarían demasiado deprisa.
        let aspect = (width as f32 / height.max(1) as f32).sqrt();
        // Tres copias: cada una gira a su ritmo, y las dos últimas además pasean por el fondo.
        let layers = [(0.16, 0.55, 0.0, 0.0), (-0.23, 0.85, 0.30, 1.9), (0.31, 1.15, 0.36, 4.4)].map(|(speed, zoom, far, phase): (f32, f32, f32, f32)| {
            let (sin, cos) = (t * speed + phase).sin_cos();
            (sin, cos, zoom, (t * speed * 1.3 + phase).cos() * far * aspect, (t * speed * 1.7 + phase).sin() * far, far)
        });
        let gain = 1.0 + 0.18 * beat.clamp(0.0, 1.0);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (px, py) = (((x as f32 + 0.5) / width as f32 - 0.5) * aspect, (y as f32 + 0.5) / height as f32 - 0.5);
                // Una ondulación lenta evita que se note que son giros.
                let (wx, wy) = (px + 0.16 * (py * 3.1 + t * 0.42).sin(), py + 0.16 * (px * 2.3 - t * 0.35).sin());
                let mut color = [0.0; 3];
                for (sin, cos, zoom, cx, cy, far) in layers {
                    let (dx, dy) = (wx - cx, wy - cy);
                    let c = self.sample((dx * cos - dy * sin) * zoom, (dx * sin + dy * cos) * zoom);
                    let k = if far == 0.0 { 1.0 } else { (1.0 - (dx * dx + dy * dy).sqrt() / 0.95).clamp(0.0, 1.0) };
                    let k = k * k * (3.0 - 2.0 * k);
                    (0..3).for_each(|i| color[i] += (c[i] - color[i]) * k);
                }
                let [r, g, b] = color.map(|v| ((v * gain).clamp(0.0, 1.0) * 255.0) as u8);
                pixels.extend([b, g, r, 255]);
            }
        }
        Picture { width, height, pixels }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(c: [u8; 4]) -> Picture {
        Picture { width: 32, height: 32, pixels: c.repeat(32 * 32) }
    }

    fn halves() -> Picture {
        let pixels = (0..32 * 32).flat_map(|i| if i % 32 < 16 { [220, 30, 20, 255] } else { [20, 40, 230, 255] }).collect();
        Picture { width: 32, height: 32, pixels }
    }

    #[test]
    fn white_text_is_readable_over_a_white_cover() {
        let p = Aura::new(1, &plain([255; 4])).paint(40, 12, 1.0);
        assert!(p.pixels.chunks(4).all(|c| luma([c[2], c[1], c[0]].map(|v| v as f32 / 255.0)) < 0.56 && c[3] == 255));
    }

    #[test]
    fn it_moves_smoothly() {
        let mut a = Aura::new(1, &halves());
        let before = a.paint(48, 12, 0.0);
        let far = |p: &Picture| before.pixels.iter().zip(&p.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        a.advance(0.066);
        assert!(far(&a.paint(48, 12, 0.0)) < 16, "sin saltos entre fotogramas");
        (0..60).for_each(|_| a.advance(0.066));
        assert!(far(&a.paint(48, 12, 0.0)) > 30, "se ve que se mueve");
    }

    #[test]
    fn a_new_cover_fades_in() {
        let mut a = Aura::new(1, &plain([20, 20, 200, 255]));
        a.change(2, &plain([200, 20, 20, 255]));
        let red = |a: &Aura| a.paint(4, 4, 0.0).pixels[2];
        let first = red(&a);
        a.advance(0.2);
        let middle = red(&a);
        a.settle();
        assert!(first > middle && middle > red(&a));
    }
}
