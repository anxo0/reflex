//! Une las dos puntas: coge la última imagen del móvil, la gira, y se la da a la cámara virtual y a la vista previa.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Color32, ColorImage};

use crate::cable::{Feed, Wake};
#[cfg(target_os = "linux")]
use crate::camera::Screen;
use crate::i18n::t;
use crate::picture::{Aim, Picture, Pose, rgba};
use crate::shared::Format;

/// Lo que tarda en llegar la imagen desde que el móvil cambia de zoom, con margen.
const SETTLE: Duration = Duration::from_millis(300);

/// Tamaño de la vista previa.
const VIEW: (usize, usize) = (1280, 720);

#[derive(Clone, PartialEq, Debug)]
pub struct Seen {
    pub since: Instant,
    pub format: Format,
    /// Qué programa es, si se sabe.
    pub by: Option<String>,
}

pub struct Output {
    pub covered: AtomicBool,
    quarters: AtomicU8,
    mirror: AtomicBool,
    /// Lo que hay que girar la imagen por cómo está puesto el móvil. Se suma a lo que gire el usuario.
    pub turn: AtomicU8,
    aim: Mutex<Aim>,
    /// El móvil está cambiando de zoom: desde cuándo y cuál tenía. Mientras, se sigue con la imagen de antes, para que no salte.
    moving: Mutex<Option<(Instant, f32)>>,
    /// La ventana está a la vista y quiere imágenes.
    pub previewing: AtomicBool,
    /// La imagen de la ventana, con un número que cambia con cada una.
    pub preview: Mutex<Option<(u64, Arc<ColorImage>)>>,
    pub seen: Mutex<Option<Seen>>,
}

impl Output {
    pub fn start(feed: Arc<Feed>, wake: Wake) -> Arc<Self> {
        let out = Arc::new(Self {
            covered: AtomicBool::new(false),
            quarters: AtomicU8::new(0),
            mirror: AtomicBool::new(false),
            turn: AtomicU8::new(0),
            aim: Mutex::default(),
            moving: Mutex::default(),
            previewing: AtomicBool::new(true),
            preview: Mutex::default(),
            seen: Mutex::default(),
        });
        let o = out.clone();
        std::thread::Builder::new().name("salida".into()).spawn(move || o.run(&feed, &wake)).expect("no se pudo crear el hilo de salida");
        out
    }

    /// Cómo se ve ahora, contando cómo está puesto el móvil.
    pub fn pose(&self) -> Pose {
        Pose { quarters: (self.quarters.load(Relaxed) + self.turn.load(Relaxed)) % 4, mirror: self.mirror.load(Relaxed) }
    }

    /// Lo que ha girado el usuario, aparte de cómo esté puesto el móvil.
    pub fn turned(&self) -> u8 {
        self.quarters.load(Relaxed) % 4
    }

    pub fn set_pose(&self, p: Pose) {
        self.quarters.store((p.quarters + 4 - self.turn.load(Relaxed) % 4) % 4, Relaxed);
        self.mirror.store(p.mirror, Relaxed);
    }

    pub fn aim(&self) -> Aim {
        *self.aim.lock().unwrap()
    }

    pub fn set_aim(&self, aim: Aim) {
        let mut now = self.aim.lock().unwrap();
        if now.phone != aim.phone && (now.moved || aim.moved) {
            let mut moving = self.moving.lock().unwrap();
            let before = moving.filter(|m| m.0.elapsed() < SETTLE).map_or(now.phone, |m| m.1);
            *moving = Some((Instant::now(), before));
        }
        *now = aim;
    }

