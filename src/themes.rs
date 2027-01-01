//! Los temas: colores y carácter de cada uno, sin nada de Windows.

use crate::config::Skin;

pub type Rgb = (f32, f32, f32);

const fn hex(v: u32) -> Rgb {
    ((v >> 16 & 255) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub dark: bool,
    pub base: Rgb,
    pub text: Rgb,
    pub accent: Rgb,
    /// La línea que rodea el vidrio, y cuánto se nota.
    pub edge: (Rgb, f32),
    /// Un color para cada dato de la barra: clima, volumen, Claude y hora.
    pub hues: [Rgb; 4],
}

impl Skin {
    pub const ALL: [Self; 9] = [Self::Classic, Self::Crystal, Self::Lavender, Self::Coffee, Self::Forest, Self::Ocean, Self::Sunset, Self::Neon, Self::Mist];

    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "Clásico",
            Self::Crystal => "Cristal",
            Self::Lavender => "Lavanda",
            Self::Coffee => "Café",
            Self::Forest => "Bosque",
            Self::Ocean => "Océano",
            Self::Sunset => "Atardecer",
            Self::Neon => "Neón",
            Self::Mist => "Niebla",
        }
    }

    /// `None`: toma los colores de Windows, de la portada o del tono elegido.
    pub fn palette(self) -> Option<Palette> {
        let make = |dark, base, text, accent, edge, edge_k, hues: [u32; 4]| Palette { dark, base: hex(base), text: hex(text), accent: hex(accent), edge: (hex(edge), edge_k), hues: hues.map(hex) };
        Some(match self {
            Self::Classic | Self::Crystal => return None,
            Self::Lavender => make(true, 0x1E1E2E, 0xCDD6F4, 0xCBA6F7, 0xF5C2E7, 0.42, [0xF9E2AF, 0xFAB387, 0xA6E3A1, 0x89B4FA]),
            Self::Coffee => make(true, 0x3A3425, 0xF6EFDD, 0xE8C98B, 0xE8C98B, 0.32, [0xF2D49B, 0xEBB08A, 0xC5D19A, 0xF6EFDD]),
            Self::Forest => make(true, 0x16241D, 0xDCEBDD, 0x8FD6A0, 0x8FD6A0, 0.34, [0xE6D08A, 0x8FD6A0, 0x9CCFC4, 0xDCEBDD]),
            Self::Ocean => make(true, 0x0F2233, 0xD7ECF7, 0x5CC8E8, 0x5CC8E8, 0.36, [0xFFD58A, 0x5CC8E8, 0x7FE0C3, 0xD7ECF7]),
            Self::Sunset => make(true, 0x2E1A2B, 0xF9E3E6, 0xFF9E7A, 0xFF9E7A, 0.38, [0xFFCB77, 0xFF9E7A, 0xE8A0D0, 0xF9E3E6]),
            Self::Neon => make(true, 0x0B0B16, 0xE6F7FF, 0x2DE2E6, 0xFF3CAC, 0.7, [0xF9F871, 0xFF6BBF, 0x2DE2E6, 0xC4A5FF]),
            Self::Mist => make(false, 0xEDF0F4, 0x232A36, 0x5262AE, 0x8A97B8, 0.5, [0x8A5F00, 0xA8481F, 0x2A7050, 0x3C56A8]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light((r, g, b): Rgb) -> f32 {
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn everything_can_be_read() {
        for p in Skin::ALL.into_iter().filter_map(Skin::palette) {
            assert!(contrast(p.text, p.base) >= 7.0, "{p:?}");
            assert!(contrast(p.accent, p.base) >= 4.5, "{p:?}");
            assert!(p.hues.iter().all(|h| contrast(*h, p.base) >= 4.5), "{p:?}");
            assert_eq!(p.dark, light(p.base) < 0.2);
        }
    }

    #[test]
    fn no_theme_is_repeated() {
        let names: std::collections::HashSet<_> = Skin::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names.len(), Skin::ALL.len());
    }
}
