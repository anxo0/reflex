//! El puntero del PC ayudado, aparte de la imagen.
//!
//! Si va pintado en la imagen llega con el retardo del vídeo, y quien ayuda ve dos: el
//! suyo y ese, que lo persigue. Aquí viajan solo su forma (por `ctl`, cuando cambia) y su
//! sitio (por `pos`). El puntero de quien ayuda toma esa forma y se mueve sin retardo; el
//! del otro solo se pinta cuando no lo lleva él.
//!
//! Quien ayuda avisa de que lo admite ([`encode_can`]). Con una versión anterior al otro
//! lado no llega el aviso y el puntero sigue yendo en la imagen.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};

/// Si este PC sabe mandar el puntero aparte (en Ubuntu, de momento, va en la imagen).
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));
/// Si sabe pintar el del otro.
pub const DRAWS: bool = cfg!(any(windows, target_os = "macos"));

#[derive(Serialize, Deserialize)]
struct Can {
    t: String,
    cur: bool,
}

pub fn encode_can() -> Vec<u8> {
    serde_json::to_vec(&Can { t: "can".into(), cur: true }).unwrap_or_default()
}

pub fn decode_can(data: &[u8]) -> bool {
    serde_json::from_slice::<Can>(data).is_ok_and(|c| c.t == "can" && c.cur)
}

/// Forma del puntero. `png` solo va la primera vez que sale cada una.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    t: String,
    pub id: u32,
    #[serde(default)]
    pub hidden: bool,
    /// Nombre si es uno de los de siempre (`arrow`, `text`...).
    #[serde(default)]
    pub std: String,
    /// Punto con el que señala, en píxeles.
    #[serde(default)]
    pub hot: (i32, i32),
    #[serde(default)]
    pub png: String,
}

/// Sitio del puntero, de 0 a 1 en la pantalla que se ve. `own`: no lo lleva quien ayuda.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub cx: f32,
    pub cy: f32,
    pub own: bool,
    pub n: u32,
}

/// Imagen de un puntero, en RGBA.
pub struct Picture {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// Lo que sabe quien ayuda del puntero del otro PC.
#[derive(Default)]
pub struct Remote {
    pub shape: Option<Shape>,
    pub place: Option<Place>,
    pub pictures: HashMap<u32, Picture>,
}

impl Remote {
    /// Atiende un mensaje. `true` si era suyo.
    pub fn on_data(&mut self, data: &[u8]) -> bool {
        if let Ok(p) = serde_json::from_slice::<Place>(data) {
            // `pos` no guarda el orden: se descarta lo que llega tarde.
            if p.cx.is_finite() && p.cy.is_finite() && self.place.is_none_or(|old| p.n.wrapping_sub(old.n) as i32 > 0) {
                self.place = Some(p);
            }
            return true;
        }
        let Ok(mut s) = serde_json::from_slice::<Shape>(data) else { return false };
        if s.t != "cur" {
            return false;
        }
        if !s.png.is_empty() {
            if let Some(pic) = picture(&std::mem::take(&mut s.png)) {
                if self.pictures.len() >= 256 {
                    self.pictures.clear();
                }
                self.pictures.insert(s.id, pic);
            }
        }
        self.shape = Some(s);
        true
    }
}

/// Lee la imagen con límites: viene del otro PC.
fn picture(b64: &str) -> Option<Picture> {
    let bytes = B64.decode(b64).ok()?;
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(256), Some(256));
    r.limits(limits);
    let img = r.decode().ok()?.to_rgba8();
    Some(Picture { size: [img.width() as usize, img.height() as usize], rgba: img.into_raw() })
}

#[cfg(windows)]
pub use self::win::Watch;

#[cfg(target_os = "macos")]
#[path = "mac/pointer.rs"]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::Watch;

#[cfg(windows)]
mod win {
    use std::collections::HashSet;
    use std::hash::{Hash as _, Hasher as _};
    use std::time::{Duration, Instant};

    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::PCWSTR;

    use super::*;
    use crate::capture::{Monitor, cursor_shape};
    use crate::rtc::Channel;

