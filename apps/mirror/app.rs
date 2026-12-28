//! Interfaz gráfica (egui), diseño «Compacta»: una ventana del tamaño de un móvil.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Sense, Stroke, Vec2, pos2, vec2};

use crate::adb::{Adb, Device, MdnsService};
use crate::android::protocol::{ACTION_DOWN, ACTION_MOVE, ACTION_UP, META_CTRL_ON, POINTER_ID_GENERIC_FINGER};
use crate::android::{ControlMsg, Options, Session, Status, keycode};
use crate::android::session::Shared;
use crate::iphone::{self, Receiver};
use crate::logs::{self, log};
use crate::recorder::Recorder;
use crate::i18n::{self, Lang, t};
use crate::{paths, setup};

// Colores del manual de marca.
const BLUE: Color32 = Color32::from_rgb(0x00, 0x14, 0x89);
const REC: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x4F);

// Colores que cambian con el tema: 0 claro, 1 oscuro, 2 grafito.
static LOOK: AtomicU8 = AtomicU8::new(0);

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
fn pick(light: u32, dark: u32, graphite: u32) -> Color32 {
    hex(match LOOK.load(Ordering::Relaxed) {
        2 => graphite,
        1 => dark,
        _ => light,
    })
}
fn graphite() -> bool {
    LOOK.load(Ordering::Relaxed) == 2
}
fn ink() -> Color32 {
    pick(0x0B0E1A, 0xEEF2FF, 0xE4E6EA)
}
fn muted() -> Color32 {
    pick(0x4A5170, 0xA3ABC8, 0xB1B5BE)
}
fn surface() -> Color32 {
    pick(0xF6F8FC, 0x0C101F, 0x2B2D31)
}
/// Fondo de tarjetas y campos.
fn raised() -> Color32 {
    pick(0xFFFFFF, 0x151A2E, 0x36393F)
}
fn line() -> Color32 {
    pick(0xDCE2F0, 0x262D47, 0x43464D)
}
/// Relleno suave: cuadro de los iconos, notas, filas al pasar el ratón.
fn ice_soft() -> Color32 {
    pick(0xEEF2FF, 0x1E274A, 0x43464D)
}
/// Azul para textos e iconos (en oscuro, el hielo: el azul de marca no se leería; en grafito, gris).
fn accent() -> Color32 {
    pick(0x001489, 0xA9BFFF, 0xD9DBE0)
}
/// Enlaces y «Actualizando a la X».
fn link() -> Color32 {
    pick(0x001489, 0xA9BFFF, 0x8FA3FF)
}
/// Azul para rellenos (botones, tarjeta del móvil).
fn brand() -> Color32 {
    pick(0x001489, 0x2447E0, 0x3A5AD9)
}
/// Azul vivo: interruptor, barra de descarga y texto seleccionado.
fn brand_bright() -> Color32 {
    pick(0x2447E0, 0x2447E0, 0x3A5AD9)
}
/// Texto e iconos sobre azul.
fn on_brand() -> Color32 {
    pick(0xFFFFFF, 0xFFFFFF, 0xF1F3FA)
}
fn on_brand_soft() -> Color32 {
    pick(0xDCE6FF, 0xDCE6FF, 0xDCE4FF)
}
/// Giro de espera.
fn spinner() -> Color32 {
    pick(0x2447E0, 0x2447E0, 0x8FA3FF)
}
fn err_col() -> Color32 {
    pick(0xB42318, 0xFF8A80, 0xF0948C)
}
fn ok_col() -> Color32 {
    pick(0x1D7A46, 0x6EE7A0, 0x8ADBAA)
}
/// Marco del móvil y barra de controles: iguales en claro y en oscuro.
fn bezel() -> Color32 {
    pick(0x151A2E, 0x151A2E, 0x36393F)
}
fn bezel_line() -> Color32 {
    pick(0x262D47, 0x262D47, 0x43464D)
}
fn on_bezel() -> Color32 {
    pick(0xEEF2FF, 0xEEF2FF, 0xE4E6EA)
}
fn on_bezel_soft() -> Color32 {
    pick(0xA3ABC8, 0xA3ABC8, 0xB1B5BE)
}
/// Mensaje emergente y pista de un botón.
fn hint_bg() -> Color32 {
    pick(0x0B0E1A, 0x0B0E1A, 0x1B1C1F)
}
/// Pantalla apagada del móvil, y el azul de los detalles que van sobre la pantalla.
fn screen_off() -> Color32 {
    pick(0x050710, 0x050710, 0x1B1C1F)
}
fn ice() -> Color32 {
    pick(0xA9BFFF, 0xA9BFFF, 0x8FA3FF)
}
/// Velo detrás de los diálogos.
fn modal_scrim() -> Color32 {
    if graphite() { Color32::from_rgba_unmultiplied(20, 21, 24, 153) } else { Color32::from_black_alpha(110) }
}
/// Velo al pasar el ratón: azul, o blanco en grafito.
fn hover_tint(alpha: u8) -> Color32 {
    if graphite() { Color32::from_white_alpha(alpha / 2) } else { Color32::from_rgba_unmultiplied(0x24, 0x47, 0xE0, alpha) }
}

pub const WINDOW: Vec2 = vec2(440.0, 860.0);
const BEZEL: f32 = 8.0;
const GAP: f32 = 12.0;
const TOOLS_W: f32 = 56.0;
const TOOLS_MIN_H: f32 = 560.0;
const TOOLS_MAX_H: f32 = 760.0;

macro_rules! icon {
    ($name:literal) => {
        egui::include_image!(concat!("../../assets/icons/", $name, ".svg"))
    };
}

#[derive(PartialEq, Clone, Copy)]
enum Screen {
    Home,
    Wifi,
    Usb,
    Cast,
    Iphone,
    Settings,
}

/// Las dos formas de «Desde el móvil».
#[derive(Clone, Copy, PartialEq)]
enum CastTab {
    App,
    Miracast,
}

#[derive(Clone, PartialEq)]
enum WifiStage {
    Idle,
    Working(String),
    Done(String),
    Error(String),
}

pub struct ReflexApp {
    screen: Screen,
    lang: Lang,
    theme: ThemePref,
    look_applied: Option<u8>,
    settings_page: SettingsPage,
    adb: Option<Adb>,
    setup: Arc<Mutex<setup::SetupState>>,
    devices: Arc<Mutex<Vec<Device>>>,
    poller_started: bool,
    saved_phones: Vec<SavedPhone>,
    /// Móvil pendiente de quitar de la lista (se pide confirmación).
    confirm_forget: Option<(String, Option<String>)>,
    mdns: Arc<Mutex<Vec<MdnsService>>>,
    mdns_active: Arc<AtomicBool>,
    wifi: Arc<Mutex<WifiStage>>,
    session: Option<Session>,
    /// Receptor de «Enviar pantalla» (Miracast) mientras la pantalla «Desde el móvil» está abierta.
    cast: Option<crate::miracast::Receiver>,
    cast_texture: Option<egui::TextureHandle>,
    cast_seq: u64,
    /// La ventana está en modo móvil porque hay un móvil enviando su pantalla.
    cast_live: bool,
    feature_installing: Arc<AtomicBool>,
    retry_cast_after_install: bool,
    cast_retry_at: Option<Instant>,
    /// Receptor AirPlay (iPhone y iPad) mientras su pantalla está abierta o duplicando.
    airplay: Option<Receiver>,
    /// La ventana está en modo móvil porque el iPhone está duplicando. Comparte con
    /// «Enviar pantalla» la vista de solo ver (`cast_texture`, `cast_seq`).
    ios_live: bool,
    /// Receptor de la app Reflex para Android, junto a Miracast en «Desde el móvil».
    app_rx: Option<crate::companion::Receiver>,
    /// La ventana es el móvil que envía con la app.
    app_live: bool,
    /// QR que se enseña en «Desde el móvil» (texto y textura).
    app_qr: Option<(String, egui::TextureHandle)>,
    cast_tab: CastTab,
    /// Hay un dedo «puesto» en la pantalla del móvil controlado con la app.
    app_touching: bool,
    texture: Option<egui::TextureHandle>,
    last_seq: u64,
    sized_for: (u32, u32),
    tools_hidden: bool,
    mirror_aspect: f32,
    /// Proporción con la que se abrió la ventana (la última conocida de ese móvil).
    expected_aspect: f32,
    /// Alto del móvil (vertical) que dejó el usuario; se recuerda entre sesiones.
    mirror_height: f32,
    /// Redimensionado nativo en curso: último tamaño visto y desde cuándo no cambia.
    native_resize: Option<(Vec2, Instant)>,
    /// Lo que se ve de la ventana al duplicar (móvil, columna, pistas): fuera, se recorta.
    shape: Vec<(egui::Rect, f32)>,
    /// Dónde estaba la ventana principal antes de duplicar, para volver ahí.
    home_pos: Option<egui::Pos2>,
    mirror_pos: Option<egui::Pos2>,
    opts: Options,
    pair_code: String,
    manual: bool,
    manual_pair: String,
    manual_connect: String,
    task_busy: Arc<AtomicBool>,
    task_msg: Arc<Mutex<Option<(bool, String)>>>,
    notice: Option<(String, Instant)>,
    updater: crate::update::Updater,
    mirror_focus: bool,
    touching: bool,
    fullscreen: bool,
    device_screen_off: bool,
    clipboard_seq: u64,
    last_title: String,
}

