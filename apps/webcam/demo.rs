//! Capturas de cada pantalla sin móvil, sin adb y sin cámara, para compararlas con el diseño. Solo en depuración:
//!
//! REFLEX_WEBCAM_DEMO=lista REFLEX_WEBCAM_TEMA=oscuro REFLEX_WEBCAM_CAPTURA=lista.png ReflexWebcam

use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use eframe::egui::{self, Context, ViewportCommand};

use crate::app::{Live, Page, SeenBy, Start, Step, WebDoor};
use crate::cable::{Feed, Lens, Phone, Ready, Status, Want};
use crate::config::{Config, Known, Theme};
use crate::output::Output;
use crate::picture::{Picture, Pose};
use crate::wifi::Visit;

pub struct Demo {
    screen: String,
    frames: u32,
}

fn var(name: &str) -> Option<String> {
    if cfg!(debug_assertions) { std::env::var(name).ok().filter(|v| !v.is_empty()) } else { None }
}

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| var("REFLEX_WEBCAM_DEMO").is_some())
}

/// Con sus ajustes en la carpeta temporal, para no tocar los de verdad.
pub fn app_id() -> Option<&'static crate::app_id::AppId> {
    on().then(|| {
        let folder: &'static str = Box::leak(std::env::temp_dir().join("reflex-webcam-capturas").display().to_string().into_boxed_str());
        let id = crate::app_id::AppId { data_folder: folder, ..crate::app_id::WEBCAM };
        &*Box::leak(Box::new(id))
    })
}

/// Para probar la ventana en otro tamaño: `REFLEX_WEBCAM_MEDIDAS=1040x660`.
pub fn size() -> Option<eframe::egui::Vec2> {
    let text = var("REFLEX_WEBCAM_MEDIDAS")?;
    let (w, h) = text.split_once('x')?;
    Some(eframe::egui::vec2(w.parse().ok()?, h.parse().ok()?))
}

impl Demo {
    pub fn from_env() -> Option<Self> {
        let screen = var("REFLEX_WEBCAM_DEMO")?;
        crate::i18n::set(if var("REFLEX_WEBCAM_IDIOMA").as_deref() == Some("en") { crate::i18n::Lang::En } else { crate::i18n::Lang::Es });
        Some(Self { screen, frames: 0 })
    }

    pub fn config(&self) -> Config {
        let theme = match var("REFLEX_WEBCAM_TEMA").as_deref() {
            Some("oscuro") => Theme::Dark,
            Some("grafito") => Theme::Graphite,
            _ => Theme::Light,
        };
        let known = |serial: &str, name: &str, days: i32| Known { serial: serial.into(), name: name.into(), day: crate::config::today() - days, key: None, addr: None, cable: None, make: String::new() };
        let phones = match self.screen.as_str() {
            "ajustes" | "quitar" | "sin-activar" | "guardados" | "conectando" | "desconectado" | "guardado-wifi" => vec![known("a", "Pixel 8", 0), known("b", "Galaxy S23", 6)],
            // Dos tandas: caben tres por fila.
            "siluetas" => vec![known("a", "Pixel 8", 0), known("b", "Galaxy S23", 1), known("c", "Xiaomi 14", 2)],
            "siluetas2" => vec![known("a", "Moto G84", 0), known("b", "iPhone 15", 1), known("c", "Nokia X30", 2)],
            _ => Vec::new(),
        };
        Config { theme, phones, ..Config::default() }
    }

    pub fn camera_missing(&self) -> bool {
        ["sin-activar", "solo-tu"].contains(&self.screen.as_str())
    }

    pub fn removing(&self) -> bool {
        self.screen == "quitar"
    }

    pub fn setting_up(&self) -> Option<Step> {
        Some(match self.screen.as_str() {
            "activar" => Step::Ask,
            "permiso" => Step::Permission(false),
            "activando" => Step::Working(false),
            "camara-lista" => Step::Ready,
            "cancelado" => Step::Denied,
            "error" => Step::Failed(false, 0x8007_0005),
            "anterior" => Step::StillOld,
            "no-quitada" => Step::Failed(true, 0x8007_0020),
            "quitando" => Step::Working(true),
            "quitada" => Step::Removed,
            "reiniciar" => Step::Restart(false),
            "reiniciar-quitar" => Step::Restart(true),
            "windows10" => Step::OldWindows,
            _ => return None,
        })
    }

    pub fn page(&self) -> Page {
        match self.screen.as_str() {
            "ajustes" | "quitar" => Page::Settings,
            "guardados" => Page::Phones,
            _ => Page::Main,
        }
    }

    /// Las pantallas del cable: las demás son con la app.
    pub fn by_cable(&self) -> bool {
        ["cable", "aceptar", "viejo", "movil", "preparando", "sin-internet"].contains(&self.screen.as_str())
    }

    pub fn visit(&self) -> Option<Visit> {
        (self.screen == "numero").then(|| Visit::new("Pixel 8", 482_915, Duration::from_millis(27_900)))
    }

    /// La pantalla del QR.
    pub fn door(&self) -> Option<WebDoor> {
        let s = self.screen.strip_prefix("qr")?;
        let qr = format!("{}#1~192.168.1.30~50000~abcdefgh~{}~{}~{}~PC-SALON", crate::web::PAGE, "Ab1".repeat(11), "0F".repeat(32), "s3".repeat(12));
        Some(WebDoor { qr: Some(qr), entered: s == "-entra", allowed: if s == "-bloqueado" { Some(false) } else { None } })
    }