    /// En el PC ayudado: mira el puntero y manda lo que cambie.
    pub struct Watch {
        standard: Vec<(isize, &'static str)>,
        handle: Option<isize>,
        sent: HashSet<u32>,
        /// Sitio en la pantalla `m` y si no lo lleva quien ayuda. `None` dentro: está en otra.
        place: Option<Option<(i32, i32, bool, i32, i32)>>,
        /// Desde cuándo no está donde lo dejó quien ayuda.
        away: Option<Instant>,
        n: u32,
        checked: Instant,
        repeated: Instant,
    }

    impl Watch {
        pub fn new() -> Self {
            let std = [
                (IDC_ARROW, "arrow"),
                (IDC_IBEAM, "text"),
                (IDC_HAND, "hand"),
                (IDC_WAIT, "wait"),
                (IDC_APPSTARTING, "progress"),
                (IDC_CROSS, "cross"),
                (IDC_SIZEWE, "ew"),
                (IDC_SIZENS, "ns"),
                (IDC_SIZENWSE, "nwse"),
                (IDC_SIZENESW, "nesw"),
                (IDC_SIZEALL, "move"),
                (IDC_NO, "no"),
                (IDC_HELP, "help"),
            ];
            let load = |id: PCWSTR| unsafe { LoadCursorW(None, id) }.map(|c| c.0 as isize).unwrap_or(0);
            let now = Instant::now();
            Self { standard: std.map(|(id, n)| (load(id), n)).to_vec(), handle: None, sent: HashSet::new(), place: None, away: None, n: 0, checked: now, repeated: now }
        }

        pub fn tick(&mut self, m: &Monitor, reply: &mut Vec<(Channel, Vec<u8>)>) {
            if self.checked.elapsed() < Duration::from_millis(4) {
                return;
            }
            self.checked = Instant::now();
            let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
            if unsafe { GetCursorInfo(&mut ci) }.is_err() {
                return;
            }
            let (x, y) = (ci.ptScreenPos.x, ci.ptScreenPos.y);
            // En una pantalla que no se enseña no se cuenta nada, solo que no está aquí.
            if x < m.left || y < m.top || x >= m.left + m.width as i32 || y >= m.top + m.height as i32 {
                if self.place != Some(None) {
                    self.place = Some(None);
                    self.send(Place { cx: -1.0, cy: -1.0, own: true, n: 0 }, reply);
                }
                return;
            }
            // Sin ratón enchufado Windows tampoco enseña puntero, pero quien ayuda sí lo necesita.
            let hidden = ci.flags.0 == 0 && unsafe { GetSystemMetrics(SM_MOUSEPRESENT) } != 0;
            let h = if hidden { 0 } else { ci.hCursor.0 as isize };
            if self.handle != Some(h) {
                self.handle = Some(h);
                let shape = self.shape(ci.hCursor, h, hidden);
                reply.push((Channel::Ctl, serde_json::to_vec(&shape).unwrap_or_default()));
            }
            // Si no está donde lo dejó quien ayuda, lo ha movido la persona (o un programa).
            // Un momento no cuenta: con permisos de administrador se mueve un poco después.
            // Con un juego que lo atrapa lo mueve el juego: ahí no cuenta.
            let off = !crate::game_mouse::captured_here() && crate::input_inject::last_point().is_none_or(|(rx, ry)| (x - rx).abs() > 3 || (y - ry).abs() > 3);
            self.away = off.then(|| self.away.unwrap_or_else(Instant::now));
            let own = self.away.is_some_and(|t| t.elapsed() > Duration::from_millis(100));
            let place = Some((x, y, own, m.left, m.top));
            // El sitio va sin acuse: se repite de vez en cuando por si se perdió el último.
            if self.place != Some(place) || self.repeated.elapsed() > Duration::from_millis(250) {
                (self.place, self.repeated) = (Some(place), Instant::now());
                self.send(Place { cx: (x - m.left) as f32 / m.width.max(1) as f32, cy: (y - m.top) as f32 / m.height.max(1) as f32, own, n: 0 }, reply);
            }
        }