impl ReflexApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::window::init(cc);
        crate::instance::set_context(&cc.egui_ctx);
        let mut app = Self {
            // Solo en depuración: `REFLEX_PANTALLA=ajustes` abre ahí, para las capturas.
            screen: if cfg!(debug_assertions) && std::env::var("REFLEX_PANTALLA").is_ok_and(|v| v == "ajustes") { Screen::Settings } else { Screen::Home },
            lang: i18n::init(),
            theme: load_theme_pref(),
            look_applied: None,
            settings_page: SettingsPage::Root,
            adb: None,
            setup: Arc::new(Mutex::new(setup::SetupState::default())),
            devices: Arc::new(Mutex::new(Vec::new())),
            poller_started: false,
            saved_phones: load_saved_phones(),
            confirm_forget: None,
            mdns: Arc::new(Mutex::new(Vec::new())),
            mdns_active: Arc::new(AtomicBool::new(false)),
            wifi: Arc::new(Mutex::new(WifiStage::Idle)),
            session: None,
            cast: None,
            cast_texture: None,
            cast_seq: 0,
            cast_live: false,
            feature_installing: Arc::new(AtomicBool::new(false)),
            retry_cast_after_install: false,
            cast_retry_at: None,
            airplay: None,
            ios_live: false,
            app_rx: None,
            app_live: false,
            app_qr: None,
            cast_tab: CastTab::App,
            app_touching: false,
            texture: None,
            last_seq: 0,
            sized_for: (0, 0),
            tools_hidden: false,
            mirror_aspect: 9.0 / 20.0,
            expected_aspect: 9.0 / 20.0,
            mirror_height: load_mirror_height(),
            native_resize: None,
            shape: Vec::new(),
            home_pos: None,
            mirror_pos: None,
            opts: Options::default(),
            pair_code: String::new(),
            manual: false,
            manual_pair: String::new(),
            manual_connect: String::new(),
            task_busy: Arc::new(AtomicBool::new(false)),
            task_msg: Arc::new(Mutex::new(None)),
            notice: None,
            updater: crate::update::Updater::start(cc.egui_ctx.clone()),
            mirror_focus: false,
            touching: false,
            fullscreen: false,
            device_screen_off: false,
            clipboard_seq: 1,
            last_title: String::new(),
        };
        app.refresh_adb(&cc.egui_ctx);
        app
    }

    fn refresh_adb(&mut self, ctx: &egui::Context) {
        if self.adb.is_none() {
            self.adb = paths::find_adb().map(Adb::new);
            if let Some(a) = &self.adb {
                log(format!("Usando adb: {}", a.path.display()));
            }
        }
        if let (Some(adb), false) = (&self.adb, self.poller_started) {
            self.poller_started = true;
            let adb = adb.clone();
            let devices = self.devices.clone();
            let mdns = self.mdns.clone();
            let mdns_active = self.mdns_active.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                if let Err(e) = adb.start_server() {
                    log(format!("No se pudo iniciar adb: {e:#}"));
                }
                loop {
                    if let Ok(list) = adb.devices() {
                        let mut d = devices.lock().unwrap();
                        if *d != list {
                            *d = list;
                            ctx.request_repaint();
                        }
                    }
                    // Solo buscamos móviles en la red mientras el asistente Wi-Fi está abierto.
                    if mdns_active.load(Ordering::Relaxed) {
                        let found = adb.mdns_services().unwrap_or_default();
                        let mut m = mdns.lock().unwrap();
                        if *m != found {
                            *m = found;
                            ctx.request_repaint();
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1500));
                }
            });
        }
    }

    fn components_ready(&self) -> bool {
        self.adb.is_some() && !setup::needs_server()
    }

    fn toast(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        log(&msg);
        self.notice = Some((msg, Instant::now()));
    }

    fn send(&self, msg: ControlMsg) {
        if let Some(s) = &self.session {
            s.send(msg);
        }
    }

    fn press(&self, code: u32) {
        for m in ControlMsg::key_press(code, 0) {
            self.send(m);
        }
    }

    fn background(&self, label: &str, job: impl FnOnce(&Adb) -> anyhow::Result<String> + Send + 'static) {
        let Some(adb) = self.adb.clone() else { return };
        if self.task_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.task_msg.lock().unwrap() = Some((true, format!("{label}…")));
        let busy = self.task_busy.clone();
        let msg = self.task_msg.clone();
        std::thread::spawn(move || {
            let r = job(&adb);
            *msg.lock().unwrap() = Some(match r {
                Ok(m) => (true, m),
                Err(e) => (false, format!("{e:#}")),
            });
            busy.store(false, Ordering::SeqCst);
        });
    }

    fn start_session(&mut self, ctx: &egui::Context, serial: String) {
        let Some(adb) = self.adb.clone() else { return };
        self.stop_session(ctx);
        self.texture = None;
        self.last_seq = 0;
        self.sized_for = (0, 0);
        self.device_screen_off = self.opts.screen_off;
        let serial_for_size = serial.clone();
        self.remember_phone(&serial);
        self.session = Some(Session::start(adb, serial, self.opts.clone(), ctx.clone()));
        // La ventana se abre ya con su tamaño final: el que dejó el usuario y la forma de ese móvil.
        let aspect = load_aspect(&serial_for_size).unwrap_or(9.0 / 20.0);
        self.mirror_height = self.mirror_height.min(max_phone_height(ctx));
        self.expected_aspect = aspect;
        self.mirror_aspect = aspect;
        crate::window::resize(ctx, mirror_window_size(self.mirror_height, aspect));
        self.home_pos = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        if let (Some(x), Some(y)) = (read_mirror_pref("pos_x"), read_mirror_pref("pos_y")) {
            // Solo si sigue dentro de la pantalla (puede que hayas cambiado de monitor).
            let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
            if x > -200.0 && y > -50.0 && x < monitor.x - 100.0 && y < monitor.y - 100.0 {
                crate::window::move_to(ctx, pos2(x, y));
            }
        }
    }

    /// Guarda el móvil en «Tus móviles» (o actualiza su IP).
    fn remember_phone(&mut self, serial: &str) {
        let devices = self.devices.lock().unwrap().clone();
        let Some(d) = devices.iter().find(|d| d.serial == serial) else { return };
        let model = d.label();
        let mut ip = serial_ip(serial);
        if ip.is_empty() && d.is_wireless() {
            // Conectado por mDNS: buscamos su IP entre los servicios anunciados.
            ip = self.mdns.lock().unwrap().iter().find(|s| s.name == serial || serial.starts_with(&s.name)).map(|s| s.ip().to_string()).unwrap_or_default();
        }
        match self.saved_phones.iter_mut().find(|p| p.model == model) {
            Some(p) if !ip.is_empty() => p.ip = ip,
            Some(_) => {}
            None => self.saved_phones.push(SavedPhone { model, ip }),
        }
        store_saved_phones(&self.saved_phones);
    }

    /// «¿Quitar este móvil?» antes de borrarlo de la lista.
    fn forget_dialog(&mut self, ctx: &egui::Context) {
        let Some((model, serial)) = self.confirm_forget.clone() else { return };
        let mut choice = None;
        let frame = egui::Frame::new().fill(raised()).stroke(Stroke::new(1.0, line())).corner_radius(CornerRadius::same(18)).inner_margin(Margin::same(20));
        let modal = egui::Modal::new(egui::Id::unique("quitar_movil")).frame(frame).backdrop_color(modal_scrim()).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(RichText::new(format!("{} {model}?", t("¿Quitar", "Remove"))).size(17.0).strong().color(ink()));
            ui.add_space(6.0);
            let help = if serial.is_some() {
                t("Se desconectará y dejará de salir en la lista. Podrás volver a añadirlo cuando quieras.", "It will disconnect and stop showing in the list. You can add it again any time.")
            } else {
                t("Dejará de salir en la lista. Podrás volver a añadirlo cuando quieras.", "It will stop showing in the list. You can add it again any time.")
            };
            ui.add(egui::Label::new(RichText::new(help).size(13.0).color(muted())).wrap());
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                let cancel = ui.add(egui::Button::new(RichText::new(t("Cancelar", "Cancel")).color(ink())).fill(raised()).stroke(Stroke::new(1.0, line())).corner_radius(CornerRadius::same(10)).min_size(vec2(w, 40.0)));
                if cancel.clicked() {
                    choice = Some(false);
                }
                let remove = ui.add(egui::Button::new(RichText::new(t("Quitar", "Remove")).strong().color(on_brand())).fill(pick(0xB42318, 0xD93A2F, 0xC2392E)).corner_radius(CornerRadius::same(10)).min_size(vec2(w, 40.0)));
                hover_overlay(ui, &remove, 10, Color32::from_white_alpha(24));
                if remove.clicked() {
                    choice = Some(true);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                self.confirm_forget = None;
                self.forget_phone(&model, serial);
            }
            Some(false) => self.confirm_forget = None,
            None => {}
        }
    }

    fn forget_phone(&mut self, model: &str, serial: Option<String>) {
        self.saved_phones.retain(|p| p.model != model);
        store_saved_phones(&self.saved_phones);
        if let (Some(serial), Some(adb)) = (serial, self.adb.clone()) {
            std::thread::spawn(move || {
                let _ = adb.disconnect(&serial);
            });
        }
    }

    /// Vuelve a conectar por Wi-Fi un móvil guardado: lo busca en la red por su IP.
    fn reconnect_phone(&mut self, phone: SavedPhone) {
        self.background(t("Conectando", "Connecting"), move |adb| {
            for _ in 0..6 {
                let found = adb.mdns_services().unwrap_or_default();
                if let Some(s) = found.iter().find(|s| s.is_connect() && s.ip() == phone.ip) {
                    adb.connect(&s.addr)?;
                    return Ok(format!("{} {}", t("Conectado a", "Connected to"), phone.model));
                }
                std::thread::sleep(Duration::from_millis(600));
            }
            anyhow::bail!(
                "{}",
                t("No aparece en la red. Comprueba que el móvil está en la misma Wi-Fi y con «Depuración inalámbrica» activada.", "It is not on the network. Check the phone is on the same Wi-Fi with “Wireless debugging” turned on.")
            )
        });
    }

    fn stop_session(&mut self, ctx: &egui::Context) {
        let had = self.session.is_some();
        if let Some(s) = self.session.take() {
            s.stop();
            for n in s.shared.notices.lock().unwrap().drain(..) {
                self.notice = Some((n, Instant::now()));
            }
        }
        self.texture = None;
        self.touching = false;
        let was_fullscreen = std::mem::take(&mut self.fullscreen);
        if was_fullscreen {
            crate::window::set_fullscreen(ctx, false);
        }
        if had {
            // Recuerda dónde dejaste el móvil (a pantalla completa, la posición aún es la del
            // monitor: se deja la que había) y devuelve la ventana principal a su sitio.
            if let Some(r) = ctx.input(|i| i.viewport().outer_rect).filter(|_| !was_fullscreen) {
                write_mirror_pref("pos_x", format!("{:.0}", r.min.x));
                write_mirror_pref("pos_y", format!("{:.0}", r.min.y));
            }
            if let Some(p) = self.home_pos.take() {
                crate::window::move_to(ctx, p);
            }
            crate::window::resize(ctx, WINDOW);
        }
    }

    fn start_cast(&mut self, ctx: &egui::Context) {
        if self.cast.is_none() {
            self.cast = Some(crate::miracast::Receiver::start(ctx.clone()));
        }
        if self.app_rx.is_none() {
            self.app_rx = Some(crate::companion::Receiver::start(ctx.clone()));
            self.app_qr = None;
        }
    }

    /// Deja de recibir y vuelve al inicio.
    fn stop_cast(&mut self, ctx: &egui::Context) {
        if self.cast_live {
            self.leave_cast_window(ctx);
        }
        if let Some(c) = self.cast.take() {
            c.stop();
        }
        if self.app_live {
            self.leave_app_window(ctx);
        }
        if let Some(r) = self.app_rx.take() {
            r.stop();
        }
        self.screen = Screen::Home;
    }

    /// La app Reflex ha empezado a enviar: la ventana pasa a ser el móvil.
    fn enter_app_window(&mut self, ctx: &egui::Context) {
        self.app_live = true;
        self.app_touching = false;
        let aspect = self.app_rx.as_ref().map(|r| *r.shared.video_size.lock().unwrap()).filter(|(w, h)| *w > 0 && *h > 0).map_or(9.0 / 20.0, |(w, h)| w as f32 / h as f32);
        self.enter_view_window(ctx, aspect);
    }

    fn leave_app_window(&mut self, ctx: &egui::Context) {
        self.app_live = false;
        self.leave_view_window(ctx);
    }

    /// Corta el móvil de la app y vuelve a «Desde el móvil», que sigue esperando.
    fn disconnect_app(&mut self, ctx: &egui::Context) {
        if let Some(r) = &self.app_rx {
            r.disconnect();
        }
        if self.app_live {
            self.leave_app_window(ctx);
        }
    }

    /// Un móvil ha empezado a enviar: la ventana pasa a ser el móvil.
    fn enter_cast_window(&mut self, ctx: &egui::Context) {
        self.cast_live = true;
        self.enter_view_window(ctx, 9.0 / 20.0);
    }

    fn leave_cast_window(&mut self, ctx: &egui::Context) {
        self.cast_live = false;
        self.leave_view_window(ctx);
    }

    /// El iPhone ha empezado a duplicar: la ventana pasa a ser el iPhone.
    fn enter_ios_window(&mut self, ctx: &egui::Context) {
        self.ios_live = true;
        self.enter_view_window(ctx, load_aspect("iphone").unwrap_or(9.0 / 19.5));
    }

    fn leave_ios_window(&mut self, ctx: &egui::Context) {
        self.ios_live = false;
        self.leave_view_window(ctx);
    }

    fn start_airplay(&mut self, ctx: &egui::Context) {
        if self.airplay.is_none() {
            self.airplay = Some(Receiver::start("Reflex Mirror".into(), ctx.clone()));
        }
    }

    /// Deja de recibir del iPhone y vuelve al inicio.
    fn stop_airplay(&mut self, ctx: &egui::Context) {
        if self.ios_live {
            self.leave_ios_window(ctx);
        }
        if let Some(r) = self.airplay.take() {
            r.stop();
        }
        self.screen = Screen::Home;
    }

    /// La ventana de solo ver (Miracast o iPhone) se abre con la forma del móvil.
    fn enter_view_window(&mut self, ctx: &egui::Context, aspect: f32) {
        self.cast_texture = None;
        self.cast_seq = 0;
        self.sized_for = (0, 0);
        self.mirror_height = self.mirror_height.min(max_phone_height(ctx));
        self.expected_aspect = aspect;
        self.mirror_aspect = aspect;
        self.home_pos = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        crate::window::resize(ctx, mirror_window_size(self.mirror_height, aspect));
        if let (Some(x), Some(y)) = (read_mirror_pref("pos_x"), read_mirror_pref("pos_y")) {
            let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
            if x > -200.0 && y > -50.0 && x < monitor.x - 100.0 && y < monitor.y - 100.0 {
                crate::window::move_to(ctx, pos2(x, y));
            }
        }
    }

    fn leave_view_window(&mut self, ctx: &egui::Context) {
        self.cast_texture = None;
        let was_fullscreen = std::mem::take(&mut self.fullscreen);
        if was_fullscreen {
            crate::window::set_fullscreen(ctx, false);
        }
        if let Some(r) = ctx.input(|i| i.viewport().outer_rect).filter(|_| !was_fullscreen) {
            write_mirror_pref("pos_x", format!("{:.0}", r.min.x));
            write_mirror_pref("pos_y", format!("{:.0}", r.min.y));
        }
        if let Some(p) = self.home_pos.take() {
            crate::window::move_to(ctx, p);
        }
        crate::window::resize(ctx, WINDOW);
    }

    /// Asistente Wi-Fi: vincula con el código y se conecta al móvil encontrado en la red.
    fn start_pairing(&mut self, pairing: Option<String>) {
        let Some(adb) = self.adb.clone() else { return };
        let code: String = self.pair_code.chars().filter(|c| c.is_ascii_digit()).collect();
        let manual_connect = self.manual_connect.trim().to_string();
        let wifi = self.wifi.clone();
        let mdns = self.mdns.clone();
        *wifi.lock().unwrap() = WifiStage::Working(t("Vinculando…", "Pairing…").into());
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<String> {
                let mut ip = None;
                if let Some(addr) = pairing {
                    adb.pair(&addr, &code)?;
                    ip = addr.rsplit_once(':').map(|(ip, _)| ip.to_string());
                }
                *wifi.lock().unwrap() = WifiStage::Working(t("Conectando…", "Connecting…").into());
                if !manual_connect.is_empty() {
                    adb.connect(&manual_connect)?;
                    return Ok(manual_connect);
                }
                // Tras vincular, el móvil se anuncia como listo para conectar.
                for _ in 0..20 {
                    let found = adb.mdns_services().unwrap_or_default();
                    *mdns.lock().unwrap() = found.clone();
                    if let Some(s) = found.iter().find(|s| s.is_connect() && ip.as_deref().is_none_or(|ip| s.ip() == ip)) {
                        adb.connect(&s.addr)?;
                        return Ok(s.addr.clone());
                    }
                    std::thread::sleep(Duration::from_millis(700));
                }
                anyhow::bail!("{}", t("Vinculado, pero el móvil no apareció en la red. Escribe su IP y puerto a mano", "Paired, but the phone did not show up on the network. Type its IP and port"))
            })();
            *wifi.lock().unwrap() = match result {
                Ok(serial) => WifiStage::Done(serial),
                Err(e) => WifiStage::Error(format!("{e:#}")),
            };
        });
    }

    /// Estado compartido de lo que se ve y se puede capturar: el Android o el iPhone.
    fn active_shared(&self) -> Option<Arc<Shared>> {
        match (&self.session, &self.airplay) {
            (Some(s), _) => Some(s.shared.clone()),
            (None, Some(r)) if self.ios_live => Some(r.shared.clone()),
            _ if self.app_live => self.app_rx.as_ref().map(|r| r.shared.clone()),
            _ => None,
        }
    }

    fn screenshot(&mut self) {
        let Some(shared) = self.active_shared() else { return };
        let (rgba, w, h) = {
            let f = shared.frame.lock().unwrap();
            let rgba: Vec<u8> = f.image.as_ref().map(|i| i.pixels.iter().flat_map(|p| p.to_array()).collect()).unwrap_or_default();
            (rgba, f.width as u32, f.height as u32)
        };
        if w == 0 {
            return;
        }
        let dir = paths::screenshots_dir();
        let path = dir.join(format!("captura_{}.png", paths::timestamp()));
        let r = std::fs::create_dir_all(&dir)
            .map_err(anyhow::Error::from)
            .and_then(|_| image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8).map_err(anyhow::Error::from));
        match r {
            Ok(()) => self.toast(format!("{} {}", t("Captura guardada en", "Screenshot saved to"), path.display())),
            Err(e) => self.toast(format!("{}: {e:#}", t("No se pudo guardar la captura", "Could not save the screenshot"))),
        }
    }

    fn is_recording(&self) -> bool {
        self.active_shared().is_some_and(|s| s.recorder.lock().unwrap().is_some())
    }

    fn toggle_recording(&mut self) {
        let Some(shared) = self.active_shared() else { return };
        if self.is_recording() {
            crate::android::session::finish_recording(&shared);
        } else {
            let path = paths::recordings_dir().join(format!("grabacion_{}.mp4", paths::timestamp()));
            *shared.recorder.lock().unwrap() = Some(Recorder::new(path));
            if let Some(s) = &self.session {
                s.send(ControlMsg::ResetVideo);
                self.toast("Grabando. Pulsa otra vez para parar");
            } else if self.app_live {
                self.toast(t("Grabación preparada: empieza en un par de segundos", "Recording armed: it starts in a couple of seconds"));
            } else {
                // AirPlay no deja pedir un fotograma clave: se empieza con el siguiente.
                self.toast(t(
                    "Grabación preparada: empieza con el siguiente fotograma clave del iPhone (sin sonido)",
                    "Recording armed: it starts with the iPhone's next key frame (no sound)",
                ));
            }
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        crate::window::set_fullscreen(ctx, self.fullscreen);
    }

    // ---------------------------------------------------------------- pantallas

    /// Barra de título propia: se arrastra para mover la ventana.
    fn header(&mut self, ui: &mut egui::Ui, title: Option<&str>) {
        let ctx = ui.ctx().clone();
        let bar = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 44.0));
        // Se registra antes que los botones para que estos tengan prioridad.
        let drag = ui.interact(bar, ui.scope_id().with("barra"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        ui.horizontal(|ui| {
            ui.set_height(44.0);
            if let Some(title_text) = title {
                if icon_button(ui, icon!("back"), muted(), t("Volver", "Back")).clicked() {
                    if self.screen == Screen::Settings && self.settings_page != SettingsPage::Root {
                        self.settings_page = SettingsPage::Root;
                        return;
                    }
                    self.screen = Screen::Home;
                    self.mdns_active.store(false, Ordering::Relaxed);
                }
                ui.label(RichText::new(title_text).size(16.0).strong().color(ink()));
            } else {
                ui.add(egui::Image::new(egui::include_image!("../../assets/icon-64.png")).fit_to_exact_size(vec2(26.0, 26.0)));
                ui.label(RichText::new("Reflex Mirror").size(18.0).strong().color(accent()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if icon_button(ui, icon!("close"), muted(), t("Cerrar", "Close")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if icon_button(ui, icon!("minus"), muted(), t("Minimizar", "Minimize")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if title.is_none() && self.components_ready() && icon_button(ui, icon!("settings"), muted(), t("Ajustes", "Settings")).clicked() {
                    self.screen = Screen::Settings;
                    self.settings_page = SettingsPage::Root;
                }
            });
        });
    }

    fn setup_view(&mut self, ui: &mut egui::Ui) {
        self.header(ui, None);
        // Con el aviso de error, el logo encoge: el botón tiene que caber en la ventana mínima.
        let failed = self.setup.lock().unwrap().error.is_some();
        let (top, logo, gap) = if failed { (8.0, 56.0, 10.0) } else { (40.0, 96.0, 16.0) };
        ui.add_space(top);
        ui.vertical_centered(|ui| {
            ui.add(egui::Image::new(egui::include_image!("../../assets/icon-128.png")).fit_to_exact_size(vec2(logo, logo)));
            ui.add_space(gap);
            ui.label(RichText::new(t("Te damos la bienvenida", "Welcome")).size(24.0).strong().color(ink()));
            ui.add_space(8.0);
            ui.label(RichText::new(t("Antes de empezar hay que descargar dos componentes libres (unos 15 MB). Solo se hace una vez.", "Before you start, Reflex Mirror needs to download two free components (about 15 MB). This only happens once.")).color(muted()));
        });
        ui.add_space(24.0);
        let st = self.setup.lock().unwrap();
        let running = st.running;
        let err = st.error.clone();
        if running {
            ui.label(RichText::new(&st.message).color(muted()));
            let bar = ui.add(egui::ProgressBar::new(st.progress).fill(brand_bright())).rect;
            // El número va en blanco sobre lo azul y en el color del texto sobre lo que falta.
            let edge = bar.left() + (bar.width() * st.progress.clamp(0.0, 1.0)).max(bar.height());
            let (filled, rest) = (egui::Rect::from_min_max(bar.min, pos2(edge, bar.bottom())), egui::Rect::from_min_max(pos2(edge, bar.top()), bar.max));
            for (part, color) in [(filled, on_brand()), (rest, ink())] {
                let at = bar.left_center() + vec2(8.0, 0.0);
                ui.painter().with_clip_rect(part).text(at, egui::Align2::LEFT_CENTER, format!("{:.0}%", st.progress * 100.0), egui::TextStyle::Button.resolve(ui.style()), color);
            }
        }
        drop(st);
        let label = if err.is_some() { t("Reintentar", "Try again") } else { t("Descargar y empezar", "Download and start") };
        if let Some(e) = err {
            card(raised(), Some(line())).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icon_tile(ui, icon!("info"), err_col(), err_col().gamma_multiply(0.12));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("{} {}", t("No se pudo descargar", "Couldn't download"), e.component)).strong().color(ink()));
                        ui.add(egui::Label::new(RichText::new(t("Comprueba tu conexión a internet y vuelve a intentarlo.", "Check your internet connection and try again.")).size(12.0).color(muted())).wrap());
                    });
                });
                ui.add_space(12.0);
                for (name, value) in [(t("Archivo", "File"), e.file()), (t("Desde", "From"), e.host()), (t("Motivo", "Reason"), e.cause.as_str())] {
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui_with_layout(vec2(52.0, 16.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                            ui.set_min_width(52.0);
                            ui.label(RichText::new(name).size(12.0).color(muted()));
                        });
                        ui.add(egui::Label::new(RichText::new(value).size(12.0).color(ink())).wrap());
                    });
                }
            });
        }
        ui.add_space(12.0);
        if !running && primary_button(ui, label, None).clicked() {
            setup::start(self.setup.clone(), ui.ctx().clone());
        }
    }

    fn home_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.header(ui, None);
        ui.add_space(16.0);
        self.update_banner(ui, ctx);

        let devices = self.devices.lock().unwrap().clone();
        let mut start = None;
        let mut to_wifi = None;
        let mut forget: Option<(String, Option<String>)> = None;
        let mut reconnect = None;
        let offline: Vec<SavedPhone> = self.saved_phones.iter().filter(|p| !devices.iter().any(|d| d.label() == p.model)).cloned().collect();
        let max_list = (ui.available_height() - 440.0).max(120.0);
        egui::ScrollArea::vertical().max_height(max_list).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            for d in devices.iter().filter(|d| d.state == "device") {
                card(brand(), None).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon_tile(ui, icon!("smartphone"), on_brand(), brand_bright());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(d.label()).size(16.0).strong().color(on_brand()));
                            let how = if d.is_wireless() { t("Por Wi-Fi", "Over Wi-Fi") } else { t("Por cable USB", "Over USB cable") };
                            ui.label(RichText::new(how).size(12.0).color(on_brand_soft()));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            let tip = if d.is_wireless() {
                                t("Desconectar y quitar de la lista", "Disconnect and remove from the list")
                            } else {
                                t("Quitar de la lista (desenchufa el cable para que deje de salir)", "Remove from the list (unplug the cable so it stops showing)")
                            };
                            if icon_button(ui, icon!("close"), on_brand_soft(), tip).clicked() {
                                forget = Some((d.label(), d.is_wireless().then(|| d.serial.clone())));
                            }
                        });
                    });
                    ui.add_space(12.0);
                    let b = egui::Button::image_and_text(
                        egui::Image::new(icon!("play")).tint(BLUE).fit_to_exact_size(vec2(16.0, 16.0)),
                        RichText::new(t("Duplicar", "Mirror")).strong().size(15.0).color(BLUE),
                    )
                    .fill(Color32::WHITE)
                    .corner_radius(CornerRadius::same(12))
                    .min_size(vec2(ui.available_width(), 46.0));
                    let r = ui.add(b);
                    hover_overlay(ui, &r, 12, hover_tint(30));
                    if r.clicked() {
                        start = Some(d.serial.clone());
                    }
                    if !d.is_wireless() {
                        ui.add_space(4.0);
                        let link = ui.add(egui::Button::new(RichText::new(t("Pasar a Wi-Fi y quitar el cable", "Switch to Wi-Fi and unplug")).size(12.0).color(on_brand())).frame(false));
                        if link.clicked() {
                            to_wifi = Some(d.serial.clone());
                        }
                    }
                });
                ui.add_space(10.0);
            }
            for d in devices.iter().filter(|d| d.state == "unauthorized") {
                card(raised(), Some(line())).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon_tile(ui, icon!("smartphone"), accent(), ice_soft());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(d.label()).strong().color(ink()));
                            ui.label(RichText::new(t("Acepta el aviso «¿Permitir depuración?» en el móvil", "Accept the “Allow debugging?” prompt on the phone")).size(12.0).color(muted()));
                        });
                    });
                });
                ui.add_space(10.0);
            }
            // Móviles con los que ya has duplicado y que ahora no están conectados.
            for p in &offline {
                card(raised(), Some(line())).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon_tile(ui, icon!("smartphone"), muted(), surface());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&p.model).strong().color(ink()));
                            let sub = if p.ip.is_empty() { t("Sin conexión. Conéctalo por cable", "Offline. Plug in the cable") } else { t("Sin conexión", "Offline") };
                            ui.label(RichText::new(sub).size(12.0).color(muted()));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if icon_button(ui, icon!("close"), muted(), t("Quitar de la lista", "Remove from the list")).clicked() {
                                forget = Some((p.model.clone(), None));
                            }
                            if !p.ip.is_empty() {
                                let b = egui::Button::new(RichText::new(t("Conectar", "Connect")).size(13.0).strong().color(accent()))
                                    .fill(ice_soft())
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(vec2(0.0, 34.0));
                                let r = ui.add(b);
                                hover_overlay(ui, &r, 10, hover_tint(26));
                                if r.on_hover_text(t("Lo busca en tu Wi-Fi. Necesita «Depuración inalámbrica» activada", "Looks for it on your Wi-Fi. Needs “Wireless debugging” on")).clicked() {
                                    reconnect = Some(p.clone());
                                }
                            }
                        });
                    });
                });
                ui.add_space(8.0);
            }
        });
        if forget.is_some() {
            self.confirm_forget = forget;
        }
        self.forget_dialog(ctx);
        if let Some(p) = reconnect {
            self.reconnect_phone(p);
        }
        if let Some(serial) = start {
            self.start_session(ctx, serial);
        }
        if let Some(serial) = to_wifi {
            self.background(t("Pasando a Wi-Fi", "Switching to Wi-Fi"), move |adb| adb.switch_to_wifi(&serial).map(|_| t("Listo. Ya puedes quitar el cable", "Done. You can unplug the cable").into()));
        }
        if let Some((ok, msg)) = self.task_msg.lock().unwrap().clone() {
            ui.label(RichText::new(msg).size(12.0).color(if ok { ok_col() } else { err_col() }));
            ui.add_space(6.0);
        }

        // Opciones para añadir un móvil, repartidas por sistema: Android e iPhone.
        ui.add_space(8.0);
        section(ui, "ANDROID");
        if option_card(ui, icon!("wifi"), t("Sin cable", "Wireless"), t("Ver y controlar por Wi-Fi", "View and control over Wi-Fi")).clicked() {
            self.screen = Screen::Wifi;
            self.mdns_active.store(true, Ordering::Relaxed);
            *self.wifi.lock().unwrap() = WifiStage::Idle;
            self.pair_code.clear();
        }
        ui.add_space(8.0);
        if option_card(ui, icon!("plug"), t("Con cable", "With cable"), t("Ver y controlar por USB", "View and control over USB")).clicked() {
            self.screen = Screen::Usb;
        }
        ui.add_space(8.0);
        if option_card(ui, icon!("cast"), t("Desde el móvil", "From the phone"), t("Con la app Reflex Mirror o «Enviar pantalla»", "With the Reflex Mirror app or “Cast”")).clicked() {
            self.screen = Screen::Cast;
            self.start_cast(ctx);
        }
        ui.add_space(14.0);
        section(ui, "IPHONE / IPAD");
        if option_card(ui, icon!("tablet"), t("Duplicar pantalla", "Screen Mirroring"), t("Por AirPlay, con imagen y sonido. Solo ver", "Over AirPlay, with picture and sound. View only")).clicked() {
            self.screen = Screen::Iphone;
            self.start_airplay(ctx);
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            // Como en Reflex Desk: la versión a la izquierda y, a la derecha, cómo va la
            // actualización. Mientras no hay ninguna, el lema.
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
            let font = egui::FontId::proportional(11.0);
            let version = format!("{} {}", t("Versión", "Version"), env!("CARGO_PKG_VERSION"));
            ui.painter().text(r.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, version, font.clone(), muted());
            let right = r.right_center() - vec2(8.0, 0.0);
            let Some(note) = self.update_note() else {
                ui.painter().text(right, egui::Align2::RIGHT_CENTER, t("Libre, open source y sin límite de tiempo", "Free, open source, no time limits"), font, muted());
                return;
            };
            ui.painter().text(right, egui::Align2::RIGHT_CENTER, note, font, link());
            ctx.request_repaint_after(Duration::from_millis(100));
        });
    }

    fn wifi_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.header(ui, Some(t("Sin cable", "Wireless")));
        ui.add_space(12.0);
        let stage = self.wifi.lock().unwrap().clone();
        if let WifiStage::Done(serial) = &stage {
            let serial = serial.clone();
            *self.wifi.lock().unwrap() = WifiStage::Idle;
            self.mdns_active.store(false, Ordering::Relaxed);
            self.screen = Screen::Home;
            self.start_session(ctx, serial);
            return;
        }

        let services = self.mdns.lock().unwrap().clone();
        let pairing = services.iter().find(|s| s.is_pairing()).cloned();
        let step = if pairing.is_some() || self.manual { 2 } else { 1 };
        steps(ui, step, 3);
        ui.add_space(20.0);

        if step == 1 {
            ui.label(RichText::new(t("Prepara tu móvil", "Get your phone ready")).size(24.0).strong().color(ink()));
            ui.add_space(10.0);
            numbered(ui, 1, t("Conecta el móvil a la misma Wi-Fi que este PC.", "Connect the phone to the same Wi-Fi as this PC."));
            numbered(ui, 2, t("Ajustes, Opciones de desarrollador, activa «Depuración inalámbrica».", "Settings, Developer options, turn on “Wireless debugging”."));
            numbered(ui, 3, t("Entra en «Depuración inalámbrica» y pulsa «Vincular dispositivo con código de vinculación».", "Open “Wireless debugging” and tap “Pair device with pairing code”."));
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0).color(spinner()));
                ui.label(RichText::new(t("Buscando tu móvil en la red…", "Looking for your phone on the network…")).color(muted()));
            });
            ui.add_space(14.0);
            ui.label(RichText::new(t("¿No tienes «Opciones de desarrollador»? Ve a Ajustes, Información del teléfono y pulsa 7 veces «Número de compilación».", "No “Developer options”? Go to Settings, About phone and tap “Build number” 7 times.")).size(12.0).color(muted()));
        } else {
            ui.label(RichText::new(t("Escribe el código que ves en tu móvil", "Type the code shown on your phone")).size(24.0).strong().color(ink()));
            ui.add_space(14.0);
            let input = egui::TextEdit::singleline(&mut self.pair_code)
                .hint_text("123456")
                .font(egui::FontId::monospace(30.0))
                .align(egui::Align2::CENTER_CENTER)
                .char_limit(7)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(12, 14));
            ui.add(input);
            ui.add_space(12.0);
            if let Some(p) = &pairing {
                card(raised(), Some(line())).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon_tile(ui, icon!("smartphone"), accent(), ice_soft());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(t("Móvil encontrado", "Phone found")).strong().color(ink()));
                            ui.label(RichText::new(p.ip()).monospace().size(12.0).color(muted()));
                        });
                    });
                });
            }
        }

        ui.add_space(14.0);
        match &stage {
            WifiStage::Working(m) => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(spinner()));
                    ui.label(RichText::new(m).color(muted()));
                });
            }
            WifiStage::Error(e) => {
                ui.label(RichText::new(e).color(err_col()));
            }
            _ => {}
        }

        ui.add_space(8.0);
        let manual_label = if self.manual { t("Ocultar opciones a mano", "Hide manual options") } else { t("Escribir la IP a mano", "Type the IP manually") };
        if ui.add(egui::Button::new(RichText::new(manual_label).size(13.0).color(link())).frame(false)).clicked() {
            self.manual = !self.manual;
        }
        if self.manual {
            ui.label(RichText::new(t("IP y puerto de vinculación (opcional si ya está vinculado)", "Pairing IP and port (optional if already paired)")).size(12.0).color(muted()));
            ui.add(egui::TextEdit::singleline(&mut self.manual_pair).hint_text("192.168.1.40:37123").desired_width(f32::INFINITY));
            ui.label(RichText::new(t("IP y puerto para conectar", "IP and port to connect")).size(12.0).color(muted()));
            ui.add(egui::TextEdit::singleline(&mut self.manual_connect).hint_text("192.168.1.40:41555").desired_width(f32::INFINITY));
        }

        let digits = self.pair_code.chars().filter(|c| c.is_ascii_digit()).count();
        let working = matches!(stage, WifiStage::Working(_));
        let pair_addr = if !self.manual_pair.trim().is_empty() { Some(self.manual_pair.trim().to_string()) } else { pairing.map(|p| p.addr) };
        let can = !working && ((digits == 6 && pair_addr.is_some()) || (self.manual && !self.manual_connect.trim().is_empty()));
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if primary_button(ui, t("Vincular y duplicar", "Pair and mirror"), None).clicked() && can {
                let addr = if digits == 6 { pair_addr } else { None };
                self.start_pairing(addr);
            }
        });
    }

    fn usb_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.header(ui, Some(t("Con cable", "With cable")));
        ui.add_space(16.0);
        ui.label(RichText::new(t("Conecta tu móvil por USB", "Connect your phone over USB")).size(24.0).strong().color(ink()));
        ui.add_space(10.0);
        numbered(ui, 1, t("Ajustes, Información del teléfono: pulsa 7 veces «Número de compilación».", "Settings, About phone: tap “Build number” 7 times."));
        numbered(ui, 2, t("Opciones de desarrollador: activa «Depuración USB».", "Developer options: turn on “USB debugging”."));
        numbered(ui, 3, t("Conecta el cable y acepta el aviso del móvil.", "Plug in the cable and accept the prompt on the phone."));
        ui.add_space(18.0);
        let devices = self.devices.lock().unwrap().clone();
        let usb: Vec<_> = devices.iter().filter(|d| !d.is_wireless()).cloned().collect();
        if usb.is_empty() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0).color(spinner()));
                ui.label(RichText::new(t("Esperando a tu móvil…", "Waiting for your phone…")).color(muted()));
            });
            ui.add_space(10.0);
            ui.label(RichText::new(t("Si no aparece, prueba otro cable: algunos solo cargan. En Xiaomi activa también «Depuración USB (ajustes de seguridad)».", "If it does not show up, try another cable: some only charge. On Xiaomi also turn on “USB debugging (Security settings)”.")).size(12.0).color(muted()));
        }
        let mut start = None;
        for d in &usb {
            card(raised(), Some(line())).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icon_tile(ui, icon!("smartphone"), accent(), ice_soft());
                    ui.vertical(|ui| {
                        ui.label(RichText::new(d.label()).strong().color(ink()));
                        let st = if d.state == "device" { t("Listo", "Ready") } else { t("Acepta el aviso en el móvil", "Accept the prompt on the phone") };
                        ui.label(RichText::new(st).size(12.0).color(muted()));
                    });
                });
                if d.state == "device" {
                    ui.add_space(10.0);
                    if primary_button(ui, t("Duplicar", "Mirror"), Some(icon!("play"))).clicked() {
                        start = Some(d.serial.clone());
                    }
                }
            });
            ui.add_space(8.0);
        }
        if let Some(s) = start {
            self.screen = Screen::Home;
            self.start_session(ctx, s);
        }
    }

    fn cast_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.header(ui, Some(t("Desde el móvil", "From the phone")));
        ui.add_space(12.0);
        let tabs = [(t("App Reflex Mirror", "Reflex Mirror app"), CastTab::App), (t("Enviar pantalla", "Screen cast"), CastTab::Miracast)];
        if let Some(v) = segmented(ui, &tabs, &self.cast_tab) {
            self.cast_tab = v;
        }
        ui.add_space(16.0);
        if self.cast_tab == CastTab::App {
            self.app_cast_view(ui, ctx);
            return;
        }
        let status = self.cast.as_ref().map(|c| c.status()).unwrap_or(crate::miracast::CastStatus::Starting);
        let mut retry = false;
        match &status {
            crate::miracast::CastStatus::NeedsFeature => {
                ui.label(RichText::new(t("Falta un componente de Windows", "Windows needs one extra component")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(t("Para recibir la pantalla del móvil, Windows necesita «Pantalla inalámbrica». Es gratis y de Microsoft. Solo se instala una vez.", "To receive your phone's screen, Windows needs “Wireless Display”. It is free, from Microsoft, and installs once.")).color(muted()));
                ui.add_space(14.0);
                let installing = self.feature_installing.load(Ordering::SeqCst);
                if !installing && crate::miracast::installed_but_unsupported() {
                    card(ice_soft(), None).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(t("Instalado, pero Windows dice que este PC no puede recibir", "Installed, but Windows says this PC cannot receive")).strong().color(accent()));
                        ui.add_space(4.0);
                        ui.label(RichText::new(t("Suele ser el Wi-Fi: tiene que estar encendido (aunque uses cable para internet) y su controlador debe admitir recibir Miracast. Abre «Proyectar en este PC»: si Windows dice ahí que no se puede, este PC no podrá recibir «Enviar pantalla». Usa «Sin cable» o «Con cable», o la app Reflex Mirror.", "It is usually the Wi-Fi: it must be on (even if you use a cable for internet) and its driver must support receiving Miracast. Open “Projecting to this PC”: if Windows says it is not possible there, this PC cannot receive screen cast. Use Wireless or With cable, or the Reflex Mirror app.")).size(13.0).color(ink()));
                    });
                    ui.add_space(8.0);
                    if primary_button(ui, t("Abrir «Proyectar en este PC»", "Open “Projecting to this PC”"), None).clicked() {
                        crate::miracast::open_projection_settings();
                    }
                    ui.add_space(6.0);
                    if ui.add(egui::Button::new(RichText::new(t("Probar otra vez", "Try again")).size(13.0).color(link())).frame(false)).clicked() {
                        retry = true;
                    }
                } else if !installing && crate::miracast::installed_needs_restart() {
                    card(ice_soft(), None).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(t("Ya está instalado: falta reiniciar el PC", "Already installed: restart the PC")).strong().color(accent()));
                        ui.add_space(4.0);
                        ui.label(RichText::new(t("Windows activa «Pantalla inalámbrica» al reiniciar. Comprueba también que el Wi-Fi del PC está encendido: se usa para recibir aunque tengas internet por cable.", "Windows turns on “Wireless Display” after a restart. Also check the PC's Wi-Fi is on: it is used to receive even if your internet comes through a cable.")).size(13.0).color(ink()));
                    });
                    ui.add_space(8.0);
                    if ui.add(egui::Button::new(RichText::new(t("Ya he reiniciado, probar otra vez", "I have restarted, try again")).size(13.0).color(link())).frame(false)).clicked() {
                        retry = true;
                    }
                } else if installing {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(spinner()));
                        ui.label(RichText::new(t("Instalando… puede tardar unos minutos.", "Installing… it can take a few minutes.")).color(muted()));
                    });
                } else {
                    ui.label(RichText::new(t("Windows te pedirá permiso de administrador.", "Windows will ask for administrator permission.")).size(12.0).color(muted()));
                    ui.add_space(8.0);
                    if primary_button(ui, t("Instalar ahora", "Install now"), None).clicked() {
                        let flag = self.feature_installing.clone();
                        let ctx = ui.ctx().clone();
                        flag.store(true, Ordering::SeqCst);
                        std::thread::spawn(move || {
                            crate::miracast::install_feature();
                            flag.store(false, Ordering::SeqCst);
                            ctx.request_repaint();
                        });
                        self.retry_cast_after_install = true;
                    }
                    ui.add_space(6.0);
                    if ui.add(egui::Button::new(RichText::new(t("Prefiero instalarlo yo desde Configuración", "I prefer to install it from Settings")).size(13.0).color(link())).frame(false)).clicked() {
                        crate::miracast::open_optional_features();
                    }
                    if ui.add(egui::Button::new(RichText::new(t("Ya lo he instalado", "I have installed it")).size(13.0).color(link())).frame(false)).clicked() {
                        retry = true;
                    }
                }
                if self.retry_cast_after_install && !installing {
                    self.retry_cast_after_install = false;
                    retry = true;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            crate::miracast::CastStatus::WifiOff => {
                ui.label(RichText::new(t("Enciende el Wi-Fi del PC", "Turn on the PC's Wi-Fi")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(t("«Enviar pantalla» llega al PC por su Wi-Fi, aunque tengas internet por cable. No hace falta conectarlo a ninguna red: solo que esté encendido.", "Screen cast reaches the PC through its Wi-Fi, even if your internet comes through a cable. It does not need to join a network: it only has to be on.")).color(muted()));
                ui.add_space(14.0);
                if primary_button(ui, t("Abrir ajustes de Wi-Fi", "Open Wi-Fi settings"), None).clicked() {
                    crate::miracast::open_wifi_settings();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(spinner()));
                    ui.label(RichText::new(t("En cuanto lo enciendas, seguimos solos.", "As soon as you turn it on, we carry on.")).size(12.0).color(muted()));
                });
                // Vuelve a mirar cada pocos segundos.
                if self.cast_retry_at.is_none_or(|at| at.elapsed() > Duration::from_secs(3)) {
                    self.cast_retry_at = Some(Instant::now());
                    retry = true;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            crate::miracast::CastStatus::NoWifi => {
                ui.label(RichText::new(t("Este PC no tiene Wi-Fi", "This PC has no Wi-Fi")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(t("«Enviar pantalla» necesita una tarjeta Wi-Fi en el PC, y este no tiene. Puedes duplicar el móvil con «Sin cable» o «Con cable», o con la app Reflex Mirror.", "Screen cast needs a Wi-Fi card in the PC, and this one has none. You can mirror the phone with Wireless or With cable, or with the Reflex Mirror app.")).color(muted()));
            }
            crate::miracast::CastStatus::Failed(e) => {
                ui.label(RichText::new(t("No se puede recibir ahora", "Cannot receive right now")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(e).color(err_col()));
                ui.add_space(14.0);
                if primary_button(ui, t("Reintentar", "Try again"), None).clicked() {
                    retry = true;
                }
            }
            _ => {
                let name = match &status {
                    crate::miracast::CastStatus::Listening(n) => n.clone(),
                    _ => crate::miracast::friendly_name(),
                };
                ui.label(RichText::new(t("Envía la pantalla desde el móvil", "Cast the screen from your phone")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(t("Sin cables ni ajustes de desarrollador. Verás y oirás el móvil, pero no podrás manejarlo desde el PC.", "No cables or developer settings. You will see and hear the phone, but cannot control it from the PC.")).color(muted()));
                ui.add_space(16.0);
                numbered(ui, 1, t("Conecta el móvil a la misma Wi-Fi que este PC. El Wi-Fi del PC tiene que estar encendido, aunque uses cable.", "Connect the phone to the same Wi-Fi as this PC. The PC's Wi-Fi must be on, even if you use a cable."));
                numbered(ui, 2, t("Desliza para abrir los ajustes rápidos y pulsa «Enviar pantalla» (o «Smart View», «Duplicar pantalla», «Transmitir»).", "Swipe down for quick settings and tap “Screen cast” (or “Smart View”, “Screen mirroring”, “Cast”)."));
                numbered(ui, 3, &format!("{} «{name}».", t("Elige", "Pick")));
                ui.add_space(12.0);
                card(raised(), Some(line())).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(spinner()));
                        ui.vertical(|ui| {
                            let msg = if matches!(status, crate::miracast::CastStatus::Starting) { t("Preparando…", "Getting ready…") } else { t("Esperando a tu móvil…", "Waiting for your phone…") };
                            ui.label(RichText::new(msg).strong().color(ink()));
                            ui.label(RichText::new(format!("{} {name}", t("Este PC aparece como", "This PC shows up as"))).size(12.0).color(muted()));
                        });
                    });
                });
                ui.add_space(12.0);
                card(ice_soft(), None).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(t("¿Tu móvil no tiene «Enviar pantalla»? Algunos, como los Pixel, no lo traen: usa la pestaña «App Reflex Mirror».", "Your phone has no screen cast? Some, like Pixel, do not: use the “Reflex Mirror app” tab.")).size(12.0).color(accent()));
                });
            }
        }
        if retry {
            if let Some(c) = self.cast.take() {
                c.stop();
            }
            self.start_cast(ui.ctx());
        }
    }

    /// «Desde el móvil» con la app Reflex: QR y código para que el móvil encuentre el PC.
    fn app_cast_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(r) = &self.app_rx else { return };
        let state = r.state();
        let code = r.code.clone();
        let pc = r.name.clone();
        let qr_text = r.qr_text();
        if let crate::companion::State::Failed(e) = &state {
            ui.label(RichText::new(t("No se puede recibir ahora", "Cannot receive right now")).size(24.0).strong().color(ink()));
            ui.add_space(8.0);
            ui.label(RichText::new(e).color(err_col()));
            ui.add_space(14.0);
            if primary_button(ui, t("Reintentar", "Try again"), None).clicked() {
                if let Some(r) = self.app_rx.take() {
                    r.stop();
                }
                self.start_cast(ctx);
            }
            return;
        }
        ui.label(RichText::new(t("Envía la pantalla con la app", "Cast with the app")).size(24.0).strong().color(ink()));
        ui.add_space(8.0);
        ui.label(RichText::new(t("Imagen y sonido, con cualquier Android 8 o superior en la misma red. Para controlar el móvil desde el PC, usa «Con cable» o «Sin cable».", "Picture and sound, with any Android 8 or newer on the same network. To control the phone from the PC, use “With cable” or “Wireless”.")).color(muted()));
        ui.add_space(14.0);

        // El QR se rehace si cambia (por ejemplo, otra IP).
        if let Some(text) = &qr_text
            && self.app_qr.as_ref().is_none_or(|(t, _)| t != text)
            && let Some(img) = crate::companion::qr_image(text)
        {
            self.app_qr = Some((text.clone(), ctx.load_texture("qr_app", img, egui::TextureOptions::NEAREST)));
        }
        card(raised(), Some(line())).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                match &self.app_qr {
                    Some((_, tex)) => {
                        ui.add(egui::Image::from_texture((tex.id(), tex.size_vec2())).fit_to_exact_size(vec2(132.0, 132.0)).corner_radius(CornerRadius::same(8)));
                    }
                    None => {
                        ui.add_sized(vec2(132.0, 132.0), egui::Spinner::new().size(24.0).color(spinner()));
                    }
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(t("CÓDIGO", "CODE")).size(11.0).strong().color(muted()));
                    ui.label(RichText::new(&code).size(38.0).strong().monospace().color(ink()));
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("{} {pc}", t("Este PC aparece como", "This PC shows up as"))).size(12.0).color(muted()));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(spinner()));
                        let msg = if matches!(state, crate::companion::State::Starting) { t("Preparando…", "Getting ready…") } else { t("Esperando a tu móvil…", "Waiting for your phone…") };
                        ui.label(RichText::new(msg).size(12.0).strong().color(ink()));
                    });
                });
            });
        });
        ui.add_space(14.0);
        numbered(ui, 1, t("Instala la app Reflex Mirror en el móvil (abajo tienes el enlace).", "Install the Reflex Mirror app on the phone (link below)."));
        numbered(ui, 2, t("Ábrela y elige este PC en la lista, o escanea el QR, o escribe el código.", "Open it and pick this PC from the list, scan the QR, or type the code."));
        numbered(ui, 3, t("Acepta en el móvil el aviso para empezar a grabar la pantalla.", "Accept the screen capture prompt on the phone."));
        ui.add_space(10.0);
        card(ice_soft(), None).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("¿No tienes la app?", "Don't have the app?")).size(12.0).color(accent()));
                if ui.add(egui::Button::new(RichText::new(t("Descárgala de GitHub", "Get it from GitHub")).size(12.0).strong().color(link()).underline()).frame(false)).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(APP_DOWNLOAD_URL));
                }
            });
        });

        // Un móvil que no trae el código pide permiso.
        if let crate::companion::State::Asking(phone) = &state {
            let mut answer = None;
            let frame = egui::Frame::new().fill(raised()).stroke(Stroke::new(1.0, line())).corner_radius(CornerRadius::same(18)).inner_margin(Margin::same(20));
            egui::Modal::new(egui::Id::unique("aceptar_app")).frame(frame).backdrop_color(modal_scrim()).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(RichText::new(format!("{} «{phone}» {}", t("¿Dejar que", "Let"), t("envíe su pantalla?", "send its screen?"))).size(16.0).strong().color(ink()));
                ui.add_space(6.0);
                ui.label(RichText::new(t("Solo acepta si es tu móvil. No te lo volverá a preguntar.", "Only accept if it is your phone. You won't be asked again.")).size(13.0).color(muted()));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, t("Aceptar", "Accept"), None).clicked() {
                        answer = Some(true);
                    }
                    if ui.add(egui::Button::new(RichText::new(t("Rechazar", "Reject")).color(link())).frame(false)).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let (Some(a), Some(r)) = (answer, &self.app_rx) {
                r.answer(a);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(400));
    }

    fn iphone_view(&mut self, ui: &mut egui::Ui) {
        self.header(ui, Some("iPhone / iPad"));
        ui.add_space(16.0);
        let state = self.airplay.as_ref().map(Receiver::state).unwrap_or(iphone::State::Starting);
        let mut retry = false;
        match &state {
            iphone::State::Failed(e) => {
                ui.label(RichText::new(t("No se puede recibir ahora", "Cannot receive right now")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(e).color(err_col()));
                ui.add_space(14.0);
                if primary_button(ui, t("Reintentar", "Try again"), None).clicked() {
                    retry = true;
                }
            }
            _ => {
                let name = self.airplay.as_ref().map_or_else(|| "Reflex Mirror".to_string(), |r| r.name.clone());
                ui.label(RichText::new(t("Duplica tu iPhone o iPad", "Mirror your iPhone or iPad")).size(24.0).strong().color(ink()));
                ui.add_space(8.0);
                ui.label(
                    RichText::new(t(
                        "Por AirPlay, sin instalar nada. Verás y oirás el iPhone en el PC, pero Apple no deja manejarlo desde fuera.",
                        "Over AirPlay, nothing to install. You will see and hear the iPhone on the PC, but Apple does not allow controlling it from outside.",
                    ))
                    .color(muted()),
                );
                ui.add_space(16.0);
                numbered(ui, 1, t("Conecta el iPhone a la misma Wi-Fi que este PC.", "Connect the iPhone to the same Wi-Fi as this PC."));
                numbered(ui, 2, t("Abre el Centro de control: desliza desde la esquina superior derecha.", "Open Control Center: swipe down from the top-right corner."));
                numbered(ui, 3, &format!("{} «{name}».", t("Pulsa «Duplicar pantalla» y elige", "Tap “Screen Mirroring” and pick")));
                ui.add_space(12.0);
                card(raised(), Some(line())).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(spinner()));
                        ui.vertical(|ui| {
                            let msg = if matches!(state, iphone::State::Starting) { t("Preparando…", "Getting ready…") } else { t("Esperando a tu iPhone…", "Waiting for your iPhone…") };
                            ui.label(RichText::new(msg).strong().color(ink()));
                            ui.label(RichText::new(format!("{} {name}", t("Este PC aparece como", "This PC shows up as"))).size(12.0).color(muted()));
                        });
                    });
                });
                ui.add_space(12.0);
                card(ice_soft(), None).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(t(
                            "Si «Reflex Mirror» no aparece, revisa que Windows le dejó usar la red (redes privadas) y que la Wi-Fi no aísla a los dispositivos.",
                            "If “Reflex Mirror” does not show up, check that Windows allowed it on the network (private networks) and that the Wi-Fi does not isolate devices.",
                        ))
                        .size(12.0)
                        .color(accent()),
                    );
                });
            }
        }
        if retry {
            if let Some(r) = self.airplay.take() {
                r.stop();
            }
            self.start_airplay(ui.ctx());
        }
    }

    /// Ventana de solo ver para «Enviar pantalla» y el iPhone: el móvil y la columna de controles.
    fn cast_mirror_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Miracast e iPhone guardan el fotograma igual; el iPhone además quiere saber cuál
        // se ha pintado, para no convertir los que no llegarían a verse.
        let (image, dark) = if self.ios_live {
            let Some(shared) = self.airplay.as_ref().map(|r| r.shared.clone()) else { return };
            (take_new_frame(&shared.frame, &mut self.cast_seq, Some(&shared.shown_seq)), shared.screen_dark.load(Ordering::Relaxed))
        } else if self.app_live {
            let Some(shared) = self.app_rx.as_ref().map(|r| r.shared.clone()) else { return };
            (take_new_frame(&shared.frame, &mut self.cast_seq, Some(&shared.shown_seq)), shared.screen_dark.load(Ordering::Relaxed))
        } else {
            let Some(shared) = self.cast.as_ref().map(|c| c.shared.clone()) else { return };
            (take_new_frame(&shared.frame, &mut self.cast_seq, None), shared.screen_dark.load(Ordering::Relaxed))
        };
        if let Some(img) = image {
            let img = egui::ImageData::from(img);
            match &mut self.cast_texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.cast_texture = Some(ctx.load_texture("enviar_pantalla", img, egui::TextureOptions::LINEAR)),
            }
        }
        let area = ui.max_rect();
        if !self.fullscreen {
            self.mirror_pos = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        }
        let (vw, vh) = self.cast_texture.as_ref().map(|t| (t.size()[0] as u32, t.size()[1] as u32)).unwrap_or((0, 0));
        let aspect = if vh > 0 { vw as f32 / vh as f32 } else { self.expected_aspect };
        self.mirror_aspect = aspect;
        if vh > 0 && (vw, vh) != self.sized_for && !self.fullscreen {
            self.sized_for = (vw, vh);
            if (aspect - self.expected_aspect).abs() > 0.01 {
                crate::window::resize(ctx, mirror_window_size(self.mirror_height, aspect));
                self.expected_aspect = aspect;
            }
            if self.ios_live {
                save_aspect("iphone", aspect);
            }
        }
        if self.fullscreen {
            ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        }
        let tools_h = area.height().min(TOOLS_MAX_H);
        let tools = egui::Rect::from_min_size(pos2(area.max.x - TOOLS_W, area.center().y - tools_h / 2.0), vec2(TOOLS_W, tools_h));
        let region = egui::Rect::from_min_max(area.min, pos2(tools.min.x - GAP, area.max.y));
        let inner_max = region.shrink(BEZEL);
        let scale = (inner_max.width() / aspect).min(inner_max.height());
        let screen_size = vec2(scale * aspect, scale);
        let screen_center = if self.fullscreen { inner_max.center() } else { pos2(inner_max.max.x - screen_size.x / 2.0, inner_max.center().y) };
        let screen = egui::Rect::from_center_size(screen_center, screen_size);
        let phone = screen.expand(BEZEL);
        let corner = egui::Rect::from_min_max(phone.max - vec2(30.0, 30.0), phone.max);
        let radius = (phone.width().min(phone.height()) * 0.09).clamp(14.0, 40.0);
        self.shape.push((phone, radius));
        ui.painter().rect_filled(phone, CornerRadius::same(radius as u8), bezel());
        ui.painter().rect_stroke(phone, CornerRadius::same(radius as u8), Stroke::new(1.0, bezel_line()), egui::StrokeKind::Inside);
        // Se puede arrastrar por toda la ventana: no hay nada que tocar en la pantalla.
        let drag = ui.interact(phone, ui.scope_id().with("mover_envio"), Sense::click_and_drag());
        if drag.drag_started() && !self.fullscreen && !corner.contains(drag.interact_pointer_pos().unwrap_or_default()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            self.toggle_fullscreen(ctx);
        }
        let app_control = self.app_live && self.app_rx.as_ref().is_some_and(|r| r.control.load(Ordering::Relaxed));
        if app_control && self.cast_texture.is_some() {
            let touch = ui.interact(screen, ui.scope_id().with("toque_app"), Sense::click_and_drag());
            let norm = |p: egui::Pos2| ((p.x - screen.min.x) / screen.width(), (p.y - screen.min.y) / screen.height());
            if let Some(r) = &self.app_rx {
                let pos = touch.interact_pointer_pos().or_else(|| ctx.input(|i| i.pointer.latest_pos()));
                let down = touch.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
                if let Some(p) = pos {
                    let (x, y) = norm(p);
                    if down && !self.app_touching {
                        r.touch(crate::companion::Touch::Down, x, y);
                        self.app_touching = true;
                    } else if down && touch.dragged() {
                        r.touch(crate::companion::Touch::Move, x, y);
                    } else if !down && self.app_touching {
                        r.touch(crate::companion::Touch::Up, x, y);
                        self.app_touching = false;
                    }
                }
                if touch.secondary_clicked() {
                    r.key(crate::companion::Key::Back);
                }
                if touch.middle_clicked() {
                    r.key(crate::companion::Key::Home);
                }
            }
        }
        let inner_radius = CornerRadius::same((radius - BEZEL).max(4.0) as u8);
        match &self.cast_texture {
            Some(tex) => {
                egui::Image::from_texture((tex.id(), tex.size_vec2())).corner_radius(inner_radius).paint_at(ui, screen);
                if dark {
                    ui.painter().rect_filled(screen, inner_radius, screen_off());
                    let logo = (screen.width() * 0.22).clamp(48.0, 96.0);
                    let c = screen.center();
                    egui::Image::new(egui::include_image!("../../assets/icon-128.png")).paint_at(ui, egui::Rect::from_center_size(c - vec2(0.0, 20.0), vec2(logo, logo)));
                    ui.painter().text(c + vec2(0.0, logo / 2.0 + 4.0), egui::Align2::CENTER_TOP, t("Pantalla apagada", "Screen off"), egui::FontId::proportional(15.0), on_bezel());
                }
            }
            None => {
                ui.painter().rect_filled(screen, inner_radius, Color32::BLACK);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(screen).layout(egui::Layout::top_down(egui::Align::Center)));
                child.add_space(screen.height() / 2.0 - 40.0);
                child.add(egui::Spinner::new().size(32.0).color(ice()));
                child.add_space(10.0);
                child.label(RichText::new(t("Esperando la imagen…", "Waiting for the picture…")).color(on_bezel_soft()));
            }
        }
        let mut start_resize = false;
        if !self.fullscreen {
            let handle = ui.interact(corner, ui.scope_id().with("esquina_envio"), Sense::drag());
            let k = ctx.animate_bool_with_time(handle.id, handle.hovered() || handle.dragged(), 0.12);
            if k > 0.0 {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                let c = phone.max - vec2(radius * 0.32, radius * 0.32);
                let col = ice().gamma_multiply(k);
                ui.painter().line_segment([c + vec2(-14.0, 0.0), c + vec2(0.0, -14.0)], Stroke::new(2.0, col));
                ui.painter().line_segment([c + vec2(-7.0, 0.0), c + vec2(0.0, -7.0)], Stroke::new(2.0, col));
            }
            start_resize = handle.drag_started();
        }
        let toggle_fs = ctx.input(|i| i.key_pressed(egui::Key::F11) || (self.fullscreen && i.key_pressed(egui::Key::Escape)));
        if let Some((last, since)) = self.native_resize {
            if (area.size() - last).length() > 0.5 {
                self.native_resize = Some((area.size(), Instant::now()));
            } else if since.elapsed() > Duration::from_millis(400) {
                self.native_resize = None;
                crate::window::set_aspect_lock(None);
                let phone_w = area.width() - GAP - TOOLS_W;
                self.mirror_height = if aspect <= 1.0 { area.height() } else { (phone_w / 1.28).max(480.0) };
                save_mirror_height(self.mirror_height);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.mirror_tools(ui, ctx, tools);
        if start_resize {
            self.begin_native_resize(ctx);
        }
        if toggle_fs {
            self.toggle_fullscreen(ctx);
        }
    }

    fn settings_view(&mut self, ui: &mut egui::Ui) {
        let title = match self.settings_page {
            SettingsPage::Root => t("Ajustes", "Settings"),
            SettingsPage::Android => "Android",
            SettingsPage::Iphone => t("iPhone y iPad", "iPhone and iPad"),
            SettingsPage::About => t("Acerca de Reflex Mirror", "About Reflex Mirror"),
        };
        self.header(ui, Some(title));
        ui.add_space(12.0);
        if self.settings_page == SettingsPage::Root {
            ui.set_width(ui.available_width() - 8.0);
            self.settings_root(ui);
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            match self.settings_page {
                SettingsPage::Root => {}
                SettingsPage::Android => self.settings_android(ui),
                SettingsPage::Iphone => {
                    section(ui, t("CALIDAD", "QUALITY"));
                    ui.label(
                        RichText::new(t(
                            "Siempre la máxima que se ve con fluidez: el iPhone envía su pantalla a 2160 píxeles de alto.",
                            "Always the highest that plays smoothly: the iPhone sends its screen 2160 pixels tall.",
                        ))
                        .size(13.0)
                        .color(ink()),
                    );
                    ui.add_space(16.0);
                    card(ice_soft(), None).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(t(
                                "Abre «iPhone / iPad» en el inicio y, en el iPhone, «Duplicar pantalla». Se ve y se oye, pero Apple no deja controlarlo desde el PC.",
                                "Open “iPhone / iPad” on the home screen and, on the iPhone, “Screen Mirroring”. You see and hear it, but Apple does not allow controlling it from a PC.",
                            ))
                            .size(13.0)
                            .color(accent()),
                        );
                    });
                }
                SettingsPage::About => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(8.0);
                        ui.add(egui::Image::new(egui::include_image!("../../assets/icon-128.png")).fit_to_exact_size(vec2(72.0, 72.0)));
                        ui.add_space(8.0);
                        ui.label(RichText::new("Reflex Mirror").size(22.0).strong().color(ink()));
                        ui.label(RichText::new(format!("{} {} · {} anxo0", t("Versión", "Version"), env!("CARGO_PKG_VERSION"), t("por", "by"))).size(12.0).color(muted()));
                        if let Some(r) = self.updater.stage().release() {
                            ui.label(RichText::new(format!("{} {} {}", t("Hay una versión nueva:", "A new version is out:"), r.version, t("(mira en Inicio)", "(see Home)"))).size(12.0).color(link()));
                        }
                        ui.add_space(12.0);
                        ui.label(RichText::new(t("Libre, open source y sin límite de tiempo. Licencia GPL-3.0: puedes usarlo, estudiarlo, cambiarlo y compartirlo.", "Free, open source, no time limits. GPL-3.0 license: you can use, study, change and share it.")).size(13.0).color(muted()));
                        ui.add_space(8.0);
                        ui.hyperlink_to(t("Código en GitHub", "Source code on GitHub"), "https://github.com/anxo0/reflex");
                    });
                }
            }
        });
    }

    /// Lo que cuenta el pie mientras se actualiza sola.
    fn update_note(&self) -> Option<String> {
        use crate::update::Stage;
        match self.updater.stage() {
            Stage::Downloading { version, progress } => Some(format!("{} {version} · {:.0} %", t("Actualizando a la", "Updating to"), progress * 100.0)),
            Stage::Restarting => Some(t("Reflex Mirror se volverá a abrir solo", "Reflex Mirror will open again by itself").to_string()),
            _ => None,
        }
    }

    /// Aviso de versión nueva en Inicio: actualizar, ver novedades o dejarlo para luego.
    fn update_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use crate::update::Stage;
        let stage = self.updater.stage();
        // Cuando se actualiza sola lo cuenta el pie: aquí movería los botones de sitio.
        if stage == Stage::Idle || self.update_note().is_some() || matches!(&stage, Stage::Available(r) if r.installs_silently()) {
            return;
        }
        card(raised(), Some(line())).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon_tile(ui, icon!("bell"), accent(), ice_soft());
                ui.vertical(|ui| {
                    let (title, sub) = match &stage {
                        Stage::Available(r) => (
                            format!("{} {}", t("Nueva versión:", "New version:"), r.version),
                            format!("{} {}", t("Tienes la", "You have"), env!("CARGO_PKG_VERSION")),
                        ),
                        Stage::Failed { error, .. } => (t("No se pudo actualizar", "Could not update").to_string(), error.clone()),
                        Stage::Idle | Stage::Downloading { .. } | Stage::Restarting => unreachable!(),
                    };
                    ui.label(RichText::new(title).strong().color(ink()));
                    ui.add(egui::Label::new(RichText::new(sub).size(12.0).color(muted())).wrap());
                });
            });
            if let Some(r) = stage.release() {
                ui.add_space(12.0);
                let label = if !r.can_install() {
                    t("Descargar", "Download")
                } else if matches!(stage, Stage::Failed { .. }) {
                    t("Reintentar", "Try again")
                } else {
                    t("Actualizar", "Update")
                };
                if primary_button(ui, label, None).clicked() {
                    if r.can_install() {
                        self.updater.install(ctx);
                    } else {
                        ctx.open_url(egui::OpenUrl::new_tab(&r.page));
                    }
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new(t("Ver novedades", "What's new")).size(12.0).color(link())).frame(false)).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&r.page));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new(t("Ahora no", "Not now")).size(12.0).color(muted())).frame(false)).clicked() {
                            self.updater.dismiss();
                        }
                    });
                });
            }
        });
        ui.add_space(10.0);
    }

    fn settings_root(&mut self, ui: &mut egui::Ui) {
        let quality = match self.opts.max_size {
            1280 => t("Fluida", "Smooth"),
            1920 => t("Alta", "High"),
            _ => t("Máxima", "Maximum"),
        };
        section(ui, t("TRANSMISIÓN", "MIRRORING"));
        let android_value = format!("{quality} · {} fps", self.opts.max_fps);
        let mut go = None;
        list_group(ui, |ui| {
            if nav_row(ui, icon!("smartphone"), "Android", &android_value).clicked() {
                go = Some(SettingsPage::Android);
            }
            list_divider(ui);
            if nav_row(ui, icon!("tablet"), t("iPhone y iPad", "iPhone and iPad"), t("Máxima", "Maximum")).clicked() {
                go = Some(SettingsPage::Iphone);
            }
        });
        ui.add_space(16.0);
        section(ui, t("APARIENCIA", "APPEARANCE"));
        let themes = [(t("Sistema", "System"), ThemePref::System), (t("Claro", "Light"), ThemePref::Light), (t("Oscuro", "Dark"), ThemePref::Dark), (t("Grafito", "Graphite"), ThemePref::Graphite)];
        if let Some(v) = segmented(ui, &themes, &self.theme) {
            self.theme = v;
            save_theme_pref(v);
        }
        ui.add_space(16.0);
        section(ui, t("IDIOMA", "LANGUAGE"));
        let langs = [(t("Automático", "Automatic"), Lang::Auto), ("Español", Lang::Es), ("English", Lang::En)];
        if let Some(v) = segmented(ui, &langs, &self.lang) {
            self.lang = v;
            i18n::set(v);
        }
        // Información, abajo del todo (como un pie). bottom_up: primero lo de más abajo.
        let mut log = false;
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            list_group(ui, |ui| {
            if nav_row(ui, icon!("file-text"), t("Registro", "Log"), "").on_hover_text(t("Abre la carpeta con el archivo del registro, por si algo falla", "Opens the folder with the log file, in case something fails")).clicked() {
                log = true;
            }
            list_divider(ui);
            if nav_row(ui, icon!("info"), t("Acerca de Reflex Mirror", "About Reflex Mirror"), env!("CARGO_PKG_VERSION")).clicked() {
                go = Some(SettingsPage::About);
            }
            });
            ui.add_space(4.0);
            section(ui, t("INFORMACIÓN", "INFORMATION"));
        });
        if log {
            logs::reveal();
        }
        if let Some(p) = go {
            self.settings_page = p;
        }
    }

    fn settings_android(&mut self, ui: &mut egui::Ui) {
        section(ui, t("CALIDAD", "QUALITY"));
        let quality = [(t("Fluida", "Smooth"), 1280u16), (t("Alta", "High"), 1920), (t("Máxima", "Maximum"), 0)];
        if let Some(size) = segmented(ui, &quality, &self.opts.max_size) {
            self.opts.max_size = size;
            self.opts.bit_rate_mbps = match size {
                1280 => 4,
                1920 => 8,
                _ => 16,
            };
        }
        ui.add_space(8.0);
        ui.label(RichText::new(t("Fotogramas por segundo", "Frames per second")).size(12.0).color(muted()));
        let fps = [("30", 30u32), ("60", 60), ("90", 90), ("120", 120)];
        if let Some(v) = segmented(ui, &fps, &self.opts.max_fps) {
            self.opts.max_fps = v;
        }
        if self.opts.max_fps > 60 || self.opts.max_size == 0 {
            ui.label(RichText::new(t("Por Wi-Fi puede ir a tirones. Recomendado: Alta y 60.", "May stutter over Wi-Fi. Recommended: High and 60.")).size(11.0).color(muted()));
        }
        ui.add_space(16.0);
        section(ui, t("AL CONECTAR", "WHEN CONNECTING"));
        card(raised(), Some(line())).inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            toggle_row(ui, &mut self.opts.audio, t("Sonido del móvil en el PC", "Phone sound on the PC"), Some(t("Deja de sonar en el móvil. Android 11 o superior", "Stops playing on the phone. Android 11 or newer")));
            if self.opts.audio {
                row_divider(ui);
                toggle_row(ui, &mut self.opts.audio_dup, t("Oír también en el móvil", "Also play on the phone"), Some(t("Android 13 o superior", "Android 13 or newer")));
            }
            row_divider(ui);
            toggle_row(ui, &mut self.opts.screen_off, t("Apagar la pantalla del móvil", "Turn off the phone's screen"), Some(t("Ahorra batería: la sigues viendo en el PC", "Saves battery: you still see it on the PC")));
            row_divider(ui);
            toggle_row(ui, &mut self.opts.stay_awake, t("Que el móvil no se bloquee", "Keep the phone from locking"), Some(t("Evita que se corte mientras duplicas", "Avoids cutting out while mirroring")));
            row_divider(ui);
            toggle_row(ui, &mut self.opts.show_touches, t("Mostrar los toques en el móvil", "Show touches on the phone"), None);
        });
    }

    /// Columna de controles flotante, separada del móvil. Se puede esconder.
    fn mirror_tools(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, rect: egui::Rect) {
        // Con «Enviar pantalla» y el iPhone solo se ve: no hay botones para manejar el móvil.
        let android = self.session.is_some();
        let ios = !android && self.ios_live;
        let app = !android && !ios && self.app_live;
        let app_control = app && self.app_rx.as_ref().is_some_and(|r| r.control.load(Ordering::Relaxed));
        let fg = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("pistas")));
        let hint: std::cell::Cell<Option<(egui::Rect, &'static str)>> = std::cell::Cell::new(None);

        if self.tools_hidden {
            let tab = egui::Rect::from_min_size(pos2(rect.min.x, rect.center().y - 28.0), vec2(28.0, 56.0));
            let resp = ui.interact(tab, ui.scope_id().with("mostrar_controles"), Sense::click());
            let fill = if resp.hovered() { bezel_line() } else { bezel() };
            self.shape.push((tab, 14.0));
            ui.painter().rect_filled(tab, CornerRadius::same(14), fill);
            ui.painter().rect_stroke(tab, CornerRadius::same(14), Stroke::new(1.0, bezel_line()), egui::StrokeKind::Inside);
            egui::Image::new(icon!("chevron-left")).tint(on_bezel()).paint_at(ui, egui::Rect::from_center_size(tab.center(), vec2(16.0, 16.0)));
            if resp.hovered() {
                hint.set(Some((tab, t("Mostrar controles", "Show controls"))));
            }
            if resp.clicked() {
                self.tools_hidden = false;
            }
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Center)));
            let column = egui::Frame::new()
                .fill(bezel())
                .stroke(Stroke::new(1.0, bezel_line()))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::symmetric(4, 8))
                .show(&mut child, |ui| {
                    ui.set_width(rect.width() - 10.0);
                    ui.set_max_height(rect.height() - 18.0);
                    let tool = |ui: &mut egui::Ui, img: egui::ImageSource<'static>, tint: Color32, tip: &'static str| -> bool {
                        let r = icon_button_raw(ui, img, tint);
                        if r.hovered() {
                            hint.set(Some((r.rect, tip)));
                        }
                        r.clicked()
                    };
                    egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            // Asa para mover la ventana (no tiene barra de título).
                            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 28.0), Sense::click_and_drag());
                            egui::Image::new(icon!("grip")).tint(on_bezel_soft()).paint_at(ui, egui::Rect::from_center_size(r.center(), vec2(18.0, 18.0)));
                            if resp.drag_started() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                            }
                            if resp.hovered() {
                                hint.set(Some((r, t("Arrastra para mover", "Drag to move"))));
                            }
                            if tool(ui, icon!("chevron-right"), on_bezel_soft(), t("Esconder controles", "Hide controls")) {
                                self.tools_hidden = true;
                            }
                            if android {
                                divider(ui);
                                if tool(ui, icon!("back"), on_bezel(), t("Atrás (clic derecho)", "Back (right click)")) {
                                    self.press(keycode::BACK);
                                }
                                if tool(ui, icon!("home"), on_bezel(), t("Inicio (clic central)", "Home (middle click)")) {
                                    self.press(keycode::HOME);
                                }
                                if tool(ui, icon!("recents"), on_bezel(), t("Apps recientes", "Recent apps")) {
                                    self.press(keycode::APP_SWITCH);
                                }
                                divider(ui);
                                if tool(ui, icon!("volume-up"), on_bezel(), t("Subir volumen", "Volume up")) {
                                    self.press(keycode::VOLUME_UP);
                                }
                                if tool(ui, icon!("volume-down"), on_bezel(), t("Bajar volumen", "Volume down")) {
                                    self.press(keycode::VOLUME_DOWN);
                                }
                                if tool(ui, icon!("rotate"), on_bezel(), t("Girar", "Rotate")) {
                                    self.send(ControlMsg::RotateDevice);
                                }
                                let (img, tip) = if self.device_screen_off {
                                    (icon!("sun"), t("Encender pantalla del móvil", "Turn on the phone's screen"))
                                } else {
                                    (icon!("moon"), t("Apagar pantalla del móvil (sigue duplicando)", "Turn off the phone's screen (keeps mirroring)"))
                                };
                                if tool(ui, img, on_bezel(), tip) {
                                    self.device_screen_off = !self.device_screen_off;
                                    self.send(ControlMsg::SetDisplayPower(!self.device_screen_off));
                                }
                                if tool(ui, icon!("bell"), on_bezel(), t("Notificaciones", "Notifications")) {
                                    self.send(ControlMsg::ExpandNotifications);
                                }
                                if tool(ui, icon!("power"), on_bezel(), t("Bloquear o desbloquear el móvil", "Lock or wake the phone")) {
                                    self.press(keycode::POWER);
                                }
                            }
                            if app_control {
                                use crate::companion::Key;
                                divider(ui);
                                let mut key = None;
                                if tool(ui, icon!("back"), on_bezel(), t("Atrás (clic derecho)", "Back (right click)")) {
                                    key = Some(Key::Back);
                                }
                                if tool(ui, icon!("home"), on_bezel(), t("Inicio (clic central)", "Home (middle click)")) {
                                    key = Some(Key::Home);
                                }
                                if tool(ui, icon!("recents"), on_bezel(), t("Apps recientes", "Recent apps")) {
                                    key = Some(Key::Recents);
                                }
                                if tool(ui, icon!("bell"), on_bezel(), t("Notificaciones", "Notifications")) {
                                    key = Some(Key::Notifications);
                                }
                                if tool(ui, icon!("power"), on_bezel(), t("Bloquear el móvil", "Lock the phone")) {
                                    key = Some(Key::Lock);
                                }
                                if let (Some(k), Some(r)) = (key, &self.app_rx) {
                                    r.key(k);
                                }
                            }
                            if android || ios || app {
                                divider(ui);
                                if tool(ui, icon!("camera"), on_bezel(), t("Hacer captura", "Take a screenshot")) {
                                    self.screenshot();
                                }
                                let (img, tip) = if self.is_recording() { (icon!("stop"), t("Parar grabación", "Stop recording")) } else { (icon!("record"), t("Grabar la pantalla", "Record the screen")) };
                                if tool(ui, img, REC, tip) {
                                    self.toggle_recording();
                                }
                            }
                            divider(ui);
                            if tool(ui, icon!("maximize"), on_bezel(), t("Pantalla completa (F11)", "Full screen (F11)")) {
                                self.toggle_fullscreen(ctx);
                            }
                            divider(ui);
                            if tool(ui, icon!("minus"), on_bezel(), t("Minimizar", "Minimize")) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            }
                            if tool(ui, icon!("close"), on_bezel(), t("Desconectar", "Disconnect")) {
                                if android {
                                    self.stop_session(ctx);
                                } else if ios {
                                    self.stop_airplay(ctx);
                                } else if app {
                                    self.disconnect_app(ctx);
                                } else {
                                    self.stop_cast(ctx);
                                }
                            }
                            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 28.0), Sense::click_and_drag());
                            egui::Image::new(icon!("resize")).tint(on_bezel_soft()).paint_at(ui, egui::Rect::from_center_size(r.center(), vec2(16.0, 16.0)));
                            // Cambio de tamaño propio: crece en diagonal y mantiene la forma del móvil.
                            if resp.drag_started() {
                                self.begin_native_resize(ctx);
                            }
                            if resp.hovered() {
                                hint.set(Some((r, t("Arrastra para cambiar el tamaño", "Drag to resize"))));
                            }
                        });
                    });
                });
            self.shape.push((column.response.rect, 16.0));
        }

        // La pista sale a la izquierda: a la derecha no cabe dentro de la ventana.
        if let Some((r, tip)) = hint.get() {
            let galley = fg.layout_no_wrap(tip.to_string(), egui::FontId::proportional(12.5), on_bezel());
            let size = galley.size() + vec2(20.0, 12.0);
            let bg = egui::Rect::from_min_size(pos2(rect.min.x - 8.0 - size.x, r.center().y - size.y / 2.0), size);
            self.shape.push((bg, 8.0));
            fg.rect_filled(bg, CornerRadius::same(8), hint_bg());
            fg.rect_stroke(bg, CornerRadius::same(8), Stroke::new(1.0, bezel_line()), egui::StrokeKind::Inside);
            fg.galley(bg.min + vec2(10.0, 6.0), galley, on_bezel());
        }
    }

    /// Redimensionado nativo de Windows (fluido, sin parpadeo); window.rs mantiene la forma del móvil.
    fn begin_native_resize(&mut self, ctx: &egui::Context) {
        if self.fullscreen {
            return;
        }
        let ppp = ctx.pixels_per_point();
        crate::window::set_aspect_lock(Some(crate::window::AspectLock {
            aspect: self.mirror_aspect,
            bezel: BEZEL * ppp,
            extra_w: (GAP + TOOLS_W) * ppp,
            min_h: TOOLS_MIN_H.min(480.0) * ppp,
            max_h: max_phone_height(ctx) * ppp,
        }));
        let size = ctx.input(|i| i.viewport().inner_rect).map(|r| r.size()).unwrap_or_default();
        self.native_resize = Some((size, Instant::now()));
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::viewport::ResizeDirection::SouthEast));
    }

    /// La ventana es el propio móvil; los controles flotan a su derecha.
    fn mirror_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(session) = &self.session else { return };

        let image = {
            let f = session.shared.frame.lock().unwrap();
            match (&f.image, f.seq != self.last_seq) {
                (Some(img), true) => {
                    self.last_seq = f.seq;
                    Some(egui::ImageData::from(img.clone()))
                }
                _ => None,
            }
        };
        if let Some(img) = image {
            match &mut self.texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("espejo", img, egui::TextureOptions::LINEAR)),
            }
        }

        let area = ui.max_rect();
        if !self.fullscreen {
            self.mirror_pos = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        }
        let status = session.status();
        let video_size = *session.shared.video_size.lock().unwrap();
        let (vw, vh) = match (video_size, &self.texture) {
            ((w, _), _) if w > 0 => video_size,
            (_, Some(t)) => (t.size()[0] as u32, t.size()[1] as u32),
            _ => (0, 0),
        };
        // Sin imagen todavía: se dibuja con la forma prevista para que no haya saltos.
        let aspect = if vh > 0 { vw as f32 / vh as f32 } else { self.expected_aspect };
        self.mirror_aspect = aspect;

        // Ajusta la ventana a la forma del móvil o la tablet, en vertical u horizontal.
        // Solo se redimensiona si la forma real no es la prevista (otro móvil o lo has girado).
        if video_size.0 > 0 && video_size != self.sized_for && !self.fullscreen {
            self.sized_for = video_size;
            if (aspect - self.expected_aspect).abs() > 0.01 {
                crate::window::resize(ctx, mirror_window_size(self.mirror_height, aspect));
                self.expected_aspect = aspect;
            }
            save_aspect(&session.serial, aspect);
        }

        if self.fullscreen {
            ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        }

        // Zona del móvil (a la izquierda) y de la columna (a la derecha).
        let tools_h = area.height().min(TOOLS_MAX_H);
        let tools = egui::Rect::from_min_size(pos2(area.max.x - TOOLS_W, area.center().y - tools_h / 2.0), vec2(TOOLS_W, tools_h));
        let region = egui::Rect::from_min_max(area.min, pos2(tools.min.x - GAP, area.max.y));
        let inner_max = region.shrink(BEZEL);
        let scale = (inner_max.width() / aspect).min(inner_max.height());
        let screen_size = vec2(scale * aspect, scale);
        let screen_center = if self.fullscreen { inner_max.center() } else { pos2(inner_max.max.x - screen_size.x / 2.0, inner_max.center().y) };
        let screen = egui::Rect::from_center_size(screen_center, screen_size);
        let phone = screen.expand(BEZEL);
        // Esquina inferior derecha del móvil: se arrastra para cambiar el tamaño.
        let corner = egui::Rect::from_min_max(phone.max - vec2(30.0, 30.0), phone.max);

        let radius = (phone.width().min(phone.height()) * 0.09).clamp(14.0, 40.0);
        self.shape.push((phone, radius));
        ui.painter().rect_filled(phone, CornerRadius::same(radius as u8), bezel());
        ui.painter().rect_stroke(phone, CornerRadius::same(radius as u8), Stroke::new(1.0, bezel_line()), egui::StrokeKind::Inside);
        // El marco del móvil también sirve para arrastrar la ventana.
        let bezel = ui.interact(phone, ui.scope_id().with("marco"), Sense::click_and_drag());
        if bezel.drag_started() && !self.fullscreen && !screen.contains(bezel.interact_pointer_pos().unwrap_or_default()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        let inner_radius = CornerRadius::same((radius - BEZEL).max(4.0) as u8);
        let Some(tex) = &self.texture else {
            ui.painter().rect_filled(screen, inner_radius, Color32::BLACK);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(screen).layout(egui::Layout::top_down(egui::Align::Center)));
            child.add_space(screen.height() / 2.0 - 40.0);
            child.add(egui::Spinner::new().size(32.0).color(ice()));
            child.add_space(10.0);
            let msg = match status {
                Status::Starting(m) => m,
                _ => t("Esperando la imagen…", "Waiting for the picture…").into(),
            };
            child.label(RichText::new(msg).color(on_bezel_soft()));
            self.mirror_tools(ui, ctx, tools);
            return;
        };
        egui::Image::from_texture((tex.id(), tex.size_vec2())).corner_radius(inner_radius).paint_at(ui, screen);
        if session.shared.screen_dark.load(std::sync::atomic::Ordering::Relaxed) {
            ui.painter().rect_filled(screen, inner_radius, screen_off());
            let logo = (screen.width() * 0.22).clamp(48.0, 96.0);
            let c = screen.center();
            egui::Image::new(egui::include_image!("../../assets/icon-128.png")).paint_at(ui, egui::Rect::from_center_size(c - vec2(0.0, 20.0), vec2(logo, logo)));
            ui.painter().text(c + vec2(0.0, logo / 2.0 + 4.0), egui::Align2::CENTER_TOP, t("Pantalla apagada", "Screen off"), egui::FontId::proportional(15.0), on_bezel());
            ui.painter().text(c + vec2(0.0, logo / 2.0 + 26.0), egui::Align2::CENTER_TOP, t("Toca para encenderla", "Click to wake it"), egui::FontId::proportional(12.0), on_bezel_soft());
        }
        let resp = ui.interact(screen, ui.scope_id().with("pantalla"), Sense::click_and_drag());
        let mut save_size = false;
        let mut start_resize = false;
        if !self.fullscreen {
            let handle = ui.interact(corner, ui.scope_id().with("esquina"), Sense::drag());
            let k = ctx.animate_bool_with_time(handle.id, handle.hovered() || handle.dragged(), 0.12);
            if k > 0.0 {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                // Dos trazos en la esquina, como un asa de tamaño.
                let c = phone.max - vec2(radius * 0.32, radius * 0.32);
                let col = ice().gamma_multiply(k);
                ui.painter().line_segment([c + vec2(-14.0, 0.0), c + vec2(0.0, -14.0)], Stroke::new(2.0, col));
                ui.painter().line_segment([c + vec2(-7.0, 0.0), c + vec2(0.0, -7.0)], Stroke::new(2.0, col));
            }
            start_resize = handle.drag_started();
        }
        // Cuando el tamaño deja de cambiar tras el redimensionado, se guarda.
        if let Some((last, since)) = self.native_resize {
            if (area.size() - last).length() > 0.5 {
                self.native_resize = Some((area.size(), Instant::now()));
            } else if since.elapsed() > Duration::from_millis(400) {
                self.native_resize = None;
                crate::window::set_aspect_lock(None);
                let phone_w = area.width() - GAP - TOOLS_W;
                self.mirror_height = if aspect <= 1.0 { area.height() } else { (phone_w / 1.28).max(480.0) };
                save_size = true;
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        let to_device = |p: egui::Pos2| -> (i32, i32) {
            let x = ((p.x - screen.min.x) / screen.width()).clamp(0.0, 1.0) * vw as f32;
            let y = ((p.y - screen.min.y) / screen.height()).clamp(0.0, 1.0) * vh as f32;
            (x as i32, y as i32)
        };
        let touch = |action: u8, p: egui::Pos2| {
            let (x, y) = to_device(p);
            ControlMsg::Touch { action, pointer: POINTER_ID_GENERIC_FINGER, x, y, w: vw as u16, h: vh as u16, pressure: if action == ACTION_UP { 0.0 } else { 1.0 } }
        };

        let mut out: Vec<ControlMsg> = Vec::new();
        let mut toggle_fs = false;
        let mut zoom = 0.0_f32;
        let hover = resp.hovered();
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let inside = screen.contains(pos) && !corner.contains(pos);
                    match (button, pressed) {
                        (egui::PointerButton::Primary, true) if inside => {
                            self.touching = true;
                            self.mirror_focus = true;
                            out.push(touch(ACTION_DOWN, pos));
                        }
                        (egui::PointerButton::Primary, true) if !tools.contains(pos) => self.mirror_focus = false,
                        (egui::PointerButton::Primary, false) if self.touching => {
                            self.touching = false;
                            out.push(touch(ACTION_UP, pos));
                        }
                        (egui::PointerButton::Secondary, true) if inside => {
                            out.push(ControlMsg::BackOrScreenOn { action: ACTION_DOWN });
                            out.push(ControlMsg::BackOrScreenOn { action: ACTION_UP });
                        }
                        (egui::PointerButton::Middle, true) if inside => out.extend(ControlMsg::key_press(keycode::HOME, 0)),
                        _ => {}
                    }
                }
                egui::Event::PointerMoved(pos) if self.touching => out.push(touch(ACTION_MOVE, pos)),
                egui::Event::PointerGone if self.touching => {
                    self.touching = false;
                    if let Some(p) = ctx.input(|i| i.pointer.latest_pos()) {
                        out.push(touch(ACTION_UP, p));
                    }
                }
                egui::Event::MouseWheel { delta, modifiers, .. } if modifiers.ctrl => zoom += delta.y.signum(),
                egui::Event::MouseWheel { unit, delta, .. } if hover => {
                    let per = match unit {
                        egui::MouseWheelUnit::Point => 1.0 / 50.0,
                        egui::MouseWheelUnit::Line => 1.0,
                        egui::MouseWheelUnit::Page => 10.0,
                    };
                    if let Some(p) = ctx.input(|i| i.pointer.hover_pos()) {
                        let (x, y) = to_device(p);
                        out.push(ControlMsg::Scroll { x, y, w: vw as u16, h: vh as u16, hscroll: delta.x * per, vscroll: delta.y * per });
                    }
                }
                egui::Event::Key { key: egui::Key::F11, pressed: true, .. } => toggle_fs = true,
                egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } if self.fullscreen => toggle_fs = true,
                egui::Event::Text(t) if self.mirror_focus => out.push(ControlMsg::Text(t)),
                egui::Event::Paste(t) if self.mirror_focus => {
                    self.clipboard_seq += 1;
                    out.push(ControlMsg::SetClipboard { sequence: self.clipboard_seq, paste: true, text: t });
                }
                egui::Event::Copy if self.mirror_focus => out.push(ControlMsg::GetClipboard { copy_key: 1 }),
                egui::Event::Cut if self.mirror_focus => out.push(ControlMsg::GetClipboard { copy_key: 2 }),
                egui::Event::Key { key, pressed, repeat, modifiers, .. } if self.mirror_focus => {
                    if let Some((code, meta)) = map_key(key, modifiers) {
                        let action = if pressed { ACTION_DOWN } else { ACTION_UP };
                        out.push(ControlMsg::Key { action, keycode: code, repeat: repeat as u32, meta });
                    }
                }
                _ => {}
            }
        }
        for m in out {
            session.send(m);
        }
        // Ctrl + rueda: agranda o encoge el móvil.
        if zoom != 0.0 && !self.fullscreen
            && let Some(inner) = ctx.input(|i| i.viewport().inner_rect)
        {
            let factor = if zoom > 0.0 { 1.08 } else { 1.0 / 1.08 };
            let tools = GAP + TOOLS_W;
            let phone = vec2(inner.width() - tools, inner.height()) * factor;
            if phone.y >= 320.0 && phone.y <= max_phone_height(ctx) {
                crate::window::resize(ctx, vec2(phone.x + tools, phone.y));
                self.mirror_height = if aspect <= 1.0 { phone.y } else { (phone.x / 1.28).max(480.0) };
                save_mirror_height(self.mirror_height);
            }
        }

        if self.is_recording() {
            let p = pos2(screen.min.x + 14.0, screen.max.y - 20.0);
            ui.painter().rect_filled(egui::Rect::from_min_size(p - vec2(6.0, 11.0), vec2(92.0, 22.0)), CornerRadius::same(11), Color32::from_black_alpha(170));
            ui.painter().circle_filled(p + vec2(5.0, 0.0), 4.5, REC);
            ui.painter().text(p + vec2(15.0, 0.0), egui::Align2::LEFT_CENTER, t("Grabando", "Recording"), egui::FontId::proportional(12.0), on_bezel());
        }

        self.mirror_tools(ui, ctx, tools);
        if toggle_fs {
            self.toggle_fullscreen(ctx);
        }
        if start_resize {
            self.begin_native_resize(ctx);
        }
        if save_size {
            save_mirror_height(self.mirror_height);
        }
    }
}

