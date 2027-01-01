//! Cómo se reparten las ventanas en la vista de todas: filas centradas, sin taparse y lo más grandes que quepan.

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// `shapes`: ancho entre alto de cada ventana. `gap` va entre columnas y `below` bajo cada fila, para el título.
pub fn arrange(shapes: &[f32], area: Tile, gap: f32, below: f32) -> Vec<Tile> {
    let shapes: Vec<f32> = shapes.iter().map(|s| s.clamp(0.4, 3.2)).collect();
    let mut best: Vec<Tile> = Vec::new();
    for rows in 1..=shapes.len() {
        let per = shapes.len().div_ceil(rows);
        let lines: Vec<&[f32]> = shapes.chunks(per).collect();
        let n = lines.len() as f32;
        let widest = lines.iter().map(|l| (area.w - gap * (l.len() - 1) as f32) / l.iter().sum::<f32>()).fold(f32::MAX, f32::min);
        // Una sola ventana no debe llenar la pantalla.
        let h = ((area.h - gap * (n - 1.0)) / n - below).min(widest).min(area.h * 0.62);
        if h <= best.first().map_or(0.0, |t| t.h) {
            continue;
        }
        let mut y = area.y + (area.h - (h + below) * n - gap * (n - 1.0)) / 2.0;
        best.clear();
        for line in lines {
            let total = line.iter().sum::<f32>() * h + gap * (line.len() - 1) as f32;
            let mut x = area.x + (area.w - total) / 2.0;
            for s in line {
                best.push(Tile { x, y, w: s * h, h });
                x += s * h + gap;
            }
            y += h + below + gap;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_fit_and_never_overlap() {
        let area = Tile { x: 40.0, y: 60.0, w: 1840.0, h: 900.0 };
        for n in 1..=24usize {
            let shapes: Vec<f32> = (0..n).map(|i| [1.78, 0.6, 1.3, 2.4][i % 4]).collect();
            let tiles = arrange(&shapes, area, 24.0, 34.0);
            assert_eq!(tiles.len(), n);
            for (i, a) in tiles.iter().enumerate() {
                assert!(a.h > 40.0 && a.x >= area.x - 0.1 && a.x + a.w <= area.x + area.w + 0.1, "{n}: {a:?}");
                assert!(a.y >= area.y - 0.1 && a.y + a.h + 34.0 <= area.y + area.h + 0.1, "{n}: {a:?}");
                for b in &tiles[i + 1..] {
                    assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y);
                }
            }
        }
        assert!(arrange(&[], area, 24.0, 34.0).is_empty());
    }
}