        fn send(&mut self, p: Place, reply: &mut Vec<(Channel, Vec<u8>)>) {
            self.n = self.n.wrapping_add(1);
            reply.push((Channel::Pos, serde_json::to_vec(&Place { n: self.n, ..p }).unwrap_or_default()));
        }

        fn shape(&mut self, cursor: HCURSOR, h: isize, hidden: bool) -> Shape {
            let mut out = Shape { t: "cur".into(), id: 0, hidden, std: String::new(), hot: (0, 0), png: String::new() };
            if hidden {
                return out;
            }
            out.std = self.standard.iter().find(|(s, _)| *s == h).map(|(_, n)| n.to_string()).unwrap_or_default();
            let Some(s) = (unsafe { cursor_shape(cursor) }).ok().filter(|s| s.width.max(s.height) <= 256) else {
                if out.std.is_empty() {
                    out.std = "arrow".into();
                }
                return out;
            };
            let mut rgba = s.bgra;
            for (p, xor) in rgba.chunks_exact_mut(4).zip(&s.xor) {
                p.swap(0, 2);
                // Los que invierten el fondo no se pueden copiar aparte: en gris se ven siempre.
                if *xor {
                    p.copy_from_slice(&[128, 128, 128, 255]);
                }
            }
            let mut hash = std::hash::DefaultHasher::new();
            (s.width, s.hotspot, &rgba).hash(&mut hash);
            (out.id, out.hot) = (hash.finish() as u32, s.hotspot);
            if self.sent.len() >= 256 {
                self.sent.clear();
            }
            if self.sent.insert(out.id) {
                let mut png = std::io::Cursor::new(Vec::new());
                if let Some(img) = image::RgbaImage::from_raw(s.width as u32, s.height as u32, rgba) {
                    let _ = img.write_to(&mut png, image::ImageFormat::Png);
                }
                // Lo que no quepa bien en un mensaje va como la flecha de siempre.
                if png.get_ref().len() < 40_000 {
                    out.png = B64.encode(png.get_ref());
                } else if out.std.is_empty() {
                    out.std = "arrow".into();
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_vale_el_sitio_mas_nuevo() {
        let mut r = Remote::default();
        let at = |cx, n| serde_json::to_vec(&Place { cx, cy: 0.5, own: true, n }).unwrap();
        assert!(r.on_data(&at(0.2, 5)) && r.on_data(&at(0.9, 4)));
        assert_eq!(r.place.unwrap().cx, 0.2);
        assert!(r.on_data(&at(0.3, 6)));
        assert_eq!(r.place.unwrap().cx, 0.3);
    }

    #[test]
    fn no_se_confunde_con_otros_mensajes() {
        let mut r = Remote::default();
        assert!(decode_can(&encode_can()));
        for other in [&br#"{"t":"mouse","busy":true}"#[..], br#"{"in":"mv","x":0.5,"y":0.2,"n":17}"#, br#"{"t":"perm","control":true,"clipboard":true}"#, b"\x01\x02"] {
            assert!(!decode_can(other) && !r.on_data(other));
        }
        // Un mensaje de puntero tampoco se lee como movimiento.
        let p = serde_json::to_vec(&Place { cx: 0.1, cy: 0.1, own: false, n: 1 }).unwrap();
        assert!(crate::input::InputEvent::decode(&p).is_none());
    }

    #[test]
    fn una_imagen_enorme_o_rota_no_entra() {
        assert!(picture("no es base64").is_none());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(300, 300).write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert!(picture(&B64.encode(png.get_ref())).is_none());
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn el_puntero_de_este_pc_llega_entero() {
        let Some(m) = crate::capture::monitors().first().cloned() else { return };
        let (mut w, mut r, mut reply) = (Watch::new(), Remote::default(), Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(5));
        w.tick(&m, &mut reply);
        assert!(reply.iter().all(|(_, d)| r.on_data(d)));
        assert!(r.place.is_some());
        // Con el puntero en otra pantalla no se manda la forma.
        let Some(s) = r.shape else { return };
        assert!(s.hidden || !s.std.is_empty() || r.pictures.contains_key(&s.id));
    }
}