// ---------------------------------------------------------------- móviles guardados

/// Un móvil con el que ya has duplicado. Se recuerda para volver a conectarlo con un clic.
#[derive(Clone, PartialEq)]
struct SavedPhone {
    model: String,
    /// IP del móvil si se conectó por Wi-Fi (vacía si fue por cable).
    ip: String,
}

/// Una línea por móvil: modelo, tabulador e IP.
/// Donde se descarga la app Reflex para Android.
const APP_DOWNLOAD_URL: &str = "https://github.com/anxo0/reflex/releases/latest";

const SEP: char = '\u{9}';
const NL: char = '\u{a}';

/// Devuelve el fotograma si es nuevo (y apunta en `shown` que se va a pintar).
fn take_new_frame(
    frame: &Mutex<crate::android::session::FrameSlot>,
    seq: &mut u64,
    shown: Option<&std::sync::atomic::AtomicU64>,
) -> Option<Arc<egui::ColorImage>> {
    let f = frame.lock().unwrap();
    if f.seq == *seq {
        return None;
    }
    *seq = f.seq;
    if let Some(shown) = shown {
        shown.store(f.seq, Ordering::Relaxed);
    }
    f.image.clone()
}

fn saved_phones_path() -> std::path::PathBuf {
    paths::data_dir().join("moviles.txt")
}

