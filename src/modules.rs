//! Cómo se reparten los módulos del panel de control en una cuadrícula de cuatro columnas, sin nada de Windows.

pub const COLUMNS: usize = 4;

/// Coloca cada pieza (ancho y alto en celdas) en el primer hueco libre, de arriba abajo. Devuelve columna y fila de cada una
/// y cuántas filas hacen falta.
pub fn pack(sizes: &[(usize, usize)]) -> (Vec<(usize, usize)>, usize) {
    let mut busy: Vec<[bool; COLUMNS]> = Vec::new();
    let mut out = Vec::new();
    for &(w, h) in sizes {
        let mut row = 0;
        let (col, row) = loop {
            while busy.len() < row + h {
                busy.push([false; COLUMNS]);
            }
            if let Some(col) = (0..=COLUMNS - w).find(|c| (row..row + h).all(|r| (*c..c + w).all(|c| !busy[r][c]))) {
                break (col, row);
            }
            row += 1;
        };
        for r in &mut busy[row..row + h] {
            r[col..col + w].fill(true);
        }
        out.push((col, row));
    }
    let rows = busy.iter().rposition(|r| r.contains(&true)).map_or(0, |i| i + 1);
    (out, rows)
}

/// Cuántos botones de una celda conviene ensanchar a dos para que la última fila no quede coja. `used`: celdas de lo demás.
pub fn widen(used: usize, small: usize) -> usize {
    ((COLUMNS - (used + small) % COLUMNS) % COLUMNS).min(small)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_has_no_holes() {
        // Con música (4 celdas) o sin ella, y de cero a tres cápsulas.
        for music in [0, 1] {
            for wide in 0..4 {
                for small in 3..12 {
                    let n = widen(music * 4 + wide * 2, small);
                    let mut all = vec![(2, 2); music];
                    all.extend(vec![(2, 1); wide]);
                    all.extend(vec![(1, 1); small - n]);
                    all.extend(vec![(2, 1); n]);
                    let (at, rows) = pack(&all);
                    assert_eq!(at.len(), all.len());
                    if music * 2 <= rows && music == 0 || wide * 2 + small + n >= 4 {
                        assert_eq!(all.iter().map(|(w, h)| w * h).sum::<usize>(), rows * COLUMNS, "{music} {wide} {small}");
                    }
                }
            }
        }
    }
}
