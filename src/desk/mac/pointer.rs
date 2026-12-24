//! El puntero de este Mac, para mandarlo aparte de la imagen (ver `cursor.rs`).

use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::{ClassType, msg_send, sel};
use objc2_app_kit::{NSCursor, NSImage};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGEvent, CGImageAlphaInfo};

use super::*;
use crate::capture::Monitor;
use crate::rtc::Channel;

/// Preguntar por la forma cuesta casi un milisegundo: se hace menos que con el sitio.
const SHAPE_EVERY: Duration = Duration::from_millis(50);

/// Un puntero en RGBA, en puntos, y el punto con el que señala.
#[derive(Clone, PartialEq, Hash)]
struct Drawn {
    size: (usize, usize),
    hot: (i32, i32),
    rgba: Vec<u8>,
}

/// En el Mac ayudado: mira el puntero y manda lo que cambie.
pub struct Watch {
    standard: Vec<(Drawn, &'static str)>,
    drawn: Option<Drawn>,
    sent: HashSet<u32>,
    /// Sitio en la pantalla `m` y si no lo lleva quien ayuda. `None` dentro: está en otra.
    place: Option<Option<(i32, i32, bool, i32, i32)>>,
    /// Desde cuándo no está donde lo dejó quien ayuda.
    away: Option<Instant>,
    n: u32,
    checked: Instant,
    looked: Option<Instant>,
    repeated: Instant,
}

impl Watch {
    pub fn new() -> Self {
        let now = Instant::now();
        Self { standard: standard(), drawn: None, sent: HashSet::new(), place: None, away: None, n: 0, checked: now, looked: None, repeated: now }
    }

    pub fn tick(&mut self, m: &Monitor, reply: &mut Vec<(Channel, Vec<u8>)>) {
        if self.checked.elapsed() < Duration::from_millis(4) {
            return;
        }
        self.checked = Instant::now();
        let at = CGEvent::location(CGEvent::new(None).as_deref());
        let (x, y) = (at.x.floor() as i32, at.y.floor() as i32);
        // En una pantalla que no se enseña no se cuenta nada, solo que no está aquí.
        if x < m.left || y < m.top || x >= m.left + m.width as i32 || y >= m.top + m.height as i32 {
            if self.place != Some(None) {
                self.place = Some(None);
                self.send(Place { cx: -1.0, cy: -1.0, own: true, n: 0 }, reply);
            }
            return;
        }
        if self.looked.is_none_or(|t| t.elapsed() > SHAPE_EVERY) {
            // Si macOS no la dice, vale la última, y para empezar la flecha.
            let first = self.looked.replace(Instant::now()).is_none();
            let now = current();
            if first || now.is_some() && now != self.drawn {
                let shape = self.shape(now.as_ref());
                self.drawn = now;
                reply.push((Channel::Ctl, serde_json::to_vec(&shape).unwrap_or_default()));
            }
        }
        // Si no está donde lo dejó quien ayuda, lo ha movido la persona. Un momento no
        // cuenta: macOS tarda un poco en llevarlo.
        let off = crate::input_inject::last_point().is_none_or(|(rx, ry)| (x - rx).abs() > 3 || (y - ry).abs() > 3);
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

    fn shape(&mut self, now: Option<&Drawn>) -> Shape {
        let mut out = Shape { t: "cur".into(), id: 0, hidden: false, std: String::new(), hot: (0, 0), png: String::new() };
        let Some(d) = now else {
            out.std = "arrow".into();
            return out;
        };
        out.std = self.standard.iter().find(|(s, _)| s == d).map(|(_, n)| n.to_string()).unwrap_or_default();
        let mut hash = std::hash::DefaultHasher::new();
        d.hash(&mut hash);
        (out.id, out.hot) = (hash.finish() as u32, d.hot);
        if self.sent.len() >= 256 {
            self.sent.clear();
        }
        if self.sent.insert(out.id) {
            let mut png = std::io::Cursor::new(Vec::new());
            if let Some(img) = image::RgbaImage::from_raw(d.size.0 as u32, d.size.1 as u32, d.rgba.clone()) {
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

/// Los que el otro PC tiene con la misma forma: allí se usa el suyo, que va más suave.
fn standard() -> Vec<(Drawn, &'static str)> {
    // Con `msg_send` porque macOS a veces contesta que no lo tiene, y las funciones de la
    // biblioteca se caen con eso.
    // SAFETY: son los nombres que documenta Apple, sin argumentos y que dan un puntero.
    let get = |name| -> Option<Retained<NSCursor>> { unsafe { msg_send![NSCursor::class(), performSelector: name] } };
    let all = [
        (sel!(arrowCursor), "arrow"),
        (sel!(IBeamCursor), "text"),
        (sel!(pointingHandCursor), "hand"),
        (sel!(crosshairCursor), "cross"),
        (sel!(resizeLeftRightCursor), "ew"),
        (sel!(resizeUpDownCursor), "ns"),
        (sel!(operationNotAllowedCursor), "no"),
    ];
    autoreleasepool(|_| all.into_iter().filter_map(|(c, name)| Some((draw(&*get(c)?)?, name))).collect())
}

/// El que se ve ahora, sea de la app que sea.
fn current() -> Option<Drawn> {
    // Apple lo da por anticuado, pero no hay otra forma de saber el de otra app.
    #[allow(deprecated)]
    autoreleasepool(|_| draw(&*NSCursor::currentSystemCursor()?))
}

fn draw(c: &NSCursor) -> Option<Drawn> {
    // SAFETY: es la propiedad de siempre; si la imagen falta, vale `None`.
    let image: Option<Retained<NSImage>> = unsafe { msg_send![c, image] };
    let (image, hot) = (image?, c.hotSpot());
    let size = image.size();
    let (w, h) = (size.width.round() as usize, size.height.round() as usize);
    if !(1..=256).contains(&w) || !(1..=256).contains(&h) {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    // SAFETY: `rgba` tiene el tamaño que se dice y vive más que el contexto.
    unsafe {
        let mut rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64));
        let picture = image.CGImageForProposedRect_context_hints(&mut rect, None, None)?;
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, CGColorSpace::new_device_rgb().as_deref(), CGImageAlphaInfo::PremultipliedLast.0)?;
        CGContext::draw_image(Some(&ctx), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)), Some(&picture));
    }
    // El otro PC lo espera sin multiplicar por la transparencia.
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a > 0 {
            p[..3].iter_mut().for_each(|c| *c = (*c as u32 * 255 / a).min(255) as u8);
        }
    }
    Some(Drawn { size: (w, h), hot: (hot.x.round() as i32, hot.y.round() as i32), rgba })
}