fn load_saved_phones() -> Vec<SavedPhone> {
    std::fs::read_to_string(saved_phones_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (model, ip) = l.split_once(SEP).unwrap_or((l, ""));
            (!model.trim().is_empty()).then(|| SavedPhone { model: model.trim().to_string(), ip: ip.trim().to_string() })
        })
        .collect()
}

fn store_saved_phones(list: &[SavedPhone]) {
    let text: String = list.iter().map(|p| format!("{}{SEP}{}{NL}", p.model, p.ip)).collect();
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(saved_phones_path(), text);
}

/// IP de un serial inalámbrico («192.168.1.40:41555»); vacía si no lo es.
fn serial_ip(serial: &str) -> String {
    match serial.rsplit_once(':') {
        Some((ip, port)) if port.chars().all(|c| c.is_ascii_digit()) && ip.contains('.') => ip.to_string(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------- piezas

fn mirror_size_path() -> std::path::PathBuf {
    paths::data_dir().join("tamano_movil.txt")
}

/// Preferencias de la ventana de duplicado: `alto=…` y `aspecto.<serial>=…`, una por línea.
fn read_mirror_prefs() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(mirror_size_path()).unwrap_or_default();
    text.lines()
        .filter_map(|l| match l.split_once('=') {
            Some((k, v)) => Some((k.trim().to_string(), v.trim().to_string())),
            // Formato antiguo: solo el alto.
            None if !l.trim().is_empty() => Some(("alto".to_string(), l.trim().to_string())),
            None => None,
        })
        .collect()
}

fn write_mirror_pref(key: &str, value: String) {
    let mut prefs = read_mirror_prefs();
    match prefs.iter_mut().find(|(k, _)| k == key) {
        Some(p) => p.1 = value,
        None => prefs.push((key.to_string(), value)),
    }
    let text: String = prefs.iter().map(|(k, v)| format!("{k}={v}
")).collect();
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(mirror_size_path(), text);
}

fn read_mirror_pref(key: &str) -> Option<f32> {
    read_mirror_prefs().into_iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse().ok())
}

fn load_mirror_height() -> f32 {
    read_mirror_pref("alto").filter(|h| (320.0..4000.0).contains(h)).unwrap_or(WINDOW.y)
}

fn save_mirror_height(h: f32) {
    write_mirror_pref("alto", format!("{h:.0}"));
}

fn load_aspect(serial: &str) -> Option<f32> {
    read_mirror_pref(&format!("aspecto.{serial}")).filter(|a| (0.2..5.0).contains(a))
}

fn save_aspect(serial: &str, aspect: f32) {
    write_mirror_pref(&format!("aspecto.{serial}"), format!("{aspect:.4}"));
}

/// Alto máximo del móvil: lo que cabe en la pantalla, con un margen.
fn max_phone_height(ctx: &egui::Context) -> f32 {
    ctx.input(|i| i.viewport().monitor_size).map(|m| (m.y - 60.0).max(480.0)).unwrap_or(1000.0)
}

/// Tamaño de la ventana de duplicado: el móvil con su marco más la columna de controles.
fn mirror_window_size(height: f32, aspect: f32) -> Vec2 {
    let phone = if aspect <= 1.0 {
        vec2((height - 2.0 * BEZEL) * aspect + 2.0 * BEZEL, height)
    } else {
        let w = height * 1.28;
        vec2(w, (w - 2.0 * BEZEL) / aspect + 2.0 * BEZEL)
    };
    vec2(phone.x + GAP + TOOLS_W, phone.y.max(TOOLS_MIN_H))
}

fn apply_theme(ctx: &egui::Context, look: u8) {
    LOOK.store(look, Ordering::Relaxed);
    let dark = look > 0;
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = surface();
    v.window_fill = raised();
    v.window_stroke = Stroke::new(1.0, line());
    v.override_text_color = Some(ink());
    v.hyperlink_color = link();
    v.selection.bg_fill = brand_bright();
    v.selection.stroke = Stroke::new(1.0, on_brand());
    v.extreme_bg_color = raised();
    v.faint_bg_color = ice_soft();
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(10);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.inactive.weak_bg_fill = raised();
    v.widgets.hovered.weak_bg_fill = ice_soft();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, pick(0xA9BFFF, 0x3A477A, 0x666A74));
    v.widgets.active.weak_bg_fill = ice_soft();
    // Los mismos colores para los dos temas de egui: si eframe cambia de tema por su cuenta
    // (sigue al sistema), se siguen viendo los que eligió el usuario.
    ctx.set_visuals_of(egui::Theme::Light, v.clone());
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 8.0);
    });
}