    fn run(&self, feed: &Feed, wake: &Wake) {
        let mut screen = Screen::default();
        // La tapa ya dibujada: tamaño, si lleva letras y en qué idioma.
        let mut lid: Option<((u32, u32, bool, &str), Vec<u8>)> = None;
        let mut room = vec![0; VIEW.0 * VIEW.1 * 3 / 2];
        let (mut seen, mut shown, mut asked) = (0, None, Instant::now());
        let mut drawn = 0;
        let mut kept: Option<(u64, Arc<Picture>)> = None;
        // De qué imagen es lo que hay en `room`: si el programa la pide del mismo tamaño que la vista previa, se encaja una vez.
        let mut fitted = None;
        // Lo último que se mandó: si era la tapa, y cuándo.
        let mut sent = ((false, false), Instant::now());
        loop {
            let (mut n, mut raw) = feed.next(seen, Duration::from_millis(100));
            let fresh = n != seen;
            seen = n;
            let (pose, aim) = (self.pose(), self.aim());
            let moving = self.moving.lock().unwrap().filter(|m| m.0.elapsed() < SETTLE);
            match (&kept, &raw) {
                (Some(k), Some(_)) if moving.is_some() => (n, raw) = (k.0, Some(k.1.clone())),
                _ => kept = raw.clone().map(|p| (n, p)),
            }
            let phone = moving.map_or(aim.phone, |m| m.1);
            if aim.moved || moving.is_some() {
                raw = raw.map(|p| if aim.zoom > phone { Arc::new(p.cut(&aim, phone)) } else { p });
            }
            let view = (n, pose, aim);
            // Se mira aquí, justo antes de mandar: después de tapar no sale ni una imagen más.
            let covered = self.covered.load(Relaxed);
            let closed = covered || feed.lost.load(Relaxed) || raw.is_none();
            let posed = raw.map(|p| if pose == Pose::default() { p } else { Arc::new(p.posed(pose)) });

            // Las pruebas no tocan la cámara de verdad: puede estar en uso.
            let watching = if cfg!(test) { None } else { screen.watching() };
            // La misma imagen se repite de vez en cuando: si no, la DLL creería que la app se ha cerrado.
            let due = sent.1.elapsed() >= Duration::from_millis(300);
            if watching.is_some() && (sent.0 != (closed, covered) || due || (fresh && !closed)) {
                screen.write(|format, y, uv| match &posed {
                    Some(p) if !closed && (format.w as usize, format.h as usize) == VIEW => {
                        let (ry, ruv) = room.split_at_mut(VIEW.0 * VIEW.1);
                        if fitted != Some(view) {
                            p.fit(VIEW.0, VIEW.1, ry, ruv);
                            fitted = Some(view);
                        }
                        y.copy_from_slice(ry);
                        uv.copy_from_slice(ruv);
                    }
                    Some(p) if !closed => p.fit(format.w as usize, format.h as usize, y, uv),
                    _ => {
                        // Con letras solo si se ha tapado a propósito: sin móvil no sería verdad.
                        let kind = (format.w, format.h, covered, t("es", "en"));
                        if lid.as_ref().is_none_or(|(k, _)| *k != kind) {
                            let luma = y.len();
                            let mut made = vec![0; luma * 3 / 2];
                            let (ly, luv) = made.split_at_mut(luma);
                            crate::shared::lid(format.w as usize, format.h as usize, ly, luv);
                            if covered {
                                words(format.w as usize, format.h as usize, ly, luv);
                            }
                            lid = Some((kind, made));
                        }
                        let (ly, luv) = lid.as_ref().unwrap().1.split_at(y.len());
                        y.copy_from_slice(ly);
                        uv.copy_from_slice(luv);
                    }
                });
                sent = ((closed, covered), Instant::now());
            }
            self.tell(watching, &mut asked, wake);

            if self.previewing.load(Relaxed) && shown != Some(view) {
                shown = Some(view);
                drawn += 1;
                let picture = posed.map(|p| {
                    let (y, uv) = room.split_at_mut(VIEW.0 * VIEW.1);
                    if fitted != Some(view) {
                        p.fit(VIEW.0, VIEW.1, y, uv);
                        fitted = Some(view);
                    }
                    let pixels = rgba(VIEW.0, y, uv).chunks_exact(4).map(|p| Color32::from_rgb(p[0], p[1], p[2])).collect();
                    (drawn, Arc::new(ColorImage::new([VIEW.0, VIEW.1], pixels)))
                });
                *self.preview.lock().unwrap() = picture;
                wake();
            }
        }
    }

