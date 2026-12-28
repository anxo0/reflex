//! La parte de atrás de un móvil, dibujada: seis formas planas, sin logos, según la marca.

use crate::ui::fill;
use eframe::egui::{Color32, Rect, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Back {
    /// Barra horizontal.
    Bar,
    /// Tres lentes sueltas en vertical.
    Loose,
    /// Cuadrado en la esquina.
    Square,
    /// Círculo centrado.
    Disc,
    /// Rectángulo en la esquina.
    Tall,
    /// Una lente centrada: no se sabe cuál es.
    One,
}

impl Back {
    /// `make` es la marca, el fabricante y el modelo que dice el móvil. Si aún no se saben, se mira su nombre.
    pub fn of(make: &str, name: &str) -> Self {
        let text = if make.trim().is_empty() { name } else { make }.to_lowercase();
        let has = |all: &[&str]| text.split(|c: char| !c.is_alphanumeric()).any(|word| all.contains(&word));
        // Los Redmi pueden decir también «Xiaomi»: van antes.
        if has(&["redmi", "motorola", "moto", "oppo", "realme"]) {
            Self::Tall
        } else if has(&["xiaomi", "oneplus", "honor"]) {
            Self::Disc
        } else if has(&["google", "pixel"]) {
            Self::Bar
        } else if has(&["samsung", "galaxy"]) {
            Self::Loose
        } else if has(&["apple", "iphone"]) {
            Self::Square
        } else {
            Self::One
        }
    }

    /// `body` mide 92 × 138.
    pub fn paint(self, ui: &Ui, body: Rect, glass: Color32, dark: Color32, light: Color32) {
        fill(ui, body, 22.0, glass);
        let block = |x: f32, y: f32, w: f32, h: f32, radius: f32| fill(ui, Rect::from_min_size(body.min + vec2(x, y), vec2(w, h)), radius, dark);
        let dot = |x: f32, y: f32, radius: f32, color| {
            ui.painter().circle_filled(pos2(body.left() + x, body.top() + y), radius, color);
        };
        // Un aro claro con el centro oscuro.
        let lens = |x: f32, y: f32, out: f32, inner: f32| {
            dot(x, y, out, light);
            dot(x, y, inner, dark);
        };
        match self {
            Self::Bar => {
                block(9.0, 9.0, 74.0, 27.0, 13.0);
                lens(21.5, 22.5, 8.5, 4.5);
                lens(42.5, 22.5, 8.5, 4.5);
            }
            Self::Loose => {
                for y in [24.0, 54.0, 84.0] {
                    dot(24.0, y, 13.0, dark);
                    lens(24.0, y, 8.0, 5.0);
                }
            }
            Self::Square => {
                block(9.0, 9.0, 46.0, 46.0, 15.0);
                for (x, y) in [(21.5, 21.5), (21.5, 42.5), (41.5, 31.5)] {
                    lens(x, y, 8.5, 4.5);
                }
            }
            Self::Disc => {
                dot(46.0, 44.0, 32.0, dark);
                for (x, y) in [(36.5, 34.5), (56.5, 34.5), (36.5, 54.5)] {
                    lens(x, y, 8.5, 4.5);
                }
                dot(56.5, 54.5, 3.5, light);
            }
            Self::Tall => {
                block(9.0, 9.0, 44.0, 62.0, 13.0);
                lens(25.0, 26.0, 11.0, 7.0);
                lens(25.0, 54.0, 11.0, 7.0);
                dot(44.0, 26.0, 3.0, light);
            }
            Self::One => {
                dot(46.0, 31.0, 17.0, dark);
                lens(46.0, 31.0, 10.0, 6.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Back;

    #[test]
    fn by_brand() {
        for (make, name, back) in [
            ("google Google Pixel 8", "Mi móvil", Back::Bar),
            ("samsung samsung SM-S911B", "Mi móvil", Back::Loose),
            ("Xiaomi Xiaomi 23127PN0CG", "Mi móvil", Back::Disc),
            ("Redmi Xiaomi 23090RA98G", "Mi móvil", Back::Tall),
            ("OnePlus OnePlus CPH2581", "Mi móvil", Back::Disc),
            ("motorola motorola moto g84 5G", "Mi móvil", Back::Tall),
            ("realme realme RMX0000", "Mi móvil", Back::Tall),
            // Si se sabe la marca, el nombre que le haya puesto su dueño no cuenta.
            ("acme acme X1", "Pixel falso", Back::One),
            ("", "Galaxy S23", Back::Loose),
            ("", "iPhone", Back::Square),
            ("", "Mi móvil", Back::One),
        ] {
            assert_eq!(Back::of(make, name), back, "{make} / {name}");
        }
    }
}