/// Tema elegido en Ajustes. Se guarda en `tema.txt`.
#[derive(PartialEq, Clone, Copy)]
enum ThemePref {
    System,
    Light,
    Dark,
    Graphite,
}

fn load_theme_pref() -> ThemePref {
    match std::fs::read_to_string(paths::data_dir().join("tema.txt")).unwrap_or_default().trim() {
        "claro" => ThemePref::Light,
        "oscuro" => ThemePref::Dark,
        "grafito" => ThemePref::Graphite,
        _ => ThemePref::System,
    }
}

fn save_theme_pref(p: ThemePref) {
    let v = match p {
        ThemePref::System => "sistema",
        ThemePref::Light => "claro",
        ThemePref::Dark => "oscuro",
        ThemePref::Graphite => "grafito",
    };
    let _ = std::fs::create_dir_all(paths::data_dir());
    let _ = std::fs::write(paths::data_dir().join("tema.txt"), v);
}

#[derive(PartialEq, Clone, Copy)]
enum SettingsPage {
    Root,
    Android,
    Iphone,
    About,
}

/// Fila de una lista de ajustes: icono, nombre, valor actual y flecha.
fn nav_row(ui: &mut egui::Ui, src: egui::ImageSource<'static>, title: &str, value: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    if k > 0.0 {
        // Radio concéntrico con la tarjeta: 18 de la tarjeta menos 6 de margen.
        ui.painter().rect_filled(rect, CornerRadius::same(12), ice_soft().gamma_multiply(k));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let cy = rect.center().y;
    egui::Image::new(src).tint(if resp.hovered() { accent() } else { muted() }).paint_at(ui, egui::Rect::from_center_size(pos2(rect.left() + 20.0, cy), vec2(20.0, 20.0)));
    ui.painter().text(pos2(rect.left() + 44.0, cy), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(14.5), ink());
    egui::Image::new(icon!("chevron-right")).tint(muted()).paint_at(ui, egui::Rect::from_center_size(pos2(rect.right() - 16.0, cy), vec2(16.0, 16.0)));
    if !value.is_empty() {
        ui.painter().text(pos2(rect.right() - 30.0, cy), egui::Align2::RIGHT_CENTER, value, egui::FontId::proportional(13.0), muted());
    }
    resp
}