    fn tell(&self, watching: Option<Format>, asked: &mut Instant, wake: &Wake) {
        let before = self.seen.lock().unwrap().clone();
        let now = match (watching, &before) {
            (None, _) => None,
            (Some(format), Some(b)) if asked.elapsed() < Duration::from_secs(2) => Some(Seen { format, ..b.clone() }),
            (Some(format), b) => {
                *asked = Instant::now();
                Some(Seen { since: b.as_ref().map_or_else(Instant::now, |b| b.since), format, by: crate::who::watching() })
            }
        };
        if now != before {
            *self.seen.lock().unwrap() = now;
            wake();
        }
    }
}

/// «Cámara tapada» debajo del anillo. Las letras vienen dibujadas para 1080p.
fn words(w: usize, h: usize, y: &mut [u8], uv: &mut [u8]) {
    let png: &[u8] = if t("es", "en") == "es" { include_bytes!("../../assets/webcam/tapada-es.png") } else { include_bytes!("../../assets/webcam/tapada-en.png") };
    let mask = image::load_from_memory(png).expect("letras válidas").into_luma8();
    let size = |v: u32| v * h as u32 / 1080;
    let mask = image::imageops::resize(&mask, size(mask.width()), size(mask.height()), image::imageops::FilterType::CatmullRom);
    // El anillo acaba a 84 del centro en un visor de 456 de alto. Posición par, por el color a mitad de tamaño.
    let (left, top) = ((w - mask.width() as usize) / 2 & !1, (h / 2 + h * 104 / 456) & !1);
    let ink = crate::shared::yuv([0x00, 0x14, 0x89]);
    let mix = |p: &mut u8, to: u8, a: u32| *p = ((u32::from(*p) * (255 - a) + u32::from(to) * a) / 255) as u8;
    for (x, row, a) in mask.enumerate_pixels() {
        let (x, row, a) = (left + x as usize, top + row as usize, u32::from(a.0[0]));
        mix(&mut y[row * w + x], ink[0], a);
        if x % 2 == 0 && row % 2 == 0 {
            let at = row / 2 * w + x;
            mix(&mut uv[at], ink[1], a);
            mix(&mut uv[at + 1], ink[2], a);
        }
    }
}

#[cfg(windows)]
#[derive(Default)]
struct Screen {
    open: Option<crate::camera::Screen>,
    tried: Option<Instant>,
    sid: Option<String>,
}

#[cfg(windows)]
impl Screen {
    fn watching(&mut self) -> Option<Format> {
        let format = self.open.as_ref().and_then(|s| s.watching());
        if format.is_some() {
            return format;
        }
        // Cada vez que un programa abre la cámara, la DLL puede hacer una memoria nueva: la de antes ya no la mira nadie.
        if self.tried.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
            self.tried = Some(Instant::now());
            if self.sid.is_none() {
                self.sid = crate::camera::own_sid().ok();
            }
            self.open = None;
            self.open = self.sid.as_deref().and_then(crate::camera::Screen::open);
        }
        self.open.as_ref()?.watching()
    }

    fn write(&self, draw: impl FnOnce(Format, &mut [u8], &mut [u8])) {
        if let Some(s) = &self.open {
            s.write(draw);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn covered_says_so_under_the_ring() {
        for (w, h) in [(1920, 1080), (1280, 720)] {
            let (mut y, mut uv) = (vec![200; w * h], vec![128; w * h / 2]);
            super::words(w, h, &mut y, &mut uv);
            let dark: Vec<usize> = y.iter().enumerate().filter(|(_, p)| **p < 60).map(|(i, _)| i / w).collect();
            assert!(dark.len() > w * h / 400);
            assert!(dark[0] > h / 2 + h * 84 / 456 && *dark.last().unwrap() < h * 95 / 100);
        }
    }
}