    pub fn left(&self) -> Option<String> {
        (self.screen == "desconectado").then(|| "Pixel 8".into())
    }

    pub fn start(&self) -> Start {
        let phone = |name: &str, ready| vec![Phone { serial: "a".into(), name: name.into(), ready, make: String::new() }];
        match self.screen.as_str() {
            "aceptar" => Start::Phones(phone("Pixel 8", Ready::NotAccepted)),
            "viejo" => Start::Phones(phone("Moto G7", Ready::TooOld("10".into()))),
            "conectando" | "desconectado" => Start::Phones(vec![Phone { serial: "wifi:a".into(), name: "Pixel 8".into(), ready: Ready::Yes, make: String::new() }]),
            "siluetas" => Start::Phones(phone("Pixel 8", Ready::Yes)),
            "siluetas2" => Start::Phones(phone("Moto G84", Ready::Yes)),
            "movil" => Start::Phones(phone("Galaxy S23", Ready::Yes)),
            "preparando" => Start::Getting(0.62),
            "sin-internet" => Start::Offline,
            _ => Start::Phones(Vec::new()),
        }
    }

    pub fn live(&self) -> Option<Live> {
        let s = self.screen.as_str();
        if !["lista", "solo-tu", "vista", "tapada", "vertical", "suelto", "reconectando", "conectando", "otro", "cambiando", "web", "web-pausa"].contains(&s) {
            return None;
        }
        let lens = |front, zoom| Lens { id: "0".into(), front, fps: vec![30, 60], zoom, sizes: Vec::new() };
        let web = s.starts_with("web");
        Some(Live {
            web,
            wireless: true,
            name: if web { crate::app::no_app() } else if s == "cambiando" { "Galaxy S23" } else { "Pixel 8" }.into(),
            status: match s {
                "suelto" => Status::Unplugged,
                "reconectando" | "web-pausa" => Status::Retrying,
                "conectando" | "cambiando" => Status::Opening,
                _ => Status::Live,
            },
            battery: (!web).then_some(82),
            want: Want { front: false, height: 1080, fps: 60 },
            lenses: if web { vec![Lens { fps: vec![30], ..lens(false, (1.0, 5.0)) }, lens(true, (1.0, 5.0))] } else { vec![lens(false, (0.5, 10.0)), lens(true, (1.0, 1.0))] },
            zoom: if web { 1.0 } else { 1.4 },
            torch: false,
            covered: s == "tapada",
            pose: if s == "vertical" { Pose { quarters: 1, mirror: true } } else { Pose::default() },
            seen: (!["lista", "solo-tu", "vertical", "otro", "web"].contains(&s)).then(|| SeenBy { by: Some("Zoom".into()), minutes: 12, height: 1080 }),
            other: (s == "otro").then(|| Phone { serial: "b".into(), name: "Galaxy S23".into(), ready: Ready::Yes, make: String::new() }),
            from: (s == "cambiando").then(|| "Pixel 8".into()),
        })
    }

    /// Mete el dibujo del diseño como si lo mandara el móvil y, cuando está todo pintado, guarda la captura y cierra.
    pub fn step(&mut self, ctx: &Context, feed: &Feed, out: &Output) {
        ctx.set_pixels_per_point(1.0);
        self.frames += 1;
        ctx.request_repaint();
        if self.frames < 30
            && self.frames % 5 == 0
            && let egui::ImageSource::Bytes { uri, bytes } = egui::include_image!("../../assets/webcam/camara.svg")
        {
            ctx.include_bytes(uri.clone(), bytes);
            let hint = egui::SizeHint::Size { width: 1280, height: 720, maintain_aspect_ratio: true };
            if let Ok(egui::load::ImagePoll::Ready { image }) = ctx.try_load_image(&uri, hint) {
                let flat: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                let mut p = Picture::from_rgba(image.size[0], image.size[1], &flat);
                if self.screen == "vertical" {
                    // El móvil de pie manda la imagen tumbada.
                    let narrow = crop(&p, p.h * 9 / 16 / 2 * 2);
                    p = narrow.posed(Pose { quarters: 3, mirror: false });
                    out.set_pose(Pose { quarters: 1, mirror: true });
                }
                feed.lost.store(["suelto", "reconectando", "web-pausa"].contains(&self.screen.as_str()), Relaxed);
                feed.put(p);
            }
        }
        let Some(path) = var("REFLEX_WEBCAM_CAPTURA") else { return };
        if self.frames == 45 {
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |image| {
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b(), 255]).collect();
                let done = image::save_buffer(&path, &bytes, image.size[0] as u32, image.size[1] as u32, image::ColorType::Rgba8);
                println!("{path}: {done:?}");
                ctx2.send_viewport_cmd(ViewportCommand::Close);
            });
        }
    }
}

/// La franja central, de ancho `w`.
fn crop(p: &Picture, w: usize) -> Picture {
    let x = (p.w - w) / 4 * 2;
    let cut = |plane: &[u8], stride: usize, x: usize, w: usize| plane.chunks_exact(stride).flat_map(|r| r[x..x + w].to_vec()).collect();
    Picture { w, h: p.h, y: cut(&p.y, p.w, x, w), u: cut(&p.u, p.w / 2, x / 2, w / 2), v: cut(&p.v, p.w / 2, x / 2, w / 2) }
}