/// Grupo de filas con fondo de tarjeta.
fn list_group(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    card(raised(), Some(line())).inner_margin(Margin::same(6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

/// Separador entre filas de una lista: empieza donde el texto, no bajo el icono.
fn list_divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline((r.left() + 44.0)..=(r.right() - 12.0), r.center().y, Stroke::new(1.0, line()));
}

fn card(fill: Color32, stroke: Option<Color32>) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke.map(|c| Stroke::new(1.0, c)).unwrap_or(Stroke::NONE))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(16))
}

fn icon_button(ui: &mut egui::Ui, src: egui::ImageSource<'static>, tint: Color32, tip: &str) -> egui::Response {
    icon_button_raw(ui, src, tint).on_hover_text(tip)
}

/// Botón de icono con fondo suave al pasar el ratón y al pulsar.
fn icon_button_raw(ui: &mut egui::Ui, src: egui::ImageSource<'static>, tint: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    let dark = tint.r() > 0x90 && tint.g() > 0x90;
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    if hover > 0.0 {
        // Sobre fondos oscuros o azules, un velo blanco: se adapta al color de debajo.
        let fill = match (dark, resp.is_pointer_button_down_on()) {
            (true, false) => Color32::from_white_alpha(26),
            (true, true) => Color32::from_white_alpha(44),
            (false, false) => ice_soft(),
            (false, true) => pick(0xDCE6FF, 0x2A3560, 0x4F535B),
        };
        ui.painter().rect_filled(rect.shrink(2.0), CornerRadius::same(10), fill.gamma_multiply(hover));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let icon_tint = if !dark && resp.hovered() { accent() } else { tint };
    egui::Image::new(src).tint(icon_tint).paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(20.0, 20.0)));
    resp
}

