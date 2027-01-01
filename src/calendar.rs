//! El mes que se ve al pulsar la fecha. Cuentas de días, sin nada de Windows.

pub const MONTHS: [&str; 12] = ["Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre"];
/// De lunes a domingo.
pub const DAYS: [&str; 7] = ["Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado", "Domingo"];
pub const LETTERS: [&str; 7] = ["L", "M", "X", "J", "V", "S", "D"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Date {
    pub year: i32,
    /// 1 a 12
    pub month: i32,
    pub day: i32,
}

/// Días desde el 1 de enero de 1970, en el calendario gregoriano.
fn number(d: Date) -> i32 {
    let y = if d.month <= 2 { d.year - 1 } else { d.year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((d.month + 9) % 12) + 2) / 5 + d.day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(number: i32) -> Date {
    let z = number + 719_468;
    let (era, left) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let of_era = (left - left / 1460 + left / 36_524 - left / 146_096) / 365;
    let of_year = left - (365 * of_era + of_era / 4 - of_era / 100);
    let m = (5 * of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    Date { year: of_era + era * 400 + (month <= 2) as i32, month, day: of_year - (153 * m + 2) / 5 + 1 }
}

/// 0 = lunes.
pub fn weekday(d: Date) -> usize {
    (number(d) + 3).rem_euclid(7) as usize
}

/// El primer día de otro mes, a `by` meses de distancia.
pub fn month(from: Date, by: i32) -> Date {
    let all = from.year * 12 + from.month - 1 + by;
    Date { year: all.div_euclid(12), month: all.rem_euclid(12) + 1, day: 1 }
}

/// Seis semanas que contienen el mes entero. `first`: en qué día empieza la semana, 0 = lunes.
pub fn grid(of: Date, first: usize) -> Vec<Date> {
    let start = Date { day: 1, ..of };
    let before = (weekday(start) + 7 - first) % 7;
    (0..42).map(|i| date(number(start) - before as i32 + i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_days() {
        let d = |year, month, day| Date { year, month, day };
        assert_eq!(weekday(d(2026, 12, 28)), 0);
        assert_eq!(weekday(d(2024, 2, 29)), 3);
        assert_eq!(month(d(2026, 12, 28), 1), d(2027, 1, 1));
        assert_eq!(month(d(2026, 1, 5), -13), d(2024, 12, 1));
        for n in (-200_000..200_000).step_by(37) {
            assert_eq!(number(date(n)), n);
        }
    }

    #[test]
    fn the_grid_follows_the_chosen_first_day() {
        let of = Date { year: 2026, month: 12, day: 28 };
        assert_eq!(grid(of, 0)[0], Date { year: 2026, month: 11, day: 30 });
        assert_eq!(grid(of, 6)[0], Date { year: 2026, month: 11, day: 29 });
        assert_eq!(grid(Date { year: 2027, month: 2, day: 1 }, 0)[0], Date { year: 2027, month: 2, day: 1 });
    }
}