fn icon_tile(ui: &mut egui::Ui, src: egui::ImageSource<'static>, tint: Color32, bg: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    egui::Image::new(src).tint(tint).paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(22.0, 22.0)));
}

fn option_card(ui: &mut egui::Ui, src: egui::ImageSource<'static>, title: &str, subtitle: &str) -> egui::Response {
    let r = card(raised(), Some(line()))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon_tile(ui, src, accent(), ice_soft());
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong().color(ink()));
                    ui.label(RichText::new(subtitle).size(12.0).color(muted()));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Image::new(icon!("chevron-right")).tint(muted()).fit_to_exact_size(vec2(18.0, 18.0)));
                });
            });
        })
        .response
        .interact(Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(r.rect, CornerRadius::same(18), Stroke::new(1.5, ice()), egui::StrokeKind::Inside);
    }
    r
}

fn primary_button(ui: &mut egui::Ui, label: &str, icon: Option<egui::ImageSource<'static>>) -> egui::Response {
    let text = RichText::new(label).strong().size(15.0).color(on_brand());
    let b = match icon {
        Some(src) => egui::Button::image_and_text(egui::Image::new(src).tint(on_brand()).fit_to_exact_size(vec2(16.0, 16.0)), text),
        None => egui::Button::new(text),
    };
    let r = ui.add(b.fill(brand()).corner_radius(CornerRadius::same(12)).min_size(vec2(ui.available_width(), 50.0)));
    hover_overlay(ui, &r, 12, Color32::from_white_alpha(28));
    r
}

/// Aclara u oscurece un botón con color propio al pasar el ratón (egui no lo hace si tiene relleno fijo).
fn hover_overlay(ui: &egui::Ui, r: &egui::Response, radius: u8, color: Color32) {
    let k = ui.ctx().animate_bool_with_time(r.id.with("hover"), r.hovered(), 0.12);
    if k > 0.0 {
        ui.painter().rect_filled(r.rect, CornerRadius::same(radius), color.gamma_multiply(k));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

fn steps(ui: &mut egui::Ui, current: usize, total: usize) {
    let w = (ui.available_width() - 6.0 * (total as f32 - 1.0)) / total as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for i in 1..=total {
            let (rect, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(2), if i <= current { brand() } else { line() });
        }
    });
}

fn numbered(ui: &mut egui::Ui, n: usize, text: &str) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 12.0, ice_soft());
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(12.0), accent());
        ui.add(egui::Label::new(RichText::new(text).color(ink())).wrap());
    });
    ui.add_space(6.0);
}

fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(28.0, 9.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, bezel_line()));
}

/// Botones segmentados del mismo ancho; devuelve la opción pulsada.
fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, options: &[(&str, T)], current: &T) -> Option<T> {
    let mut picked = None;
    let gap = 6.0;
    let w = (ui.available_width() - gap * (options.len() as f32 - 1.0)) / options.len() as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (label, value) in options {
            let selected = value == current;
            let b = egui::Button::new(RichText::new(*label).color(if selected { on_brand() } else { ink() }))
                .fill(if selected { brand() } else { raised() })
                .stroke(Stroke::new(1.0, if selected { brand() } else { line() }))
                .corner_radius(CornerRadius::same(10))
                .min_size(vec2(w, 38.0));
            let r = ui.add(b);
            if !selected {
                hover_overlay(ui, &r, 10, hover_tint(22));
            }
            if r.clicked() {
                picked = Some(*value);
            }
        }
    });
    picked
}

/// Interruptor deslizante.
fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(42.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = if *on { brand_bright() } else { line() };
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    let x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), k);
    ui.painter().circle_filled(pos2(x, rect.center().y), 9.0, on_brand());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn toggle_row(ui: &mut egui::Ui, value: &mut bool, label: &str, help: Option<&str>) {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        ui.vertical(|ui| {
            ui.add_space(if help.is_some() { 6.0 } else { 14.0 });
            ui.label(RichText::new(label).color(ink()));
            if let Some(h) = help {
                ui.label(RichText::new(h).size(11.0).color(muted()));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            toggle(ui, value);
        });
    });
}

fn row_divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, line()));
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(11.0).strong().color(muted()));
    ui.add_space(4.0);
}

fn map_key(key: egui::Key, m: egui::Modifiers) -> Option<(u32, u32)> {
    use egui::Key as K;
    let meta = if m.ctrl { META_CTRL_ON } else { 0 } | if m.shift { crate::android::protocol::META_SHIFT_ON } else { 0 };
    let code = match key {
        K::Enter => keycode::ENTER,
        K::Backspace => keycode::DEL,
        K::Delete => keycode::FORWARD_DEL,
        K::Tab => keycode::TAB,
        K::Escape => keycode::BACK,
        K::ArrowUp => keycode::DPAD_UP,
        K::ArrowDown => keycode::DPAD_DOWN,
        K::ArrowLeft => keycode::DPAD_LEFT,
        K::ArrowRight => keycode::DPAD_RIGHT,
        K::Home => keycode::MOVE_HOME,
        K::End => keycode::MOVE_END,
        K::PageUp => keycode::PAGE_UP,
        K::PageDown => keycode::PAGE_DOWN,
        _ if m.ctrl => {
            let name = key.name();
            let c = name.chars().next()?;
            if name.len() != 1 || !c.is_ascii_alphabetic() || matches!(c, 'C' | 'V' | 'X') {
                return None;
            }
            keycode::A + (c as u32 - 'A' as u32)
        }
        _ => return None,
    };
    Some((code, meta))
}

impl eframe::App for ReflexApp {
    /// Se intentó abrir otro Reflex: en vez de eso, se muestra este. Va aquí y no en `ui`
    /// porque eframe no llama a `ui` con la ventana minimizada.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if crate::instance::take_show_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shape.clear();

        let look = match self.theme {
            ThemePref::System => (ctx.system_theme() == Some(egui::Theme::Dark)) as u8,
            ThemePref::Light => 0,
            ThemePref::Dark => 1,
            ThemePref::Graphite => 2,
        };
        if self.look_applied != Some(look) {
            self.look_applied = Some(look);
            apply_theme(&ctx, look);
        }

        if self.adb.is_none() && self.setup.lock().unwrap().done {
            self.refresh_adb(&ctx);
        }

        let mut ended = None;
        if let Some(s) = &self.session {
            for n in s.shared.notices.lock().unwrap().drain(..) {
                self.notice = Some((n, Instant::now()));
            }
            if let Some(text) = s.shared.clipboard_from_device.lock().unwrap().take() {
                ctx.copy_text(text);
            }
            if let Status::Ended(reason) = s.status() {
                ended = Some(reason);
            }
        }
        if let Some(reason) = ended {
            self.stop_session(&ctx);
            if let Some(r) = reason {
                self.toast(format!("{}: {r}", t("Se cortó la conexión", "Connection lost")));
            }
        }

        // «Enviar pantalla»: al conectarse el móvil la ventana pasa a ser el móvil, y vuelve al soltarlo.
        let cast_connected = self.cast.as_ref().is_some_and(|c| matches!(c.status(), crate::miracast::CastStatus::Connected(_)));
        if cast_connected && !self.cast_live && self.session.is_none() {
            self.enter_cast_window(&ctx);
        } else if self.cast_live && !cast_connected {
            self.leave_cast_window(&ctx);
        }
        if self.cast.is_some() && !self.cast_live && !self.app_live && self.screen != Screen::Cast {
            if let Some(c) = self.cast.take() {
                c.stop();
            }
        }

        // App Reflex para Android: igual, y además puede controlarse.
        if let Some(r) = &self.app_rx {
            for n in r.shared.notices.lock().unwrap().drain(..) {
                self.notice = Some((n, Instant::now()));
            }
        }
        let app_connected = self.app_rx.as_ref().is_some_and(|r| matches!(r.state(), crate::companion::State::Connected(_)));
        if app_connected && !self.app_live && self.session.is_none() && !self.cast_live && !self.ios_live {
            self.enter_app_window(&ctx);
        } else if self.app_live && !app_connected {
            self.leave_app_window(&ctx);
        }
        if !self.app_live && !self.cast_live && self.screen != Screen::Cast && let Some(r) = self.app_rx.take() {
            r.stop();
        }

        // iPhone: igual que «Enviar pantalla». Mientras duplica, la ventana es el iPhone.
        if let Some(r) = &self.airplay {
            for n in r.shared.notices.lock().unwrap().drain(..) {
                self.notice = Some((n, Instant::now()));
            }
        }
        let ios_mirroring = matches!(self.airplay.as_ref().map(Receiver::state), Some(iphone::State::Mirroring(_)));
        if ios_mirroring && !self.ios_live && self.session.is_none() && !self.cast_live {
            self.enter_ios_window(&ctx);
        } else if self.ios_live && !ios_mirroring {
            self.leave_ios_window(&ctx);
        }
        if !self.ios_live && self.screen != Screen::Iphone && let Some(r) = self.airplay.take() {
            r.stop();
        }

        // Se actualiza sola, pero solo en Inicio y sin nada en marcha: nunca corta un móvil ni
        // un emparejamiento a medias.
        let idle = self.screen == Screen::Home
            && self.session.is_none()
            && !(self.cast_live || self.ios_live || self.app_live)
            && !self.task_busy.load(Ordering::SeqCst)
            && self.components_ready();
        self.updater.set_idle(idle);
        match self.updater.stage() {
            crate::update::Stage::Available(r) if idle && r.installs_silently() => self.updater.install(&ctx),
            // El instalador o la versión nueva ya están en marcha: se cierra para dejarles paso.
            crate::update::Stage::Restarting => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }

        let title = match self.active_shared() {
            Some(s) => {
                let n = s.device_name.lock().unwrap().clone();
                if n.is_empty() { "Reflex Mirror".to_string() } else { format!("{n} - Reflex Mirror") }
            }
            None => "Reflex Mirror".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        if self.session.is_some() {
            egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(Color32::TRANSPARENT)).show(ui, |ui| self.mirror_view(ui, &ctx));
        } else if self.cast_live || self.ios_live || self.app_live {
            egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(Color32::TRANSPARENT)).show(ui, |ui| self.cast_mirror_view(ui, &ctx));
        } else {
            let notice = self.notice.clone().filter(|(_, at)| at.elapsed() < Duration::from_secs(6));
            // Ventana sin marco de Windows: esquinas redondeadas y barra propia.
            let frame = egui::Frame::new()
                .fill(surface())
                .stroke(Stroke::new(1.0, line()))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin { left: 20, right: 12, top: 6, bottom: 16 });
            egui::CentralPanel::no_frame().frame(frame).show(ui, |ui| {
                let full = ui.max_rect();
                if !self.components_ready() {
                    self.setup_view(ui);
                } else {
                    match self.screen {
                        Screen::Home => self.home_view(ui, &ctx),
                        Screen::Wifi => self.wifi_view(ui, &ctx),
                        Screen::Usb => self.usb_view(ui, &ctx),
                        Screen::Cast => self.cast_view(ui, &ctx),
                        Screen::Iphone => self.iphone_view(ui),
                        Screen::Settings => self.settings_view(ui),
                    }
                }
                if let Some((msg, _)) = notice {
                    let toast = egui::Rect::from_min_max(pos2(full.min.x, full.max.y - 64.0), pos2(full.max.x - 8.0, full.max.y));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(toast));
                    egui::Frame::new().fill(hint_bg()).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 10)).show(&mut child, |ui| {
                        ui.set_width(toast.width() - 28.0);
                        ui.add(egui::Label::new(RichText::new(msg).size(12.0).color(on_bezel())).wrap());
                    });
                }
                // Asa para cambiar el tamaño de la ventana.
                let grip = egui::Rect::from_min_size(pos2(full.max.x - 6.0, full.max.y + 2.0), vec2(14.0, 14.0));
                let resp = ui.interact(grip, ui.scope_id().with("redimensionar"), Sense::drag());
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
                if resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::viewport::ResizeDirection::SouthEast));
                }
            });
        }

        // Al duplicar, fuera del móvil y la columna no hay ventana: así no sale negro donde
        // Windows no respeta la transparencia. A pantalla completa y en los menús, entera.
        let mirroring = self.session.is_some() || self.cast_live || self.ios_live || self.app_live;
        if mirroring && !self.fullscreen && !self.shape.is_empty() {
            crate::window::set_shape(&ctx, Some(&self.shape));
        } else {
            crate::window::set_shape(&ctx, None);
        }

        if self.notice.as_ref().is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(7))
            || self.task_busy.load(Ordering::SeqCst)
            || matches!(*self.wifi.lock().unwrap(), WifiStage::Working(_))
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// Fondo transparente: al duplicar solo se ven el móvil y la columna de controles.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(r) = self.app_rx.take() {
            if self.app_live && let Some(p) = self.mirror_pos {
                write_mirror_pref("pos_x", format!("{:.0}", p.x));
                write_mirror_pref("pos_y", format!("{:.0}", p.y));
            }
            r.stop();
        }
        if let Some(r) = self.airplay.take() {
            if self.ios_live && let Some(p) = self.mirror_pos {
                write_mirror_pref("pos_x", format!("{:.0}", p.x));
                write_mirror_pref("pos_y", format!("{:.0}", p.y));
            }
            r.stop();
        }
        if let Some(c) = self.cast.take() {
            if self.cast_live && let Some(p) = self.mirror_pos {
                write_mirror_pref("pos_x", format!("{:.0}", p.x));
                write_mirror_pref("pos_y", format!("{:.0}", p.y));
            }
            c.stop();
        }
        if let Some(s) = self.session.take() {
            // Si cierras la app mientras duplicas, también se recuerda dónde estaba el móvil.
            if let Some(p) = self.mirror_pos {
                write_mirror_pref("pos_x", format!("{:.0}", p.x));
                write_mirror_pref("pos_y", format!("{:.0}", p.y));
            }
            s.stop();
        }
    }
}
