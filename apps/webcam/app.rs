//! La ventana de Reflex Webcam. Las medidas salen del diseño («Webcam PC 01» a «12» y «por cable 01» a «07»).

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, ColorImage, Context, CornerRadius, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, ViewportCommand, pos2, vec2};

use crate::adb::Adb;
use crate::back::Back;
use crate::cable::{self, Feed, Lens, Link, Phone, Ready, Status, Wake, Want};
use crate::camera::{Camera, CameraState};
use crate::config::{Config, Theme};
use crate::demo::Demo;
use crate::i18n::{self, Lang, t, tf};
use crate::output::Output;
use crate::picture::{Aim, Pose};
use crate::setup::{self, SetupState};
use crate::theme::{self, Face, Palette, hex};
use crate::ui::*;
use crate::update::{Stage, Updater};
use crate::web;
use crate::wifi::{self, Door, Radar, Visit};

pub const WINDOW: egui::Vec2 = vec2(1200.0, 760.0);
pub const WINDOW_MIN: egui::Vec2 = vec2(1100.0, 660.0);
const BAR: f32 = 44.0;

/// En las capturas de prueba nada se mueve.
pub fn still() -> bool {
    crate::demo::on()
}

pub struct WebcamApp {
    cfg: Config,
    feed: Arc<Feed>,
    out: Arc<Output>,
    wake: Wake,
    camera: Option<Camera>,
    phones: Arc<Mutex<Vec<Phone>>>,
    adb: Option<Adb>,
    radar: Option<Arc<Radar>>,
    door: Arc<Door>,
    /// Se ha avisado de que un móvil nuevo está esperando respuesta.
    rung: bool,
    /// En el inicio se ha elegido «Por cable».
    by_cable: bool,
    setup: Arc<Mutex<SetupState>>,
    link: Option<Link>,
    /// Desconectados a mano: no se vuelven a conectar solos hasta que se desenchufen.
    released: Vec<String>,
    /// El último que se ha desconectado a mano.
    left: Option<String>,
    /// La conexión en marcha ha empezado sola, no porque se haya pulsado.
    alone: bool,
    /// Se está cambiando de móvil: el de antes.
    from: Option<Phone>,
    page: Page,
    /// Por dónde va lo de activar o quitar la cámara. Sin nada, se ve la app.
    setting_up: Arc<Mutex<Option<Step>>>,
    /// Está preguntando si se quita la cámara.
    removing: bool,
    /// Última vez que se movió la imagen o se tocó el zoom con ella movida.
    aimed: Option<Instant>,
    preview: Option<(u64, TextureHandle)>,
    lost: Option<(u64, TextureHandle)>,
    /// El QR en pantalla y lo que lleva.
    qr: Option<(String, TextureHandle)>,
    /// Si Windows deja entrar a los móviles, y cuándo se ha mirado.
    allowed: (Option<bool>, Instant),
    demo: Option<Demo>,
    /// Nada en las pruebas ni al desinstalar.
    updater: Option<Updater>,
    /// Se ha pedido desinstalar: al quitar la cámara se va también del menú Inicio.
    uninstalling: bool,
    /// Esta ventana se ha abierto solo para eso.
    only_uninstall: bool,
}

/// Le pide a la ventana que se abra ahora, o a la que ya lo esté, que pregunte si se desinstala.
pub fn ask_to_uninstall() {
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    if let Err(e) = std::fs::write(uninstall_note(), "") {
        crate::logs::log(format!("No se pudo pedir la desinstalación: {e}"));
    }
}

fn uninstall_note() -> std::path::PathBuf {
    crate::paths::data_dir().join("desinstalar")
}

/// Lo que enseña la pantalla del QR.
pub struct WebDoor {
    /// Nada si este PC no tiene red.
    pub qr: Option<String>,
    pub entered: bool,
    pub allowed: Option<bool>,
}

pub fn no_app() -> &'static str {
    t("Móvil sin app", "Phone without the app")
}

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Main,
    Settings,
    Phones,
}

/// Activar o quitar la cámara («Webcam PC 11» y «20» a «29»). `true` si se está quitando.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Ask,
    /// El aviso de Windows está abierto.
    Permission(bool),
    Working(bool),
    Ready,
    Denied,
    /// Se ha dicho que no a cambiarla por la nueva: sigue la de antes.
    StillOld,
    Failed(bool, u32),
    /// Solo en Ubuntu: acaba al reiniciar el PC.
    Restart(bool),
    Removed,
    /// Se ha dicho que no al quitarla: todo sigue igual.
    Kept,
    OldWindows,
}

/// Lo que enseña la pantalla «en directo», venga de un móvil de verdad o de una prueba.
#[derive(Clone)]
pub struct Live {
    /// Ha entrado por la página, sin app.
    pub web: bool,
    pub name: String,
    pub wireless: bool,
    pub status: Status,
    pub battery: Option<u8>,
    pub want: Want,
    pub lenses: Vec<Lens>,
    pub zoom: f32,
    pub torch: bool,
    pub covered: bool,
    pub pose: Pose,
    pub seen: Option<SeenBy>,
    /// Otro móvil listo para usarse.
    pub other: Option<Phone>,
    /// Si se está cambiando de móvil, el nombre del de antes.
    pub from: Option<String>,
}

#[derive(Clone)]
pub struct SeenBy {
    pub by: Option<String>,
    pub minutes: u64,
    pub height: u32,
}

/// Lo que se ha pulsado en este fotograma.
enum Act {
    /// «Con la app» o «Por cable».
    Cable(bool),
    /// Contestar a un móvil nuevo.
    Answer(bool),
    /// Enseñar el QR para usar un móvil sin app, o volver.
    Web(bool),
    /// Donde Windows deja o no entrar a los programas.
    Firewall,
    Use(Phone),
    Leave,
    Cover(bool),
    Pose(Pose),
    Want(Want),
    Zoom(f32),
    /// Mover la imagen con zoom, en la posición de la cámara.
    Move(f32, f32),
    Center,
    Torch(bool),
    Page(Page),
    /// Volver al móvil de antes en mitad de un cambio.
    Back,
    Retry,
    /// Activar la cámara, o quitarla si es `true`.
    Setup(bool),
    AskRemove(bool),
    /// Poner la versión nueva, o abrir su página.
    Update,
    /// Seguir sin la cámara.
    Later,
    /// Cerrar la pantalla de activar.
    Done,
    /// No quitarla: de vuelta a los ajustes.
    Keep,
    CopyError(bool, u32),
    WindowsUpdate,
    Close,
}

impl WebcamApp {
    pub fn new(cc: &eframe::CreationContext<'_>, demo: Option<Demo>, only_uninstall: bool) -> Self {
        let ctx = cc.egui_ctx.clone();
        egui_extras::install_image_loaders(&ctx);
        theme::install_fonts(&ctx);
        frame(cc);
        crate::instance::set_context(&ctx);
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let cfg = demo.as_ref().map_or_else(Config::load, |d| d.config());
        let feed = Arc::new(Feed::default());
        let out = Output::start(feed.clone(), wake.clone());
        let mut app = Self {
            camera: demo.is_none().then(|| Camera::start(wake.clone())),
            cfg,
            feed,
            out,
            wake,
            phones: Arc::default(),
            adb: None,
            radar: None,
            door: Arc::default(),
            rung: false,
            by_cable: demo.as_ref().is_some_and(|d| d.by_cable()),
            setup: Arc::default(),
            link: None,
            released: Vec::new(),
            left: None,
            alone: demo.is_some(),
            from: None,
            page: Page::Main,
            setting_up: Arc::default(),
            removing: demo.as_ref().is_some_and(|d| d.removing()),
            aimed: None,
            preview: None,
            lost: None,
            qr: None,
            allowed: (None, Instant::now()),
            updater: (demo.is_none() && !only_uninstall).then(|| Updater::start(ctx.clone())),
            demo,
            uninstalling: false,
            only_uninstall,
        };
        if let Some(d) = &app.demo {
            *app.setting_up.lock().unwrap() = d.setting_up();
        } else {
            match Radar::start(app.wake.clone()) {
                Ok(radar) => app.radar = Some(radar),
                Err(e) => crate::logs::log(format!("No se puede buscar móviles por wifi: {e:#}")),
            }
            app.know();
            app.check_camera();
            app.read_uninstall();
        }
        app
    }

    fn read_uninstall(&mut self) {
        if std::fs::remove_file(uninstall_note()).is_ok() {
            (self.uninstalling, self.removing, self.page) = (true, true, Page::Settings);
        }
    }

    /// Se actualiza sola, pero nunca mientras hay un móvil conectado, alguien mira la cámara o se está activando o quitando. Con la
    /// cámara sin activar sí: puede que la versión nueva sea la que lo arregle.
    fn run_update(&self, ctx: &Context) {
        let Some(updater) = &self.updater else { return };
        let idle = self.link.is_none() && !self.removing && self.door.visit().is_none() && !matches!(*self.setting_up.lock().unwrap(), Some(Step::Permission(_) | Step::Working(_))) && self.out.seen.lock().unwrap().is_none();
        updater.set_idle(idle);
        match updater.stage() {
            Stage::Available(new) if idle && new.installs_silently() => updater.install(ctx),
            Stage::Restarting => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => {}
        }
    }

    /// Hay una versión nueva y hace falta que alguien haga algo.
    fn update_waits(&self) -> bool {
        self.updater.as_ref().is_some_and(|u| match u.stage() {
            Stage::Available(new) => !new.installs_silently(),
            Stage::Failed { .. } => true,
            _ => false,
        })
    }

    /// Al abrir: si la cámara no está, se ofrece activarla; si es de otra versión, se cambia.
    fn check_camera(&mut self) {
        use crate::install::{Installed, dll_name, installed};
        #[cfg(windows)]
        if (1..22000).contains(&crate::install::windows_build()) {
            *self.setting_up.lock().unwrap() = Some(Step::OldWindows);
            return;
        }
        if !setup::needs_adb() && !setup::needs_server() {
            self.watch(); // lo del cable solo se descarga si se elige
        }
        match installed() {
            Installed::No if self.cfg.declined.is_empty() && !self.only_uninstall => *self.setting_up.lock().unwrap() = Some(Step::Ask),
            // Recién actualizada puede no haber nadie delante: se ofrece, sin sacar el aviso de Windows.
            Installed::Old if self.cfg.declined != dll_name() && std::env::args().any(|a| a == crate::instance::AFTER_UPDATE) => *self.setting_up.lock().unwrap() = Some(Step::Ask),
            Installed::Old if self.cfg.declined != dll_name() && !self.only_uninstall => self.set_up(false),
            _ => {}
        }
    }

    /// Pone o quita la cámara, con el permiso del sistema.
    fn set_up(&mut self, remove: bool) {
        use crate::install::{Fail, REGISTER, REMOVE, elevated};
        let mut now = self.setting_up.lock().unwrap();
        if matches!(*now, Some(Step::Permission(_) | Step::Working(_))) {
            return;
        }
        *now = Some(Step::Permission(remove));
        #[cfg(target_os = "linux")]
        let window = 0;
        // SAFETY: solo pregunta qué ventana está delante; al pulsar, es la nuestra.
        #[cfg(windows)]
        let window = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
        let (state, wake) = (self.setting_up.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let tell = |s: Step| {
                *state.lock().unwrap() = Some(s);
                wake();
            };
            let done = elevated(if remove { REMOVE } else { REGISTER }, window, || tell(Step::Working(remove)));
            crate::logs::log(format!("{} la cámara: {done:x?}", if remove { "Quitar" } else { "Activar" }));
            tell(match (done, remove) {
                (Ok(()), true) => Step::Removed,
                (Ok(()), false) => Step::Ready,
                (Err(Fail::Cancelled), true) => Step::Kept,
                (Err(Fail::Cancelled), false) if cfg!(windows) && crate::install::installed() != crate::install::Installed::No => Step::StillOld,
                (Err(Fail::Cancelled), false) => Step::Denied,
                (Err(Fail::Code(code)), _) if needs_restart(code) => Step::Restart(remove),
                (Err(Fail::Code(code)), _) => Step::Failed(remove, code),
            });
        });
    }

    /// Lo que cambia en la app con cada paso.
    fn follow_setup(&mut self) {
        let step = *self.setting_up.lock().unwrap();
        #[cfg(windows)]
        if step == Some(Step::Removed) && self.uninstalling {
            crate::start_menu::remove();
        }
        match step {
            // Suelta la cámara para que Windows pueda cambiar la DLL.
            Some(Step::Working(_)) => self.camera = None,
            Some(Step::Permission(_) | Step::OldWindows) => {}
            _ if self.camera.is_none() => self.camera = Some(Camera::start(self.wake.clone())),
            _ => {}
        }
        match step {
            Some(Step::Ready) if !self.cfg.declined.is_empty() => self.decline(false),
            Some(Step::Removed) if self.cfg.declined.is_empty() => {
                self.decline(true);
                self.leave();
                self.page = Page::Main;
            }
            // Se va al reiniciar: que entonces no ofrezca activarla otra vez.
            Some(Step::Restart(true)) if self.cfg.declined.is_empty() => {
                self.decline(true);
                self.leave();
            }
            Some(Step::Restart(false)) if !self.cfg.declined.is_empty() => self.decline(false),
            Some(Step::Kept) => {
                self.page = Page::Settings;
                self.removing = self.only_uninstall; // ahí no hay nada más que hacer: se vuelve a preguntar
                *self.setting_up.lock().unwrap() = None;
            }
            None => {
                let failed = self.camera.as_ref().and_then(|c| if let CameraState::Failed(code) = *c.state.lock().unwrap() { Some(code) } else { None });
                if let (Some(code), Some(c)) = (failed, &self.camera) {
                    *c.state.lock().unwrap() = CameraState::Missing; // se avisa una vez
                    *self.setting_up.lock().unwrap() = Some(Step::Failed(false, code));
                }
            }
            _ => {}
        }
    }

    fn decline(&mut self, on: bool) {
        self.cfg.declined = if on { crate::install::dll_name().into() } else { String::new() };
        self.cfg.save();
    }

    fn leave(&mut self) {
        if let Some(link) = self.link.take() {
            if link.is_web() && link.read(|s| s.status == Status::Opening) {
                return; // solo se estaba enseñando el QR
            }
            // Los demás que estén enchufados tampoco se conectan solos: se ha pedido parar.
            self.released = self.phones().iter().map(|p| p.serial.clone()).chain([link.serial.clone()]).collect();
            self.left = Some(link.name.clone()).filter(|_| !link.is_web() && link.read(|s| s.status != Status::Opening));
        }
    }

    /// Lo que hace falta para hablar con el móvil: adb y el servidor de scrcpy. La primera vez se descargan.
    fn prepare(&mut self, ctx: &Context) {
        if setup::needs_adb() || setup::needs_server() {
            setup::start(self.setup.clone(), ctx.clone());
        } else {
            self.watch();
        }
    }

    fn watch(&mut self) {
        if self.adb.is_none()
            && let Some(path) = crate::paths::find_adb()
        {
            let adb = Adb::new(path);
            cable::watch(adb.clone(), self.phones.clone(), self.wake.clone());
            self.adb = Some(adb);
        }
    }

    /// Los que se pueden usar ahora: los guardados que tienen la app abierta y los enchufados. Cada uno, una vez.
    fn phones(&self) -> Vec<Phone> {
        let near = self.radar.as_ref().map(|r| r.near()).unwrap_or_default();
        let mut all: Vec<Phone> = Vec::new();
        for known in self.cfg.phones.iter().filter(|k| k.key.is_some()) {
            if near.iter().any(|n| known.serial.strip_prefix(cable::WIFI) == Some(&n.id)) {
                all.push(Phone { serial: known.serial.clone(), name: known.name.clone(), ready: Ready::Yes, make: known.make.clone() });
            }
        }
        let plugged = self.phones.lock().unwrap().clone();
        let twice = |p: &Phone| self.cfg.phones.iter().any(|k| k.is(&p.serial) && all.iter().any(|a| a.serial == k.serial));
        let plugged: Vec<Phone> = plugged.into_iter().filter(|p| !twice(p)).collect();
        all.extend(plugged);
        all
    }

    /// Dónde buscar a los guardados, por si el router no deja preguntar a todos a la vez.
    fn know(&self) {
        if let Some(radar) = &self.radar {
            *radar.last.lock().unwrap() = self.cfg.phones.iter().filter_map(|k| k.addr).collect();
        }
    }

    /// Lo del wifi que pasa sin que nadie pulse nada: móviles nuevos y conexiones que se han cerrado.
    fn greet(&mut self, ctx: &Context) {
        let Some(radar) = self.radar.clone() else { return };
        let ended = self.link.as_ref().and_then(|l| l.read(|s| (s.status == Status::Gone).then_some((l.serial.clone(), s.forgotten))));
        if let Some((serial, forgotten)) = ended {
            self.link = None;
            self.from = None;
            self.preview = None;
            if forgotten {
                // Allí se ha olvidado este PC: se vuelve a preguntar con el número.
                if let Some(k) = self.cfg.phones.iter_mut().find(|k| k.serial == serial) {
                    k.key = None;
                    self.cfg.save();
                }
            } else {
                self.released.push(serial);
            }
        }
        // Al conectar se sabe qué móvil es: se guarda para dibujarlo aunque no esté.
        if let Some((serial, make)) = self.link.as_ref().map(|l| (&l.serial, l.read(|s| s.make.clone())))
            && !make.is_empty()
            && let Some(k) = self.cfg.phones.iter_mut().find(|k| k.is(serial) && k.make != make)
        {
            k.make = make;
            self.cfg.save();
        }
        // Tarda un momento en saberse que el móvil ya no quiere.
        let near = radar.near();
        let known = |id: &str| self.cfg.phones.iter().any(|k| k.key.is_some() && k.serial.strip_prefix(cable::WIFI) == Some(id));
        if self.door.visit().is_none()
            && self.setting_up.lock().unwrap().is_none()
            && let Some(new) = near.iter().find(|n| n.wants && !known(&n.id))
        {
            self.door.knock(radar, new.clone(), self.wake.clone());
        }
        let waiting = self.door.visit().is_some();
        if waiting && !self.rung {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        self.rung = waiting;
        let welcome = self.door.welcome.lock().unwrap().take();
        if let Some(open) = welcome {
            let id = wifi::key_id(&open.key);
            let addr = near.iter().find(|n| n.id == id).map(|n| n.addr.ip());
            let addr = if let Some(std::net::IpAddr::V4(ip)) = addr { Some(ip) } else { None };
            let phone = Phone { serial: format!("{}{id}", cable::WIFI), name: wifi::tidy(&open.hello.name), ready: Ready::Yes, make: open.hello.make() };
            self.cfg.remember_wifi(&phone.serial, &phone.name, &open.key, addr);
            self.know();
            self.start_link(&phone, Some(open), false, ctx);
        }
    }

    fn connect(&mut self, phone: &Phone, alone: bool, ctx: &Context) {
        self.start_link(phone, None, alone, ctx);
    }

    fn start_link(&mut self, phone: &Phone, open: Option<wifi::Open>, alone: bool, ctx: &Context) {
        let key = self.cfg.phones.iter().find(|k| k.serial == phone.serial).and_then(|k| k.key.clone());
        if phone.wireless() && (self.radar.is_none() || key.is_none()) || !phone.wireless() && self.adb.is_none() {
            return;
        }
        if self.link.is_some() {
            self.textures(ctx, true); // la última imagen se queda de fondo, en gris
        }
        self.alone = alone;
        // Al cambiar de móvil se respeta lo que hubiera: si estaba tapada, sigue tapada.
        let before = self.link.take();
        let first = before.is_none();
        self.from = before.filter(|l| !l.is_web()).map(|l| Phone { serial: l.serial.clone(), name: l.name.clone(), ready: Ready::Yes, make: l.read(|s| s.make.clone()) });
        self.left = None;
        let want = Want { front: false, height: self.cfg.height, fps: self.cfg.fps };
        if first {
            self.out.covered.store(self.cfg.start_covered, Relaxed);
            self.out.set_pose(Pose::default());
        }
        self.out.set_aim(Aim::default());
        self.released.retain(|s| *s != phone.serial);
        self.cfg.remember(&phone.serial, &phone.name);
        let (out, feed, wake) = (self.out.clone(), self.feed.clone(), self.wake.clone());
        self.link = match (key.filter(|_| phone.wireless()), &self.radar, &self.adb) {
            (Some(key), Some(radar), _) => Some(Link::wifi(radar.clone(), key, open, phone, want, out, feed, wake)),
            (None, _, Some(adb)) => Some(Link::cable(adb.clone(), phone, want, out, feed, wake)),
            _ => None,
        };
    }

    /// Enseña el QR y espera a un móvil sin app.
    fn start_web(&mut self) {
        self.link = None;
        (self.from, self.left, self.alone) = (None, None, false);
        self.out.covered.store(self.cfg.start_covered, Relaxed);
        self.out.set_aim(Aim::default());
        let want = Want { front: false, height: self.cfg.height, fps: 30 };
        let link = Link::web(self.pc(), no_app(), want, self.out.clone(), self.feed.clone(), self.wake.clone());
        self.out.set_pose(Pose::default());
        self.link = Some(link);
    }

    fn pc(&self) -> String {
        self.radar.as_ref().map_or_else(|| "PC-SALON".into(), |r| r.pc.clone())
    }

    fn door(&self) -> Option<WebDoor> {
        if let Some(d) = &self.demo {
            return d.door();
        }
        let link = self.link.as_ref().filter(|l| l.is_web())?;
        link.read(|s| (s.status == Status::Opening).then(|| WebDoor { qr: s.qr.clone(), entered: s.entered, allowed: self.allowed.0 }))
    }

    /// Lo que pasa sin que nadie pulse nada.
    fn tick(&mut self, ctx: &Context) {
        if self.adb.is_none() && self.setup.lock().unwrap().done {
            self.watch();
        }
        self.greet(ctx);
        let phones = self.phones();
        let wants = self.radar.as_ref().map(|r| r.near()).unwrap_or_default().into_iter().filter(|n| n.wants).map(|n| format!("{}{}", cable::WIFI, n.id)).collect::<Vec<_>>();
        self.released.retain(|s| if s.starts_with(cable::WIFI) { wants.contains(s) } else { phones.iter().any(|p| p.serial == *s) });
        if self.released.is_empty() {
            self.left = None; // se ha desenchufado: al volver se conectará solo
        }
        if self.link.as_ref().is_none_or(|l| l.read(|s| s.status != Status::Opening)) {
            self.from = None;
        }
        if self.link.is_none() && self.cfg.auto_connect && self.page == Page::Main && self.setting_up.lock().unwrap().is_none() {
            // Primero el que se usó el último.
            let known = self.cfg.phones.iter().find_map(|k| phones.iter().find(|p| p.ready == Ready::Yes && k.is(&p.serial) && !self.released.contains(&p.serial) && (!p.wireless() || wants.contains(&p.serial))));
            if let Some(p) = known.cloned() {
                self.connect(&p, true, ctx);
            }
        }
        self.follow_setup();
        if self.link.as_ref().is_some_and(|l| l.is_web()) && self.allowed.1.elapsed() > Duration::from_secs(1) {
            self.allowed = (web::allowed(), Instant::now());
        }
        // Ya no se está moviendo: el móvil se acerca todo lo que puede, para recortar menos.
        if self.aimed.is_some_and(|t| t.elapsed() > Duration::from_millis(500)) && !ctx.input(|i| i.pointer.any_down()) {
            self.aimed = None;
            let aim = self.out.aim();
            if aim.moved && aim.tightest() > aim.phone * 1.25 {
                self.aim(aim, aim.tightest());
            }
        }
    }

    /// Cambia lo que se enseña y el zoom del móvil a la vez.
    fn aim(&self, aim: Aim, phone: f32) {
        if let Some(link) = &self.link {
            link.aim(aim, phone);
            self.feed.poke();
        }
    }

    fn camera_missing(&self) -> bool {
        match &self.demo {
            Some(d) => d.camera_missing(),
            None => self.camera.as_ref().is_some_and(|c| matches!(*c.state.lock().unwrap(), CameraState::Missing | CameraState::Failed(_))),
        }
    }

    fn live(&self) -> Option<Live> {
        if let Some(d) = &self.demo {
            return d.live();
        }
        let link = self.link.as_ref()?;
        let mine = |p: &Phone| p.serial == link.serial || self.cfg.phones.iter().any(|k| k.is(&p.serial) && k.is(&link.serial));
        let other = self.phones().into_iter().find(|p| p.ready == Ready::Yes && !mine(p));
        let seen = self.out.seen.lock().unwrap().clone().map(|s| SeenBy { by: s.by, minutes: s.since.elapsed().as_secs() / 60, height: s.format.h });
        Some(link.read(|s| Live {
            web: link.is_web(),
            name: link.name.clone(),
            wireless: link.serial.starts_with(cable::WIFI),
            status: s.status,
            battery: s.battery,
            want: s.want,
            lenses: s.lenses.clone(),
            zoom: Some(self.out.aim()).filter(|a| a.moved).map_or(s.zoom, |a| a.zoom),
            torch: s.torch,
            covered: self.out.covered.load(Relaxed),
            pose: self.out.pose(),
            seen,
            other,
            from: self.from.as_ref().map(|p| p.name.clone()),
        }))
    }

    fn act(&mut self, act: Act, ctx: &Context) {
        match act {
            Act::Cable(on) => {
                self.by_cable = on;
                if on && self.demo.is_none() {
                    self.prepare(ctx);
                }
            }
            Act::Answer(yes) => self.door.answer(yes),
            Act::Web(true) => match &self.link {
                Some(link) if link.is_web() => link.show_qr(),
                _ if self.demo.is_none() => {
                    self.allowed = (web::allowed(), Instant::now());
                    self.start_web();
                }
                _ => {}
            },
            Act::Web(false) => self.leave(),
            Act::Firewall => {
                let _ = std::process::Command::new("control.exe").args(["/name", "Microsoft.WindowsFirewall", "/page", "pageConfigureApps"]).spawn();
            }
            Act::Use(phone) => self.connect(&phone, false, ctx),
            Act::Leave => self.leave(),
            Act::Cover(on) => {
                self.out.covered.store(on, Relaxed);
                self.feed.poke();
            }
            Act::Pose(pose) => {
                self.out.set_pose(pose);
                self.feed.poke();
            }
            Act::Want(want) => {
                if let Some(link) = &self.link {
                    if link.read(|s| s.want.front != want.front) {
                        self.out.set_aim(Aim::default()); // la otra cámara empieza sin zoom
                    }
                    link.change(want);
                }
            }
            Act::Zoom(to) => {
                let mut aim = self.out.aim();
                let high = self.link.as_ref().and_then(|l| l.read(|s| s.lens().map(|l| l.zoom.1))).unwrap_or(1.0);
                aim.zoom = to.min(high);
                if aim.moved && to > MOVABLE {
                    aim.go(aim.at.0, aim.at.1);
                    self.aimed = Some(Instant::now());
                    self.aim(aim, 1.0);
                } else {
                    (aim.moved, aim.at) = (false, (0.0, 0.0));
                    self.aim(aim, to);
                }
            }
            Act::Move(x, y) => {
                let mut aim = self.out.aim();
                if !aim.moved {
                    let Some(link) = &self.link else { return };
                    aim = Aim { moved: true, zoom: link.read(|s| s.zoom), ..Aim::default() };
                }
                aim.go(aim.at.0 + x, aim.at.1 + y);
                self.aimed = Some(Instant::now());
                self.aim(aim, 1.0);
            }
            Act::Center => {
                let aim = Aim { moved: false, at: (0.0, 0.0), ..self.out.aim() };
                self.aim(aim, aim.zoom);
            }
            Act::Torch(on) => {
                if let Some(link) = &self.link {
                    link.torch(on);
                }
            }
            Act::Page(page) => self.page = page,
            Act::Back => {
                if let Some(phone) = self.from.take() {
                    self.connect(&phone, false, ctx);
                }
            }
            Act::Retry => setup::start(self.setup.clone(), ctx.clone()),
            Act::Setup(remove) => {
                self.removing = false;
                self.page = Page::Main;
                if self.demo.is_none() {
                    self.set_up(remove);
                }
            }
            Act::AskRemove(on) => {
                self.removing = on;
                self.uninstalling = false; // desde los ajustes solo se quita la cámara
                if !on && self.only_uninstall {
                    self.act(Act::Close, ctx);
                }
            }
            Act::Update => {
                if let Some(updater) = &self.updater
                    && let Some(new) = updater.stage().release()
                {
                    if new.can_install() {
                        updater.install(ctx);
                    } else {
                        ctx.open_url(egui::OpenUrl::new_tab(&new.page));
                    }
                }
            }
            Act::Keep if self.only_uninstall => self.act(Act::Close, ctx),
            Act::Later => {
                self.decline(true);
                *self.setting_up.lock().unwrap() = None;
            }
            Act::Done => *self.setting_up.lock().unwrap() = None,
            Act::Keep => *self.setting_up.lock().unwrap() = Some(Step::Kept),
            Act::CopyError(remove, code) => {
                let what = if remove { t("quitar la cámara", "removing the camera") } else { t("activar la cámara", "turning on the camera") };
                ctx.copy_text(format!("Reflex Webcam {}, {}, {what}: 0x{code:08X}", crate::app_id::get().version, system()));
            }
            Act::WindowsUpdate => {
                let _ = std::process::Command::new("explorer.exe").arg("ms-settings:windowsupdate").spawn();
            }
            Act::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
        ctx.request_repaint();
    }

    /// Sube a la tarjeta la última imagen, y una en gris si se ha perdido el móvil.
    fn textures(&mut self, ctx: &Context, lost: bool) {
        let link = self.door().and_then(|d| d.qr);
        if link.as_ref() != self.qr.as_ref().map(|(l, _)| l) {
            self.qr = link.and_then(|l| Some((qr_image(&l)?, l))).map(|(image, l)| (l, ctx.load_texture("qr", image, TextureOptions::NEAREST)));
        }
        let Some((n, image)) = self.out.preview.lock().unwrap().clone() else {
            self.preview = None;
            if !lost {
                self.lost = None;
            }
            return;
        };
        match &mut self.preview {
            Some((seen, _)) if *seen == n => {}
            Some((seen, tex)) => {
                *seen = n;
                tex.set(image.clone(), TextureOptions::LINEAR);
            }
            None => self.preview = Some((n, ctx.load_texture("vista", image.clone(), TextureOptions::LINEAR))),
        }
        if lost && self.lost.as_ref().is_none_or(|(seen, _)| *seen != n) {
            let grey = image.pixels.iter().map(|c| Color32::from_gray((0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())) as u8)).collect();
            self.lost = Some((n, ctx.load_texture("perdida", ColorImage::new(image.size, grey), TextureOptions::LINEAR)));
        }
    }
}

impl eframe::App for WebcamApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if crate::instance::take_show_request() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.read_uninstall();
        }
        let hidden = ctx.input(|i| i.viewport().minimized == Some(true));
        self.out.previewing.store(!hidden, Relaxed);
        if self.demo.is_none() {
            self.tick(&ctx);
            self.run_update(&ctx);
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        let p = theme::palette(self.cfg.theme, &ctx);
        theme::smooth(&ctx, p == theme::LIGHT);
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, p.peer);

        let page = self.demo.as_ref().map_or(self.page, |d| d.page());
        let live = self.live();
        let lost = live.as_ref().is_some_and(|l| l.from.is_some() || matches!(l.status, Status::Unplugged | Status::Retrying));
        self.textures(&ctx, lost);
        let mut acts = Vec::new();
        let step = *self.setting_up.lock().unwrap();
        let plain = page != Page::Main || step == Some(Step::OldWindows);
        bar(ui, &p, Rect::from_min_size(all.min, vec2(all.width(), BAR)), plain, self.update_waits(), &mut acts);
        let body = Rect::from_min_max(pos2(all.left(), all.top() + BAR), all.max);
        if page != Page::Main {
            if self.removing && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                acts.push(Act::AskRemove(false));
            }
            self.settings(ui, &p, body, page, &mut acts);
            if self.removing {
                ask_remove(ui, &p, body, &mut acts);
            }
        } else if let Some(step) = step {
            step_screen(ui, &p, body, step, self.only_uninstall, &mut acts);
        } else if let Some(visit) = self.demo.as_ref().map_or_else(|| self.door.visit(), |d| d.visit()) {
            number_screen(ui, &p, body, &visit, &mut acts);
        } else if let Some(door) = self.door() {
            self.web_screen(ui, &p, body, &door, &mut acts);
        } else if let Some(live) = live.as_ref().filter(|l| l.status != Status::Opening || l.from.is_some()) {
            self.live_screen(ui, &p, body, live, &mut acts);
        } else {
            self.home(ui, &p, body, live.map(|l| l.name), &mut acts);
        }
        for act in acts {
            self.act(act, &ctx);
        }
        if let Some(d) = &mut self.demo {
            d.step(&ctx, &self.feed, &self.out);
        }
    }
}

fn bar(ui: &mut Ui, p: &Palette, rect: Rect, settings: bool, update: bool, acts: &mut Vec<Act>) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized == Some(true));
    // Arrastrar y doble clic, como en cualquier ventana.
    let drag = ui.interact(rect, ui.scope_id().with("barra"), Sense::click_and_drag());
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    let y = rect.center().y;
    egui::Image::new(egui::include_image!("../../assets/webcam/reflex-webcam-mini.svg")).paint_at(ui, Rect::from_center_size(pos2(rect.left() + 26.0, y), vec2(20.0, 20.0)));
    label(ui, pos2(rect.left() + 46.0, y), Align2::LEFT_CENTER, Style(Face::Semi, 14.0, 1.0, 0.0), "Reflex Webcam", p.on_peer);
    let mut x = rect.right();
    let mut button = |ui: &Ui, name: &str, image: egui::ImageSource<'static>, danger: bool| {
        x -= 46.0;
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(46.0, BAR));
        let resp = press(ui, p, r, 0.0, ("ventana", name), name, None);
        let mut ink = p.on_peer;
        if resp.hovered() {
            ui.painter().rect_filled(r, 0.0, if danger { hex(0xC42B1C) } else { p.peer_slot });
            if danger {
                ink = Color32::WHITE;
            }
        }
        icon(ui, image, r.center(), 16.0, ink);
        resp.clicked()
    };
    if button(ui, t("Cerrar", "Close"), glyph!("x"), true) {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    if button(ui, t("Maximizar", "Maximize"), glyph!("square"), false) {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if button(ui, t("Minimizar", "Minimize"), glyph!("minus"), false) {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    if !settings {
        let name = if update { t("Hay una versión nueva", "New version available") } else { t("Ajustes", "Settings") };
        let w = galley(ui, TINY_MEDIUM, name, p.on_peer, f32::INFINITY).size().x + 52.0;
        let r = Rect::from_min_size(pos2(x - w, rect.top()), vec2(w, BAR));
        let resp = press(ui, p, r, 0.0, "ajustes", name, None);
        if resp.hovered() {
            ui.painter().rect_filled(r, 0.0, p.peer_slot);
        }
        icon(ui, glyph!("sliders"), pos2(r.left() + 22.0, y), 16.0, p.on_peer);
        label(ui, pos2(r.left() + 38.0, y), Align2::LEFT_CENTER, TINY_MEDIUM, name, p.on_peer);
        if resp.clicked() {
            acts.push(Act::Page(Page::Settings));
        }
    }
    if !maximized {
        edges(ui, &ctx);
    }
}

/// Redimensionar desde los bordes, que la ventana no tiene marco.
fn edges(ui: &Ui, ctx: &Context) {
    use egui::viewport::ResizeDirection as D;
    use egui::CursorIcon as C;
    let all = ctx.content_rect();
    let (Some(at), pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed())) else { return };
    let (l, r) = (at.x < all.left() + 6.0, at.x > all.right() - 6.0);
    let (u, d) = (at.y < all.top() + 6.0, at.y > all.bottom() - 6.0);
    let (dir, cursor) = match (l, r, u, d) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNwSe),
        (_, true, true, _) => (D::NorthEast, C::ResizeNeSw),
        (true, _, _, true) => (D::SouthWest, C::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, C::ResizeNwSe),
        (true, ..) => (D::West, C::ResizeHorizontal),
        (_, true, ..) => (D::East, C::ResizeHorizontal),
        (_, _, true, _) => (D::North, C::ResizeVertical),
        (.., true) => (D::South, C::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
    let _ = ui;
}

/// El panel azul con el diafragma de la app.
fn iris_panel(ui: &Ui, p: &Palette, body: Rect, iris: egui::ImageSource<'static>) -> Rect {
    let side = Rect::from_min_max(pos2(body.right() - 12.0 - 424.0, body.top()), body.max - vec2(12.0, 12.0));
    fill(ui, side, 28.0, p.brand_screen);
    // Se sale por la derecha a propósito.
    let art = ui.painter().with_clip_rect(side);
    let at = Rect::from_center_size(pos2(side.left() + 315.2, side.bottom() - 280.0), vec2(513.3, 513.3));
    if let Ok(egui::load::TexturePoll::Ready { texture }) = egui::Image::new(iris).load_for_size(ui.ctx(), at.size()) {
        art.image(texture.id, at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    side
}

/// «¿Usar este móvil como cámara?»: la primera vez, con el número que tiene que salir en los dos («Webcam PC 03»).
fn number_screen(ui: &Ui, p: &Palette, body: Rect, visit: &Visit, acts: &mut Vec<Act>) {
    let side = iris_panel(ui, p, body, egui::include_image!("../../assets/webcam/diafragma-abierto.svg"));
    let main = Rect::from_min_max(pos2(body.left() + 48.0, body.top() + 36.0), pos2(side.left() - 48.0, body.bottom() - 12.0 - 20.0));
    let title = tf!("¿Usar «{}» como cámara?", "Use “{}” as the camera?", visit.name);
    let g = balanced(ui, POSTER, &title, p.on_peer, main.width());
    let note = t("Acepta solo si tu móvil enseña este mismo número. Las próximas veces se conectará solo.", "Accept only if your phone shows this same number. Next time it will connect on its own.");
    let n = galley(ui, BODY, note, p.on_peer, main.width().min(484.0));
    let (gh, nh) = (g.size().y, n.size().y);
    let mut y = main.center().y - (gh + 14.0 + nh + 26.0 + 72.0 + 28.0 + 44.0 + 22.0 + 21.0) / 2.0;
    ui.painter().galley(pos2(main.left(), y), g, p.on_peer);
    y += gh + 14.0;
    ui.painter().galley(pos2(main.left(), y), n, p.on_peer);
    y += nh + 26.0;
    label(ui, pos2(main.left() - 3.0, y + 36.0), Align2::LEFT_CENTER, Style(Face::Bold, 72.0, 1.0, -0.04), &wifi::number(visit.number), p.on_peer);
    y += 72.0 + 28.0;
    let (yes, no) = (t("Usar este móvil", "Use this phone"), t("Rechazar", "Decline"));
    let w = pill_width(ui, yes);
    if pill(ui, p, Rect::from_min_size(pos2(main.left(), y), vec2(w, 44.0)), yes, p.action, p.plug_btn_ink) {
        acts.push(Act::Answer(true));
    }
    if pill(ui, p, Rect::from_min_size(pos2(main.left() + w + 10.0, y), vec2(pill_width(ui, no), 44.0)), no, p.peer_slot, p.on_peer) {
        acts.push(Act::Answer(false));
    }
    let left = visit.until.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
    text(ui, pos2(main.left(), y + 44.0 + 22.0), SMALL, &tf!("Se rechaza sola en {left} s", "It is declined in {left} s"), p.sub, main.width());
    ui.ctx().request_repaint_after(Duration::from_millis(250));
}

/// Lo que cambia entre los dos sistemas.
fn os(windows: &'static str, ubuntu: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { ubuntu }
}

/// Para el error copiado.
#[cfg(windows)]
fn system() -> String {
    format!("Windows {}", crate::install::windows_build())
}
#[cfg(target_os = "linux")]
use crate::install::{explain, system};

/// En Windows no hay textos para cada error.
#[cfg(windows)]
fn explain(_: u32) -> Option<String> {
    None
}

#[cfg(windows)]
fn needs_restart(_: u32) -> bool {
    false
}
#[cfg(target_os = "linux")]
fn needs_restart(code: u32) -> bool {
    code == crate::install::RESTART
}

/// Las pantallas de activar y quitar la cámara: texto a la izquierda y el diafragma en el panel azul.
fn step_screen(ui: &Ui, p: &Palette, body: Rect, step: Step, only_uninstall: bool, acts: &mut Vec<Act>) {
    let iris = match step {
        Step::Permission(_) | Step::Working(_) | Step::Restart(_) => egui::include_image!("../../assets/webcam/diafragma-a-medias.svg"),
        Step::Ready | Step::StillOld | Step::Failed(true, _) => egui::include_image!("../../assets/webcam/diafragma-abierto.svg"),
        _ => egui::include_image!("../../assets/webcam/diafragma-cerrado.svg"),
    };
    let side = iris_panel(ui, p, body, iris);

    let accept = |remove: bool| {
        if cfg!(target_os = "linux") {
            if remove {
                t("Ubuntu te la pide en otra ventana para quitar la cámara. Reflex Webcam no la ve.", "Ubuntu asks for it in another window to remove the camera. Reflex Webcam does not see it.")
            } else {
                t("Ubuntu te la pide en otra ventana para añadir la cámara. Reflex Webcam no la ve.", "Ubuntu asks for it in another window to add the camera. Reflex Webcam does not see it.")
            }
        } else if remove {
            t("Pulsa Sí para quitar la cámara. Si no ves el aviso, búscalo en la barra de tareas.", "Press Yes to remove the camera. If you cannot see the prompt, look for it in the taskbar.")
        } else {
            t("Pulsa Sí para añadir la cámara. Si no ves el aviso, búscalo en la barra de tareas.", "Press Yes to add the camera. If you cannot see the prompt, look for it in the taskbar.")
        }
    };
    let why = if let Step::Failed(_, code) = step { explain(code) } else { None };
    let (title, note) = match step {
        Step::Ask | Step::Kept => (
            t("Activa la cámara en este PC", "Turn on the camera on this PC"),
            os(
                t("Así Zoom, Discord u OBS podrán ver tu móvil. Windows te pedirá permiso una vez para añadirla.", "This lets Zoom, Discord or OBS see your phone. Windows will ask for permission once to add it."),
                t("Así Zoom, Discord u OBS podrán ver tu móvil. Ubuntu te pedirá la contraseña una vez para añadirla.", "This lets Zoom, Discord or OBS see your phone. Ubuntu will ask for your password once to add it."),
            ),
        ),
        Step::Permission(remove) => (os(t("Acepta el aviso de Windows", "Accept the Windows prompt"), t("Escribe tu contraseña", "Enter your password")), accept(remove)),
        Step::Working(remove) => (
            if remove { t("Quitando la cámara", "Removing the camera") } else { t("Activando la cámara", "Turning on the camera") },
            t("Solo tarda unos segundos. No cierres esta ventana.", "It only takes a few seconds. Do not close this window."),
        ),
        Step::Ready => (
            t("La cámara está lista", "The camera is ready"),
            t("Búscala como «Reflex Webcam» en Zoom, Discord u OBS. Si ya los tenías abiertos, reinícialos para que la vean.", "Look for “Reflex Webcam” in Zoom, Discord or OBS. If they were already open, restart them so they find it."),
        ),
        Step::Denied => (
            os(t("Windows no ha dado permiso", "Windows did not give permission"), t("Ubuntu no ha dado permiso", "Ubuntu did not give permission")),
            t(
                "Sin él no podemos añadir la cámara, y Zoom y las demás apps no verán tu móvil. Si no eres administrador de este PC, pide ayuda a quien lo sea.",
                "Without it we cannot add the camera, and Zoom and other apps will not see your phone. If you are not an administrator of this PC, ask someone who is.",
            ),
        ),
        Step::StillOld => (
            t("Sigues con la cámara anterior", "You still have the previous camera"),
            t("Windows no ha dado permiso para cambiarla. Zoom y las demás apps siguen viendo tu móvil, y puedes cambiarla cuando quieras.", "Windows did not give permission to change it. Zoom and other apps can still see your phone, and you can change it whenever you like."),
        ),
        Step::Failed(true, _) => (
            t("No se ha podido quitar", "The camera could not be removed"),
            why.as_deref().unwrap_or(t("La cámara sigue en este PC. Cierra Zoom y las demás apps que la usen y prueba otra vez.", "The camera is still on this PC. Close Zoom and any other app using it and try again.")),
        ),
        Step::Failed(false, _) => (
            t("No se ha podido activar", "The camera could not be turned on"),
            why.as_deref().unwrap_or(t("Cierra Zoom y las demás apps que usen la cámara y prueba otra vez. Si vuelve a pasar, copia el error y cuéntanoslo.", "Close Zoom and any other app using the camera and try again. If it happens again, copy the error and tell us.")),
        ),
        Step::Restart(remove) => (
            t("Reinicia el PC para terminar", "Restart the PC to finish"),
            if remove {
                t("La cámara desaparecerá cuando vuelva a arrancar.", "The camera will be gone when it starts again.")
            } else {
                t("La cámara estará lista cuando vuelva a arrancar. Después, abre Reflex Webcam otra vez.", "The camera will be ready when it starts again. Then open Reflex Webcam again.")
            },
        ),
        Step::Removed => (
            t("La cámara ya no está en este PC", "The camera is no longer on this PC"),
            os(
                t("Las demás apps no la verán. Para borrar Reflex Webcam del todo, ciérralo y borra el archivo .exe.", "Other apps will not see it. To delete Reflex Webcam completely, close it and delete the .exe file."),
                t("Las demás apps no la verán. Para borrar Reflex Webcam del todo, ciérralo y borra su archivo.", "Other apps will not see it. To delete Reflex Webcam completely, close it and delete its file."),
            ),
        ),
        Step::OldWindows => (
            t("Hace falta Windows 11", "Windows 11 is required"),
            t(
                "Este PC tiene Windows 10, que no permite añadir la cámara de Reflex Webcam. Actualízalo a Windows 11 y vuelve a abrir la app.",
                "This PC has Windows 10, which cannot add the Reflex Webcam camera. Upgrade it to Windows 11 and open the app again.",
            ),
        ),
    };
    let wait = match step {
        Step::Permission(_) => os(t("Esperando el permiso…", "Waiting for permission…"), t("Esperando la contraseña…", "Waiting for the password…")),
        Step::Working(true) => os(t("Quitando la cámara de Windows…", "Removing the camera from Windows…"), t("Quitando la cámara de Ubuntu…", "Removing the camera from Ubuntu…")),
        Step::Working(false) => os(t("Añadiendo la cámara a Windows…", "Adding the camera to Windows…"), t("Añadiendo la cámara a Ubuntu…", "Adding the camera to Ubuntu…")),
        _ => "",
    };
    let later = (t("Ahora no", "Not now"), Act::Later);
    let buttons = match step {
        Step::Ask => vec![(t("Activar la cámara", "Turn on the camera"), Act::Setup(false)), later],
        Step::Ready => vec![(t("Conectar mi móvil", "Connect my phone"), Act::Done)],
        Step::Denied | Step::StillOld => vec![(t("Pedirlo otra vez", "Ask again"), Act::Setup(false)), later],
        Step::Failed(remove, code) => vec![
            (t("Probar otra vez", "Try again"), Act::Setup(remove)),
            (t("Copiar el error", "Copy the error"), Act::CopyError(remove, code)),
            if remove { (t("Cancelar", "Cancel"), Act::Keep) } else { later },
        ],
        Step::Restart(remove) => vec![(t("Cerrar Reflex Webcam", "Close Reflex Webcam"), Act::Close), (later.0, if remove { Act::Keep } else { Act::Done })],
        // La copia que desinstala ya no está en su sitio: no puede volver a activarla.
        Step::Removed if only_uninstall => vec![(t("Cerrar Reflex Webcam", "Close Reflex Webcam"), Act::Close)],
        Step::Removed => vec![(t("Activarla otra vez", "Turn it on again"), Act::Setup(false)), (t("Cerrar Reflex Webcam", "Close Reflex Webcam"), Act::Close)],
        Step::OldWindows => vec![(t("Abrir Windows Update", "Open Windows Update"), Act::WindowsUpdate), (t("Cerrar", "Close"), Act::Close)],
        _ => Vec::new(),
    };

    let main = Rect::from_min_max(pos2(body.left() + 48.0, body.top() + 36.0), pos2(side.left() - 48.0, body.bottom() - 12.0 - 20.0));
    let (g, n) = (balanced(ui, POSTER, title, p.on_peer, main.width()), galley(ui, BODY, note, p.on_peer, main.width().min(484.0)));
    let action = if wait.is_empty() { 44.0 } else { 22.0 };
    let error = if let Step::Failed(_, code) = step { format!("Error 0x{code:08X}") } else { String::new() };
    let end = if error.is_empty() { 0.0 } else { 20.0 + 21.0 };
    let mut y = main.center().y - (g.size().y + 14.0 + n.size().y + 28.0 + action + end) / 2.0;
    let sizes = (g.size().y, n.size().y);
    ui.painter().galley(pos2(main.left(), y), g, p.on_peer);
    y += sizes.0 + 14.0;
    ui.painter().galley(pos2(main.left(), y), n, p.on_peer);
    y += sizes.1 + 28.0;
    if !wait.is_empty() {
        spinner(ui, pos2(main.left() + 9.0, y + 11.0), 18.0, 2.5, p.on_peer);
        label(ui, pos2(main.left() + 28.0, y + 11.0), Align2::LEFT_CENTER, BODY_MEDIUM, wait, p.on_peer);
    }
    let mut x = main.left();
    for (i, (name, act)) in buttons.into_iter().enumerate() {
        let w = pill_width(ui, name);
        let (back, ink) = if i == 0 { (p.action, p.plug_btn_ink) } else { (p.peer_slot, p.on_peer) };
        if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(w, 44.0)), name, back, ink) {
            acts.push(act);
        }
        x += w + 10.0;
    }
    if !error.is_empty() {
        text(ui, pos2(main.left(), y + 44.0 + 20.0), SMALL, &error, p.sub, main.width());
    }
}

/// «¿Quitar la cámara de este PC?», encima de los ajustes.
fn ask_remove(ui: &Ui, p: &Palette, body: Rect, acts: &mut Vec<Act>) {
    egui::Area::new(egui::Id::unique("quitar-camara")).order(egui::Order::Foreground).fixed_pos(body.min).show(ui.ctx(), |ui| {
        ui.allocate_exact_size(body.size(), Sense::click()); // lo de debajo no se puede pulsar
        ui.painter().rect_filled(body, 0.0, p.scrim);
        let note = os(
            t("Zoom, Discord y las demás apps dejarán de verla. Windows te pedirá permiso. Tus ajustes y móviles se conservan.", "Zoom, Discord and other apps will stop seeing it. Windows will ask for permission. Your settings and phones are kept."),
            t("Zoom, Discord y las demás apps dejarán de verla. Ubuntu te pedirá la contraseña. Tus ajustes y móviles se conservan.", "Zoom, Discord and other apps will stop seeing it. Ubuntu will ask for your password. Your settings and phones are kept."),
        );
        let n = galley(ui, BODY, note, p.sub, 396.0);
        let h = 28.0 + 28.0 + 12.0 + 28.6 + 8.0 + n.size().y + 20.0 + 44.0 + 28.0;
        let sheet = Rect::from_center_size(body.center(), vec2(460.0, h));
        float(ui, p, sheet, 28.0);
        let x = sheet.left() + 32.0;
        let mut y = sheet.top() + 28.0;
        icon(ui, glyph!("camera"), pos2(x + 14.0, y + 14.0), 28.0, p.on_peer);
        y = text(ui, pos2(x, y + 40.0), NOTICE, t("¿Quitar la cámara de este PC?", "Remove the camera from this PC?"), p.on_peer, 396.0) + 8.0;
        let tall = n.size().y;
        ui.painter().galley(pos2(x, y), n, p.sub);
        y += tall + 20.0;
        let (yes, no) = (t("Quitar la cámara", "Remove the camera"), t("Cancelar", "Cancel"));
        let w = pill_width(ui, yes);
        if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(w, 44.0)), yes, p.action, p.plug_btn_ink) {
            acts.push(Act::Setup(true));
        }
        if pill(ui, p, Rect::from_min_size(pos2(x + w + 10.0, y), vec2(pill_width(ui, no), 44.0)), no, p.peer_slot, p.on_peer) {
            acts.push(Act::AskRemove(false));
        }
    });
}

/// Lo que ocupa el centro del inicio.
pub enum Start {
    Phones(Vec<Phone>),
    /// Primera descarga, de 0 a 1.
    Getting(f32),
    Offline,
}

impl WebcamApp {
    fn start(&self) -> Start {
        if let Some(d) = &self.demo {
            return d.start();
        }
        if self.adb.is_some() || !self.by_cable {
            return Start::Phones(self.phones());
        }
        let s = self.setup.lock().unwrap();
        if s.error.is_some() { Start::Offline } else { Start::Getting(s.progress) }
    }

    fn home(&self, ui: &Ui, p: &Palette, body: Rect, opening: Option<String>, acts: &mut Vec<Act>) {
        let start = self.start();
        let left = self.demo.as_ref().map_or(self.left.clone(), |d| d.left());
        // Los guardados que no están enchufados también tienen su tarjeta.
        let far: Vec<(&str, Back)> = match &start {
            Start::Phones(all) => self.cfg.phones.iter().filter(|k| all.iter().all(|x| !k.is(&x.serial))).map(|k| (k.name.as_str(), Back::of(&k.make, &k.name))).collect(),
            _ => Vec::new(),
        };
        let side = Rect::from_min_max(pos2(body.right() - 12.0 - 424.0, body.top()), body.max - vec2(12.0, 12.0));
        let main = Rect::from_min_max(pos2(body.left() + 48.0, body.top() + 36.0), pos2(side.left() - 48.0, body.bottom() - 12.0 - 20.0));
        let y = text(ui, main.min, POSTER, t("Tu móvil es\nla cámara del PC", "Your phone is\nthe PC camera"), p.on_peer, main.width());

        // El pie, abajo del todo.
        let foot = main.bottom() - 20.0;
        text(ui, pos2(main.left(), foot), TINY, &tf!("Versión {}", "Version {}", crate::app_id::get().version), p.sub, main.width());
        label(ui, pos2(main.right(), foot), Align2::RIGHT_TOP, TINY, t("Libre, open source y sin marca de agua", "Free, open source and no watermark"), p.sub);
        let bottom = foot - 18.0;

        let waiting = |phones: &[Phone]| phones.iter().find(|x| x.ready == Ready::NotAccepted).cloned();
        let named = |x: &Phone| if !x.name.is_empty() { x.name.clone() } else { self.cfg.known(&x.serial).map_or_else(|| t("Tu móvil", "Your phone").into(), str::to_string) };
        let intro = match &start {
            Start::Phones(_) if opening.is_some() => {
                let name = opening.as_deref().unwrap_or_default();
                if self.alone {
                    tf!("Conectando con «{name}», el último que usaste.", "Connecting to “{name}”, the last one you used.")
                } else {
                    tf!("Conectando con «{name}».", "Connecting to “{name}”.")
                }
            }
            Start::Phones(all) if left.is_some() && !all.is_empty() => {
                let name = left.as_deref().unwrap_or_default();
                if self.by_cable {
                    tf!("Has desconectado el {name}. No volverá a conectarse solo hasta que lo pulses o lo enchufes otra vez.", "You disconnected the {name}. It will not connect on its own until you click it or plug it in again.")
                } else {
                    tf!("Has desconectado el {name}. Para volver, púlsalo aquí o elige este PC en la app.", "You disconnected the {name}. To go back, click it here or choose this PC in the app.")
                }
            }
            Start::Phones(all) if all.is_empty() && !far.is_empty() && !self.by_cable => {
                if self.cfg.auto_connect {
                    t("Abre la app en uno de tus móviles y se conecta solo. No hay que pulsar nada.", "Open the app on one of your phones and it connects on its own. No need to click anything.").into()
                } else {
                    t("Abre la app en uno de tus móviles y púlsalo aquí.", "Open the app on one of your phones and click it here.").into()
                }
            }
            Start::Phones(all) if all.is_empty() && !self.by_cable => t("Conéctalo una vez y elígelo en Zoom, Discord u OBS como cualquier otra cámara.", "Connect it once and pick it in Zoom, Discord or OBS like any other camera.").into(),
            Start::Phones(all) if all.is_empty() => t("Enchúfalo por USB y elígelo en Zoom, Discord u OBS como cualquier otra cámara.", "Plug it in by USB and pick it in Zoom, Discord or OBS like any other camera.").to_string(),
            Start::Phones(all) if waiting(all).is_some() => t("Ya vemos tu móvil. Solo falta que lo aceptes en su pantalla.", "We can see your phone. You only have to accept on its screen.").into(),
            Start::Phones(all) if all.iter().all(|x| matches!(x.ready, Ready::TooOld(_))) => {
                let name = named(&all[0]);
                tf!("El {name} no puede usarse como cámara por cable: hace falta Android 12 o posterior.", "The {name} cannot be used as a camera by cable: it needs Android 12 or later.")
            }
            Start::Phones(_) => t("Elige uno de tus móviles o conecta otro.", "Choose one of your phones or connect another.").into(),
            _ => String::new(),
        };
        // Sin la cámara activada, el aviso ocupa el sitio del texto, menos mientras se conecta.
        let y = if self.camera_missing() && opening.is_none() {
            if inactive(ui, p, Rect::from_min_size(pos2(main.left(), y + 26.0), vec2(main.width(), 92.0))) {
                acts.push(Act::Setup(false));
            }
            y + 26.0 + 92.0
        } else {
            text(ui, pos2(main.left(), y + 14.0), BODY, &intro, p.on_peer, main.width().min(500.0))
        };
        if opening.is_some() {
            let name = t("Cancelar", "Cancel");
            if pill(ui, p, Rect::from_min_size(pos2(main.left(), y + 28.0), vec2(pill_width(ui, name), 44.0)), name, p.peer_slot, p.on_peer) {
                acts.push(Act::Leave);
            }
        }
        let y = y + 6.0;

        let top = match &start {
            Start::Phones(all) if !all.is_empty() || !far.is_empty() => {
                let area = Rect::from_min_max(pos2(main.left(), bottom - 236.0), pos2(main.right(), bottom));
                // En una ventana estrecha, dos por fila: con tres no cabe el texto.
                let columns = if area.width() < 640.0 { 2 } else { 3 };
                let w = (area.width() - 12.0 * (columns - 1) as f32) / columns as f32;
                let shown = (all.len() + far.len()).min(columns);
                let place = |i: usize| Rect::from_min_size(area.min + vec2(i as f32 * (w + 12.0), 0.0), vec2(w, 236.0));
                for (i, (name, shape)) in far.iter().enumerate().map(|(i, n)| (all.len() + i, n)).take_while(|(i, _)| *i < columns) {
                    tile(ui, p, place(i), i, Tile::Far, name, if self.by_cable { t("Enchúfalo para usarlo", "Plug it in to use it") } else { t("Abre la app en el móvil", "Open the app on the phone") }, *shape, false);
                }
                for (i, phone) in all.iter().take(columns).enumerate() {
                    let name = named(phone);
                    let (kind, info) = match &phone.ready {
                        _ if opening.as_ref() == Some(&name) => (Tile::Busy, t("Conectando…", "Connecting…").to_string()),
                        Ready::Yes if left.as_ref() == Some(&name) => (Tile::Ready, t("Púlsalo para volver", "Click to go back").into()),
                        Ready::Yes => (Tile::Ready, t("Listo. Púlsalo para usarlo", "Ready. Click to use it").into()),
                        Ready::NotAccepted => (Tile::Busy, t("Acepta el aviso en el móvil", "Accept the prompt on it").into()),
                        Ready::TooOld(v) => (Tile::No, tf!("No sirve: tiene Android {v}", "Not supported: Android {v}")),
                        Ready::NotYet => (Tile::Busy, t("Conectando…", "Connecting…").into()),
                    };
                    if tile(ui, p, place(i), i, kind, &name, &info, Back::of(&phone.make, &name), phone.wireless()) {
                        acts.push(Act::Use(Phone { name: named(phone), ..phone.clone() }));
                    }
                }
                if shown < columns {
                    let r = Rect::from_min_max(area.min + vec2(shown as f32 * (w + 12.0), 0.0), area.max);
                    fill(ui, r, 20.0, p.well);
                    let note = galley(ui, BODY_SEMI, if self.by_cable { t("Para añadir otro,\nsigue los pasos", "To add another,\nfollow the steps") } else { t("Para añadir otro,\nabre en él la app", "To add another,\nopen the app on it") }, p.on_peer, w);
                    let y = r.center().y - (20.0 + 10.0 + note.size().y) / 2.0;
                    icon(ui, glyph!("plus"), pos2(r.center().x, y + 10.0), 20.0, p.on_peer);
                    // Cada línea centrada por su cuenta.
                    for (i, line) in note.text().to_string().lines().enumerate() {
                        label(ui, pos2(r.center().x, y + 30.0 + i as f32 * 23.0), Align2::CENTER_TOP, BODY_SEMI, line, p.on_peer);
                    }
                }
                area.top()
            }
            other => {
                let h = (main.width() * 9.0 / 16.0).min(bottom - y - 60.0);
                let area = Rect::from_min_max(pos2(main.left(), bottom - h), pos2(main.right(), bottom));
                match other {
                    Start::Phones(_) => {
                        fill(ui, area, 28.0, p.brand_screen);
                        let inner = area.shrink(8.0);
                        egui::Image::new(egui::include_image!("../../assets/webcam/camara.svg")).corner_radius(20).uv(cover(1600.0 / 900.0, inner)).paint_at(ui, inner);
                    }
                    Start::Getting(done) => {
                        fill(ui, area, 28.0, p.cap);
                        getting(ui, p, area, *done);
                    }
                    Start::Offline => {
                        fill(ui, area, 28.0, p.cap);
                        if offline(ui, p, area) {
                            acts.push(Act::Retry);
                        }
                    }
                }
                area.top()
            }
        };
        let head = match &start {
            Start::Phones(all) if all.is_empty() && far.is_empty() => t("Así se ve cuando está conectado", "This is how it looks when connected"),
            Start::Phones(_) => t("Tus móviles", "Your phones"),
            _ => t("Antes de empezar", "Before you start"),
        };
        text(ui, pos2(main.left(), top - 14.0 - 26.0), SECTION, head, p.on_peer, main.width());

        fill(ui, side, 28.0, p.brand_screen);
        // Lo primero, el wifi. El cable es la otra forma.
        let track = Rect::from_min_size(side.min + vec2(32.0, 32.0), vec2(side.width() - 64.0, 44.0));
        let part = (track.width() - 8.0 - 2.0) / 2.0;
        if let Some(i) = segments(ui, p, &Skin::blue(p), track, &[t("Con la app", "With the app"), t("Por cable", "By cable")], usize::from(self.by_cable), &[part, part]) {
            acts.push(Act::Cable(i == 1));
        }
        let side = Rect::from_min_max(pos2(side.left(), side.top() + 32.0 + 44.0 + 22.0 - 32.0), side.max);
        let asking = if let Start::Phones(all) = &start { waiting(all) } else { None };
        match asking {
            Some(phone) => accept(ui, p, side, &phone.name.is_empty().then(|| self.cfg.known(&phone.serial).map(str::to_string)).flatten().unwrap_or(phone.name)),
            None if !self.by_cable => {
                let first = matches!(&start, Start::Phones(all) if all.is_empty()) && far.is_empty();
                let pc = self.radar.as_ref().map_or("PC-SALON", |r| &r.pc);
                pick_pc(ui, p, side, first, pc);
                let name = t("¿iPhone o sin app?", "iPhone or no app?");
                let w = pill_width(ui, name);
                let at = Rect::from_min_size(pos2(side.right() - 32.0 - w, side.bottom() - 32.0 - 11.0 - 22.0), vec2(w, 44.0));
                if pill(ui, p, at, name, p.on_brand_ghost, p.on_brand) {
                    acts.push(Act::Web(true));
                }
            }
            None => {
                steps(ui, p, side);
                let end = pos2(side.left() + 32.0, side.bottom() - 32.0 - 11.0);
                let (wait, x) = match &start {
                    Start::Phones(all) if all.is_empty() => (t("Esperando a que enchufes un móvil…", "Waiting for you to plug in a phone…"), 28.0),
                    Start::Phones(_) => (t("Esperando a otro móvil…", "Waiting for another phone…"), 28.0),
                    _ => (t("Mientras, puedes ir preparando el móvil.", "Meanwhile, you can get the phone ready."), 0.0),
                };
                if x > 0.0 {
                    spinner(ui, end + vec2(9.0, 0.0), 18.0, 2.5, p.on_brand_soft);
                }
                label(ui, end + vec2(x, 0.0), Align2::LEFT_CENTER, BODY_MEDIUM, wait, p.on_brand_soft);
            }
        }
    }
}

/// El QR en cuadritos de un punto, con su borde blanco.
fn qr_image(link: &str) -> Option<ColorImage> {
    let code = qrcode::QrCode::with_error_correction_level(link, qrcode::EcLevel::L).ok()?;
    let n = code.width();
    let side = n + 8;
    let mut image = ColorImage::filled([side, side], Color32::WHITE);
    for (i, _) in code.to_colors().iter().enumerate().filter(|(_, c)| **c == qrcode::Color::Dark) {
        image.pixels[(i / n + 4) * side + i % n + 4] = hex(0x0B0E1A);
    }
    Some(image)
}

impl WebcamApp {
    /// «iPhone o Android, sin instalar nada» («Web 01»).
    fn web_screen(&self, ui: &Ui, p: &Palette, body: Rect, door: &WebDoor, acts: &mut Vec<Act>) {
        let side = Rect::from_min_max(pos2(body.right() - 12.0 - 424.0, body.top()), body.max - vec2(12.0, 12.0));
        let main = Rect::from_min_max(pos2(body.left() + 48.0, body.top() + 36.0), pos2(side.left() - 48.0, body.bottom() - 32.0));
        let mut y = text(ui, main.min, POSTER, t("iPhone o Android,\nsin instalar nada", "iPhone or Android,\nnothing to install"), p.on_peer, main.width()) + 24.0;
        let all = [
            (glyph!("camera"), t("Abre la cámara del móvil y apunta al QR", "Open the phone camera and point it at the QR code"), t("Con el móvil en el mismo wifi que este PC", "With the phone on the same Wi-Fi as this PC")),
            (glyph!("phone"), t("Toca el enlace que aparece", "Tap the link that appears"), t("Se abre una página en el navegador", "A page opens in the browser")),
            (glyph!("check"), t("Pulsa «Usar como cámara»", "Tap “Use as camera”"), t("Y da permiso cuando te lo pregunte", "And allow it when it asks")),
        ];
        for (image, title, note) in all {
            let r = Rect::from_min_size(pos2(main.left(), y), vec2(main.width(), 70.0));
            fill(ui, r, 20.0, p.band);
            icon(ui, image, pos2(r.left() + 34.0, r.center().y), 26.0, p.on_peer);
            let top = text(ui, pos2(r.left() + 64.0, r.center().y - 22.0), STEP, title, p.on_peer, r.width() - 84.0);
            text(ui, pos2(r.left() + 64.0, top + 1.0), SMALL, note, p.sub, r.width() - 84.0);
            y += 78.0;
        }
        y += 12.0;
        let r = Rect::from_min_size(pos2(main.left(), y), vec2(main.width(), 78.0));
        fill(ui, r, 20.0, p.cap);
        let name = t("Usar la app", "Use the app");
        let w = pill_width(ui, name);
        let top = text(ui, pos2(r.left() + 20.0, r.center().y - 24.0), SECTION, t("En Android te recomendamos la app", "On Android we recommend the app"), p.on_cap, r.width() - w - 60.0);
        text(ui, pos2(r.left() + 20.0, top), SMALL, t("Se conecta sola y sigue con la pantalla apagada.", "It connects on its own, even with the screen off."), p.on_cap, r.width() - w - 60.0);
        if pill(ui, p, Rect::from_center_size(pos2(r.right() - 20.0 - w / 2.0, r.center().y), vec2(w, 44.0)), name, p.peer, p.on_cap) {
            acts.push(Act::Web(false));
        }
        let back = t("Volver a mis móviles", "Back to my phones");
        let foot = main.bottom() - 22.0;
        let line = galley(ui, BODY_SEMI, back, p.on_peer, f32::INFINITY);
        let at = Rect::from_min_size(pos2(main.left() - 8.0, foot - 22.0), vec2(line.size().x + 44.0, 44.0));
        let resp = press(ui, p, at, 22.0, "volver", back, None);
        if resp.hovered() {
            fill(ui, at, 22.0, p.peer_slot);
        }
        icon(ui, glyph!("chevron-left"), pos2(at.left() + 18.0, foot), 20.0, p.on_peer);
        ui.painter().galley(pos2(at.left() + 32.0, foot - line.size().y / 2.0), line, p.on_peer);
        if resp.clicked() {
            acts.push(Act::Web(false));
        }
        let safe = galley(ui, TINY, t("La imagen va directa del móvil a este PC. Sin cuentas, sin cookies y sin estadísticas.", "The picture goes straight from the phone to this PC. No accounts, no cookies and no statistics."), p.sub, 460.0);
        if r.bottom() + 20.0 + safe.size().y < at.top() {
            ui.painter().galley(pos2(main.left(), r.bottom() + 20.0), safe, p.sub);
        }

        fill(ui, side, 28.0, p.brand_screen);
        let (x, w) = (side.left() + 32.0, side.width() - 64.0);
        let (title, note) = if door.allowed == Some(false) {
            (t("Windows no deja entrar al móvil", "Windows is keeping the phone out"), t("Abre los permisos, pulsa «Cambiar la configuración» y marca Reflex Webcam con sus casillas de red.", "Open the permissions, click “Change settings” and tick Reflex Webcam and its network boxes."))
        } else if door.qr.is_none() {
            (t("Este PC no tiene red", "This PC has no network"), t("Conéctalo al mismo wifi que el móvil. El QR saldrá solo.", "Connect it to the same Wi-Fi as the phone. The QR code will show up on its own."))
        } else {
            (t("Apunta aquí con el móvil", "Point your phone here"), t("Este QR sirve una vez. Se renueva solo.", "This QR code works once. It renews on its own."))
        };
        let top = text(ui, pos2(x, side.top() + 32.0), NOTICE, title, p.on_brand, w);
        let top = text(ui, pos2(x, top + 4.0), BODY, note, p.on_brand_soft, w);
        let wait = side.bottom() - 32.0 - 11.0;
        if door.allowed == Some(false) {
            let name = t("Abrir los permisos", "Open the permissions");
            if pill(ui, p, Rect::from_min_size(pos2(x, top + 24.0), vec2(pill_width(ui, name), 44.0)), name, p.on_brand, p.brand_screen) {
                acts.push(Act::Firewall);
            }
        } else {
            let mut low = wait - 11.0;
            if door.allowed.is_none() && door.qr.is_some() {
                let ask = galley(ui, SMALL, t("Si Windows te pregunta, pulsa «Permitir»: sin eso el móvil no puede entrar.", "If Windows asks, click “Allow”: otherwise the phone cannot get in."), p.on_brand, w);
                low -= 16.0 + ask.size().y;
                ui.painter().galley(pos2(x, low), ask, p.on_brand);
            }
            if let Some((_, tex)) = &self.qr {
                let room = Rect::from_min_max(pos2(x, top + 20.0), pos2(x + w, low - 20.0));
                let card = Rect::from_center_size(room.center(), egui::Vec2::splat(room.width().min(room.height())));
                fill(ui, card, 20.0, Color32::WHITE);
                // Cada cuadrito, los mismos puntos de pantalla: si no, el móvil tarda más en leerlo.
                let (n, scale) = (tex.size()[0] as f32, ui.ctx().pixels_per_point());
                let dot = ((card.width() * scale / n).floor() / scale).max(1.0 / scale);
                let r = Rect::from_center_size(card.center(), egui::Vec2::splat(n * dot));
                let r = r.translate(vec2((r.left() * scale).round() / scale - r.left(), (r.top() * scale).round() / scale - r.top()));
                egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), r.size())).paint_at(ui, r);
            }
            let name = if door.entered { t("Ya está aquí. Conectando…", "Here it is. Connecting…") } else { t("Esperando al móvil…", "Waiting for the phone…") };
            spinner(ui, pos2(x + 9.0, wait), 18.0, 2.5, p.on_brand_soft);
            label(ui, pos2(x + 28.0, wait), Align2::LEFT_CENTER, BODY_MEDIUM, name, p.on_brand_soft);
        }
    }
}

/// «Abre la app en el móvil»: el móvil dibujado con la lista en la que se elige este PC.
fn pick_pc(ui: &Ui, p: &Palette, side: Rect, first: bool, pc: &str) {
    let (x, w) = (side.left() + 32.0, side.width() - 64.0);
    let (title, note) = if first {
        (t("Abre la app en el móvil", "Open the app on your phone"), t("Y elige este PC en la lista. Solo la primera vez.", "And choose this PC in the list. Only the first time."))
    } else {
        (t("¿Un móvil nuevo?", "A new phone?"), t("Abre en él la app Reflex Webcam y elige este PC.", "Open the Reflex Webcam app on it and choose this PC."))
    };
    let y = text(ui, pos2(x, side.top() + 32.0), NOTICE, title, p.on_brand, w);
    let y = text(ui, pos2(x, y + 4.0), BODY, note, p.on_brand_soft, w) + 24.0;
    let wait = side.bottom() - 32.0 - 11.0;
    let phone = Rect::from_min_max(pos2(side.center().x - 150.0, y), pos2(side.center().x + 150.0, wait - 11.0 - 24.0));
    let (blue, white) = (hex(0x001489), Color32::WHITE);
    ui.painter().rect_filled(phone, CornerRadius::same(52), p.ice);
    ui.painter().circle_filled(pos2(phone.center().x, phone.top() + 29.0), 9.0, blue);
    let y = text(ui, phone.min + vec2(24.0, 62.0), Style(Face::Semi, 20.0, 1.25, -0.02), t("¿Qué PC necesita cámara?", "Which PC needs a camera?"), blue, 220.0) + 12.0;
    let row = Rect::from_min_size(pos2(phone.left() + 14.0, y), vec2(272.0, 76.0));
    fill(ui, row, 20.0, blue);
    // Un nombre largo se encoge hasta que cabe.
    let size = (22.0 * 200.0 / galley(ui, NOTICE, pc, white, f32::INFINITY).size().x).clamp(13.0, 22.0);
    label(ui, pos2(row.left() + 20.0, row.center().y), Align2::LEFT_CENTER, Style(Face::Semi, size, 1.2, -0.025), pc, white);
    icon(ui, glyph!("chevron-right"), pos2(row.right() - 28.0, row.center().y), 20.0, white);
    fill(ui, row.translate(vec2(0.0, 84.0)), 20.0, Color32::from_white_alpha(140));
    spinner(ui, pos2(x + 9.0, wait), 18.0, 2.5, p.on_brand_soft);
    label(ui, pos2(x + 28.0, wait), Align2::LEFT_CENTER, BODY_MEDIUM, t("Buscando móviles…", "Looking for phones…"), p.on_brand_soft);
}

/// «La cámara está sin activar», con su botón.
fn inactive(ui: &Ui, p: &Palette, r: Rect) -> bool {
    fill(ui, r, 28.0, p.band);
    let c = r.center().y;
    egui::Image::new(egui::include_image!("../../assets/webcam/reflex-webcam.svg")).paint_at(ui, Rect::from_center_size(pos2(r.left() + 48.0, c), vec2(56.0, 56.0)));
    let (name, x) = (t("Activar", "Turn on"), r.left() + 20.0 + 56.0 + 18.0);
    let w = pill_width(ui, name);
    let y = text(ui, pos2(x, c - 23.5), SECTION, t("La cámara está sin activar", "The camera is not turned on"), p.on_peer, r.right() - x - w - 38.0);
    text(ui, pos2(x, y), SMALL, t("Zoom y las demás apps no pueden ver tu móvil.", "Zoom and other apps cannot see your phone."), p.sub, r.right() - x - w - 38.0);
    pill(ui, p, Rect::from_center_size(pos2(r.right() - 20.0 - w / 2.0, c), vec2(w, 44.0)), name, p.action, p.plug_btn_ink)
}

/// Trozo de una imagen de forma `aspect` que llena `rect` sin deformarse.
fn cover(aspect: f32, rect: Rect) -> Rect {
    let r = rect.aspect_ratio();
    let (w, h) = if r > aspect { (1.0, aspect / r) } else { (r / aspect, 1.0) };
    Rect::from_center_size(pos2(0.5, 0.5), vec2(w, h))
}

#[derive(Clone, Copy, PartialEq)]
enum Tile {
    Ready,
    Busy,
    /// Guardado, pero sin enchufar.
    Far,
    /// No sirve como cámara.
    No,
}

/// Tarjeta de un móvil, con su parte de atrás.
#[allow(clippy::too_many_arguments)]
fn tile(ui: &Ui, p: &Palette, r: Rect, i: usize, kind: Tile, name: &str, info: &str, shape: Back, wireless: bool) -> bool {
    let (mut back, ink, glass, dark, hole) = match kind {
        Tile::Ready => (p.brand_screen, p.on_brand, p.ice, hex(0x001489), Color32::WHITE),
        Tile::Busy => (p.cap, p.on_cap, p.band, p.cap_ring, Color32::WHITE),
        Tile::Far => (p.peer_slot, p.on_peer, p.band, p.track_off, Color32::WHITE),
        Tile::No => (p.peer_slot, p.on_peer, p.band.gamma_multiply(0.45), p.track_off.gamma_multiply(0.45), Color32::WHITE.gamma_multiply(0.45)),
    };
    let mut clicked = false;
    if kind == Tile::Ready {
        let resp = press(ui, p, r, 20.0, ("movil", i), name, None);
        back = hover(&resp, back, ink);
        clicked = resp.clicked();
    }
    fill(ui, r, 20.0, back);
    match kind {
        Tile::Busy => spinner(ui, r.min + vec2(27.0, 27.0), 18.0, 2.5, ink),
        Tile::Ready | Tile::No => icon(ui, if wireless { glyph!("wifi") } else { glyph!("usb") }, r.min + vec2(29.0, 29.0), 22.0, ink),
        Tile::Far => {}
    }
    let body = Rect::from_min_size(pos2(r.right() - 18.0 - 92.0, r.top() + 20.0), vec2(92.0, 138.0));
    shape.paint(ui, body, glass, dark, hole);
    let x = r.left() + 18.0;
    let w = r.width() - 30.0;
    let info = galley(ui, SMALL, info, ink.gamma_multiply(0.86), w);
    let y = r.bottom() - 18.0 - info.size().y;
    ui.painter().galley(pos2(x, y), info, ink);
    let name = galley(ui, PHONE, name, ink, w);
    let y = y - name.size().y;
    ui.painter().galley(pos2(x, y), name, ink);
    clicked
}

fn steps(ui: &Ui, p: &Palette, side: Rect) {
    let (x, w) = (side.left() + 32.0, side.width() - 64.0);
    let mut y = text(ui, pos2(x, side.top() + 32.0), NOTICE, t("Enchufa tu Android", "Plug in your Android"), p.on_brand, w);
    y = text_balanced(ui, pos2(x, y + 4.0), BODY, t("Prepáralo una vez. Necesita Android 12 o posterior.", "Set it up once. It needs Android 12 or later."), p.on_brand_soft, w) + 22.0;
    let all = [
        (glyph!("phone"), t("Activa el modo desarrollador", "Turn on developer mode"), t("Busca «Número de compilación» en los Ajustes del móvil y tócalo 7 veces", "Find “Build number” in the phone Settings and tap it 7 times")),
        (glyph!("sliders"), t("Activa «Depuración USB»", "Turn on “USB debugging”"), t("Está dentro de Opciones de desarrollador", "It is inside Developer options")),
        (glyph!("usb"), t("Enchufa el móvil a este PC", "Plug the phone into this PC"), t("Con un cable que también sirva para pasar archivos", "With a cable that can also transfer files")),
        (glyph!("shield-check"), t("Acepta el aviso en el móvil", "Accept the prompt on the phone"), t("Marca «Permitir siempre» y no volverá a salir", "Tick “Always allow” and it will not ask again")),
    ];
    // Con la ventana baja, los pasos se aprietan antes de pisar la línea de espera.
    let h = ((side.bottom() - 80.0 - y - 24.0) / 4.0).clamp(80.0, 104.0);
    for (image, title, note) in all {
        let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
        fill(ui, r, 20.0, p.step);
        icon(ui, image, pos2(r.left() + 34.0, r.center().y), 28.0, p.on_brand);
        let note = balanced(ui, Style(Face::Text, 14.0, 1.35, 0.0), note, p.on_brand_soft, w - 84.0);
        let top = r.center().y - (21.0 + 3.0 + note.size().y) / 2.0;
        text(ui, pos2(r.left() + 64.0, top), STEP, title, p.on_brand, w - 84.0);
        ui.painter().galley(pos2(r.left() + 64.0, top + 24.0), note, p.on_brand_soft);
        y += h + 8.0;
    }
}

/// «Mira la pantalla del móvil»: el aviso de Android que hay que aceptar.
fn accept(ui: &Ui, p: &Palette, side: Rect, name: &str) {
    let (x, w) = (side.left() + 32.0, side.width() - 64.0);
    let mut y = text(ui, pos2(x, side.top() + 32.0), NOTICE, t("Mira la pantalla del móvil", "Look at the phone screen"), p.on_brand, w);
    let note = if name.is_empty() {
        t("Acepta este aviso en el móvil. Si no sale, desenchufa el cable y vuelve a enchufarlo.", "Accept this prompt on the phone. If it does not show, unplug the cable and plug it in again.").to_string()
    } else {
        tf!("Acepta este aviso en el {name}. Si no sale, desenchufa el cable y vuelve a enchufarlo.", "Accept this prompt on the {name}. If it does not show, unplug the cable and plug it in again.")
    };
    y = text_balanced(ui, pos2(x, y + 4.0), BODY, &note, p.on_brand_soft, w) + 28.0;
    let phone = Rect::from_min_max(pos2(side.left() + 62.0, y), pos2(side.left() + 362.0, side.bottom()));
    ui.painter().rect_filled(phone, CornerRadius { nw: 52, ne: 52, sw: 0, se: 0 }, p.ice);
    ui.painter().circle_filled(pos2(phone.center().x, phone.top() + 29.0), 9.0, hex(0x001489));
    let (ink, blue) = (hex(0x0B0E1A), hex(0x001489));
    let title = galley(ui, Style(Face::Semi, 20.0, 1.25, -0.02), t("¿Permitir depuración USB?", "Allow USB debugging?"), ink, 228.0);
    let line = balanced(ui, Style(Face::Text, 14.0, 1.35, 0.0), t("Permitir siempre desde este ordenador", "Always allow from this computer"), ink, 196.0);
    let (th, lh) = (title.size().y, line.size().y.max(22.0));
    let card = Rect::from_min_size(pos2(phone.left() + 16.0, phone.top() + 104.0), vec2(268.0, 22.0 + th + 16.0 + lh + 16.0 + 42.0 + 12.0));
    fill(ui, card, 26.0, Color32::WHITE);
    ui.painter().galley(card.min + vec2(20.0, 22.0), title, ink);
    let y = card.top() + 22.0 + th + 16.0;
    let check = Rect::from_min_size(pos2(card.left() + 20.0, y + (lh - 22.0) / 2.0), vec2(22.0, 22.0));
    fill(ui, check, 6.0, blue);
    icon(ui, glyph!("check"), check.center(), 15.0, Color32::WHITE);
    let offset = (lh - line.size().y) / 2.0;
    ui.painter().galley(pos2(card.left() + 52.0, y + offset), line, ink);
    let y = card.bottom() - 12.0 - 21.0;
    let yes = label(ui, pos2(card.right() - 26.0, y), Align2::RIGHT_CENTER, BODY_SEMI, t("Permitir", "Allow"), blue);
    label(ui, pos2(yes.left() - 22.0, y), Align2::RIGHT_CENTER, BODY_SEMI, t("Cancelar", "Cancel"), hex(0x4A5170));
}

fn getting(ui: &Ui, p: &Palette, area: Rect, done: f32) {
    let w = 412.0_f32.min(area.width() - 48.0);
    let x = area.center().x - w / 2.0;
    let note = galley(ui, BODY, t("Se descargan dos componentes, unos pocos MB. Solo pasa la primera vez.", "Two components are downloading, a few MB. This only happens the first time."), p.on_cap, w);
    let h = 29.0 + 6.0 + note.size().y + 26.0 + 23.0;
    let y = area.center().y - h / 2.0;
    text(ui, pos2(x, y), NOTICE, t("Preparando la conexión por cable", "Getting the cable connection ready"), p.on_cap, w);
    let bottom = y + 35.0 + note.size().y;
    ui.painter().galley(pos2(x, y + 35.0), note, p.on_cap);
    let said = label(ui, pos2(x + w, bottom + 26.0 + 11.0), Align2::RIGHT_CENTER, BODY_SEMI, &tf!("{:.0} %", "{:.0}%", done * 100.0), p.on_cap);
    let track = Rect::from_min_max(pos2(x, said.center().y - 5.0), pos2(said.left() - 14.0, said.center().y + 5.0));
    fill(ui, track, 5.0, p.peer);
    let full = Rect::from_min_size(track.min, vec2((track.width() * done).max(10.0), 10.0));
    fill(ui, full, 5.0, p.brand);
}

fn offline(ui: &Ui, p: &Palette, area: Rect) -> bool {
    let w = 412.0_f32.min(area.width() - 48.0);
    let x = area.center().x - w / 2.0;
    let note = galley(ui, BODY, t("Faltan dos componentes para usar el móvil por cable. Revisa que este PC tenga internet y reinténtalo.", "Two components are missing to use the phone by cable. Check that this PC is online and try again."), p.on_cap, w);
    let h = 36.0 + 16.0 + 29.0 + 6.0 + note.size().y + 24.0 + 44.0;
    let mut y = area.center().y - h / 2.0;
    icon(ui, glyph!("wifi-off"), pos2(x + 18.0, y + 18.0), 36.0, p.on_cap);
    y += 52.0;
    text(ui, pos2(x, y), NOTICE, t("No se ha podido descargar", "The download failed"), p.on_cap, w);
    y += 35.0;
    let end = y + note.size().y + 24.0;
    ui.painter().galley(pos2(x, y), note, p.on_cap);
    let name = t("Reintentar", "Try again");
    pill(ui, p, Rect::from_min_size(pos2(x, end), vec2(pill_width(ui, name), 44.0)), name, p.action, p.plug_btn_ink)
}

impl WebcamApp {
    fn live_screen(&self, ui: &Ui, p: &Palette, body: Rect, live: &Live, acts: &mut Vec<Act>) {
        let side = Rect::from_min_max(pos2(body.right() - 12.0 - 336.0, body.top()), body.max - vec2(12.0, 12.0));
        let left = Rect::from_min_max(pos2(body.left() + 12.0, body.top()), pos2(side.left() - 12.0, side.bottom()));
        // El visor es 16:9 y deja sitio abajo para los mandos.
        let h = (left.width() * 9.0 / 16.0).min(left.height() - 12.0 - 200.0);
        let finder = Rect::from_min_size(left.min, vec2(left.width(), h));
        let below = Rect::from_min_max(pos2(left.left(), finder.bottom() + 12.0), left.max);
        let lost = live.from.is_some() || matches!(live.status, Status::Unplugged | Status::Retrying);
        let seen = live.seen.as_ref().filter(|_| !live.covered && !lost && live.status == Status::Live);

        if live.covered && !lost {
            fill(ui, finder, 28.0, p.cap);
            covered(ui, p, finder);
        } else {
            let edge = if lost { p.peer_slot } else if self.camera_missing() { p.cap } else if seen.is_some() { p.onair } else { p.brand_screen };
            fill(ui, finder, 28.0, edge);
            let inner = finder.shrink(8.0);
            let shape = 16.0 / 9.0;
            // El marco se come unos píxeles y la forma ya no es 16:9 justa: se llena recortando ese pelo. Si la ventana es
            // muy ancha no se recorta más: la imagen entera, centrada.
            let near = (inner.aspect_ratio() / shape - 1.0).abs() < 0.03;
            let picture = if near { inner } else { Rect::from_center_size(inner.center(), vec2(inner.height() * shape, inner.height())) };
            let whole = cover(shape, picture);
            match (lost, &self.lost, &self.preview) {
                (true, Some((_, tex)), _) => {
                    egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).uv(whole).corner_radius(20).tint(Color32::WHITE.gamma_multiply(0.35)).paint_at(ui, picture);
                }
                (false, _, Some((_, tex))) => {
                    egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).uv(whole).corner_radius(20).paint_at(ui, picture);
                }
                _ => {
                    if !lost {
                        spinner(ui, inner.center(), 28.0, 3.0, p.on_brand);
                    }
                }
            }
            if !lost && self.preview.is_some() && ui.rect_contains_pointer(picture) {
                wheel(ui, live, acts);
            }
            if !lost && live.zoom > MOVABLE && self.preview.is_some() {
                let resp = ui.interact(picture, ui.scope_id().with("mover"), Sense::click_and_drag());
                let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
                if resp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    let by = resp.drag_delta();
                    // De pie, la imagen solo ocupa el centro.
                    let wide = if live.pose.quarters % 2 == 1 { picture.height() * 9.0 / 16.0 } else { picture.width() };
                    let (x, y) = live.pose.undo((-2.0 * by.x / wide / live.zoom, -2.0 * by.y / picture.height() / live.zoom));
                    if by != egui::Vec2::ZERO {
                        acts.push(Act::Move(x, y));
                    }
                } else if resp.double_clicked() && self.out.aim().moved {
                    acts.push(Act::Center);
                }
            }
            if lost {
                gone(ui, p, finder, live, self.watcher(live));
            }
        }
        let tools_left = self.lenses(ui, p, below, live, acts);
        tools(ui, p, Rect::from_min_max(pos2(tools_left, below.top()), below.max), live, acts);
        self.side(ui, p, side, live, seen, lost, acts);
    }

    /// El programa que tiene abierta la cámara, para nombrarlo aunque ahora vea la tapa.
    fn watcher(&self, live: &Live) -> Option<String> {
        live.seen.as_ref().map(|s| s.by.clone().unwrap_or_default())
    }

    #[allow(clippy::too_many_arguments)]
    fn side(&self, ui: &Ui, p: &Palette, side: Rect, live: &Live, seen: Option<&SeenBy>, lost: bool, acts: &mut Vec<Act>) {
        // Conectado, pero con la cámara sin activar.
        let idle = self.camera_missing() && !live.covered && !lost;
        let quiet = live.covered || lost || idle;
        let (back, skin) = if quiet {
            (p.cap, Skin::capped(p))
        } else if seen.is_some() {
            (p.onair, Skin::green(p))
        } else {
            (p.brand_screen, Skin::blue(p))
        };
        let ink = skin.ink;
        fill(ui, side, 28.0, back);
        let (x, w) = (side.left() + 26.0, side.width() - 52.0);
        icon(ui, glyph!("phone"), pos2(x + 10.0, side.top() + 28.0 + 20.0), 20.0, ink);
        let y = text(ui, pos2(x + 32.0, side.top() + 28.0), NAME, &live.name, ink, w - 32.0);
        let link = match live.battery {
            _ if live.from.is_some() => t("Conectando…", "Connecting…").into(),
            _ if live.web && lost => t("Sin imagen", "No picture").into(),
            _ if live.web => t("Por wifi, desde la página", "Over Wi-Fi, from the page").into(),
            _ if lost => t("Sin conexión", "Not connected").to_string(),
            Some(n) if live.wireless => tf!("Wifi, batería al {n} %", "Wi-Fi, battery at {n}%"),
            None if live.wireless => t("Wifi", "Wi-Fi").into(),
            Some(n) => tf!("USB, batería al {n} %", "USB, battery at {n}%"),
            None => "USB".into(),
        };
        let y = text(ui, pos2(x + 32.0, y), Style(Face::Text, 14.0, 1.35, 0.0), &link, ink, w - 32.0) + 26.0;

        let tall = live.pose.quarters % 2 == 1;
        let (state, note) = match (live.status, seen) {
            _ if live.from.is_some() => {
                let before = live.from.as_deref().unwrap_or_default();
                (
                    t("Cambiando de móvil", "Switching phones").to_string(),
                    tf!("El {before} se queda libre. Puedes volver a él cuando quieras.", "The {before} is released. You can go back to it whenever you like."),
                )
            }
            (Status::Retrying, _) if live.web => (t("En pausa", "Paused").into(), t("Si has cerrado la página, escanea el QR otra vez.", "If you closed the page, scan the QR code again.").into()),
            (Status::Unplugged, _) => (
                t("Revisa el cable", "Check the cable").to_string(),
                t("Enchufa otra vez el móvil. Si se suelta a menudo, prueba con otro cable u otro puerto USB.", "Plug the phone in again. If it keeps coming loose, try another cable or USB port.").to_string(),
            ),
            (Status::Retrying, _) => (
                t("Reconectando", "Reconnecting").into(),
                t("Si no vuelve, desbloquea el móvil y cierra la app que esté usando su cámara.", "If it does not come back, unlock the phone and close any app using its camera.").into(),
            ),
            _ if live.covered => (
                t("Nadie te ve", "Nobody sees you").into(),
                match self.watcher(live) {
                    Some(app) if !app.is_empty() => tf!("{app} ve la tapa hasta que la quites. Tu micrófono sigue abierto.", "{app} sees the cover until you lift it. Your microphone stays open."),
                    Some(_) => t("Los demás ven la tapa hasta que la quites. Tu micrófono sigue abierto.", "Others see the cover until you lift it. Your microphone stays open.").into(),
                    None => t("Si alguna app abre la cámara, verá la tapa hasta que la quites.", "If an app opens the camera, it will see the cover until you lift it.").into(),
                },
            ),
            _ if idle => (
                t("Solo te ves tú", "Only you can see it").into(),
                t("Zoom y las demás apps no verán tu móvil hasta que actives la cámara en este PC.", "Zoom and other apps will not see your phone until you turn on the camera on this PC.").into(),
            ),
            (_, Some(s)) => (
                match &s.by {
                    Some(app) => tf!("{app} te está viendo", "{app} can see you"),
                    None => t("Te están viendo", "You are being seen").into(),
                },
                since(s.minutes, s.height),
            ),
            _ if tall => (t("En vertical", "Portrait").into(), t("Va bien para directos y vídeos cortos. En las llamadas saldrán bandas a los lados.", "Good for live streams and short videos. Calls will show bands on the sides.").into()),
            _ => (
                t("Lista para usar", "Ready to use").into(),
                t("Elige «Reflex Webcam» como cámara en Zoom, Discord u OBS. Aún no te ve nadie.", "Pick “Reflex Webcam” as the camera in Zoom, Discord or OBS. Nobody sees you yet.").into(),
            ),
        };
        let y = text_balanced(ui, pos2(x, y), STATE, &state, ink, w);
        let y = text(ui, pos2(x, y + 12.0), BODY, &note, ink, w);
        // Otro móvil enchufado: cambiar está a un clic. En una ventana baja no cabe y no se enseña.
        if let Some(other) = live.other.as_ref().filter(|_| !lost && y + 116.0 < side.bottom() - 250.0) {
            text(ui, pos2(x, y + 28.0), BODY_MEDIUM, t("También está enchufado", "Also plugged in"), ink, w);
            let r = Rect::from_min_size(pos2(x, y + 60.0), vec2(w, 56.0));
            let back = if quiet { p.peer } else if seen.is_some() { p.onair_ghost } else { p.on_brand_ghost };
            let resp = press(ui, p, r, 18.0, "cambiar", &tf!("Cambiar al {}", "Switch to the {}", other.name), None);
            fill(ui, r, 18.0, back);
            if resp.hovered() {
                fill(ui, r, 18.0, ink.gamma_multiply(0.08));
            }
            icon(ui, glyph!("phone"), pos2(r.left() + 28.0, r.center().y), 20.0, ink);
            label(ui, pos2(r.left() + 50.0, r.center().y), Align2::LEFT_CENTER, BODY_SEMI, &other.name, ink);
            label(ui, pos2(r.right() - 18.0, r.center().y), Align2::RIGHT_CENTER, BODY_SEMI, t("Cambiar", "Switch"), ink);
            if resp.clicked() {
                acts.push(Act::Use(other.clone()));
            }
        }

        // De abajo arriba: botones, imágenes por segundo y calidad.
        let y = side.bottom() - 24.0 - 44.0;
        let leave = t("Desconectar", "Disconnect");
        let (leave_back, leave_ink) = if quiet { (p.peer, p.on_cap) } else if seen.is_some() { (p.onair_ghost, p.on_onair) } else { (p.on_brand_ghost, p.on_brand) };
        if lost && live.web {
            let half = (w - 10.0) / 2.0;
            if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(half, 44.0)), t("Ver el QR", "Show the QR"), p.action, p.plug_btn_ink) {
                acts.push(Act::Web(true));
            }
            if pill(ui, p, Rect::from_min_size(pos2(x + half + 10.0, y), vec2(half, 44.0)), leave, leave_back, leave_ink) {
                acts.push(Act::Leave);
            }
        } else if lost {
            let changing = live.from.is_some();
            let name = if changing { t("Cancelar", "Cancel") } else { leave };
            if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(w, 44.0)), name, leave_back, leave_ink) {
                acts.push(if changing { Act::Back } else { Act::Leave });
            }
        } else if idle {
            let name = t("Activar la cámara", "Turn on the camera");
            let first = (pill_width(ui, name) - 20.0).max((w - 10.0) / 2.0);
            if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(first, 44.0)), name, p.action, p.plug_btn_ink) {
                acts.push(Act::Setup(false));
            }
            if pill(ui, p, Rect::from_min_size(pos2(x + first + 10.0, y), vec2(w - first - 10.0, 44.0)), leave, leave_back, leave_ink) {
                acts.push(Act::Leave);
            }
        } else {
            let half = (w - 10.0) / 2.0;
            let name = if live.covered { t("Destapar", "Uncover") } else { t("Tapar", "Cover") };
            let (b, i) = if live.covered { (p.action, p.plug_btn_ink) } else if seen.is_some() { (p.on_onair, p.onair) } else { (p.on_brand, p.brand_screen) };
            if pill(ui, p, Rect::from_min_size(pos2(x, y), vec2(half, 44.0)), name, b, i) {
                acts.push(Act::Cover(!live.covered));
            }
            if pill(ui, p, Rect::from_min_size(pos2(x + half + 10.0, y), vec2(half, 44.0)), leave, leave_back, leave_ink) {
                acts.push(Act::Leave);
            }
        }
        if live.web {
            return; // la calidad la elige el navegador
        }
        let mut y = y - 20.0;
        let lens = live.lenses.iter().find(|l| l.front == live.want.front);
        if lens.is_some_and(|l| l.fps.contains(&60)) {
            let name = t("60 imágenes por segundo", "60 frames per second");
            label(ui, pos2(x, y - 24.0), Align2::LEFT_CENTER, BODY_MEDIUM, name, ink);
            if toggle(ui, p, &skin, pos2(x + w, y - 24.0), name, live.want.fps == 60) {
                acts.push(Act::Want(Want { fps: if live.want.fps == 60 { 30 } else { 60 }, ..live.want }));
            }
            y -= 48.0 + 12.0;
        }
        let track = Rect::from_min_size(pos2(x, y - 44.0), vec2(w, 44.0));
        let part = (w - 8.0 - 2.0) / 2.0;
        if let Some(i) = segments(ui, p, &skin, track, &["720p", "1080p"], usize::from(live.want.height != 720), &[part, part]) {
            acts.push(Act::Want(Want { height: [720, 1080][i], ..live.want }));
        }
        text(ui, pos2(x, track.top() - 23.0), BODY_MEDIUM, t("Calidad", "Quality"), ink, w);
    }

    /// Lentes y zoom. Devuelve dónde empiezan las herramientas.
    fn lenses(&self, ui: &Ui, p: &Palette, below: Rect, live: &Live, acts: &mut Vec<Act>) -> f32 {
        let (low, high) = live.lenses.iter().find(|l| l.front == live.want.front).map_or((1.0, 1.0), |l| l.zoom);
        if high <= low {
            return below.left(); // esta cámara no tiene zoom: no se enseña
        }
        let board = Rect::from_min_size(below.min, vec2(410.0, below.height()));
        fill(ui, board, 28.0, p.band);
        let mut marks: Vec<f32> = [1.0, 2.0, 5.0].into_iter().filter(|m| (low..=high).contains(m)).collect();
        if low < 0.95 {
            marks.insert(0, low);
        }
        let inner = Rect::from_center_size(board.center(), vec2(370.0, 72.0 + 18.0 + 34.0 + 10.0 + 18.0));
        // Encendida la última lente a la que se ha llegado.
        let on = marks.iter().rposition(|m| live.zoom >= m * 0.97).unwrap_or(0);
        let widths: Vec<f32> = marks.iter().map(|m| lens_width(ui, *m)).collect();
        let gap = if marks.len() > 1 { (370.0 - widths.iter().sum::<f32>()) / (marks.len() - 1) as f32 } else { 0.0 };
        let mut x = inner.left();
        for (i, (mark, w)) in marks.iter().zip(&widths).enumerate() {
            let r = Rect::from_min_size(pos2(x, inner.top()), vec2(*w, 72.0));
            x += w + gap;
            let number = decimal(*mark);
            let resp = press(ui, p, r, 36.0, ("lente", i), &format!("{number}×"), Some(i == on));
            let ink = if i == on { p.plug_btn_ink } else { p.on_peer };
            if i == on {
                fill(ui, r, 36.0, p.action);
            } else if resp.hovered() {
                fill(ui, r, 36.0, p.well);
            }
            let (big, small) = (galley(ui, LENS, &number, ink, f32::INFINITY), galley(ui, TIMES, "×", ink, f32::INFINITY));
            let left = r.center().x - (big.size().x + small.size().x) / 2.0;
            let base = r.center().y - big.size().y / 2.0;
            let after = left + big.size().x;
            // La «×» se apoya en la misma línea que el número.
            let drop = big.rows[0].glyphs.first().map_or(0.0, |g| g.pos.y) - small.rows[0].glyphs.first().map_or(0.0, |g| g.pos.y);
            ui.painter().galley(pos2(left, base), big, ink);
            ui.painter().galley(pos2(after, base + drop), small, ink);
            if resp.clicked() {
                acts.push(Act::Zoom(*mark));
            }
        }
        // La regla: de un extremo al otro del zoom, en pasos iguales a la vista.
        let ruler = Rect::from_min_size(pos2(inner.left(), inner.top() + 90.0), vec2(370.0, 34.0));
        for i in 0..=60 {
            let x = ruler.left() + 4.0 + i as f32 * 6.0;
            let long = i % 10 == 0;
            let (top, h) = if long { (0.0, 26.0) } else { (10.0, 14.0) };
            fill(ui, Rect::from_min_size(pos2(x, ruler.top() + top), vec2(2.0, h)), 1.0, p.on_peer.gamma_multiply(if long { 1.0 } else { 0.45 }));
        }
        let span = (high / low).ln();
        let at = ruler.left() + 5.0 + 360.0 * ((live.zoom / low).ln() / span).clamp(0.0, 1.0);
        fill(ui, Rect::from_min_size(pos2(at - 3.5, ruler.top()), vec2(7.0, 34.0)), 3.0, p.brand_bright);
        let resp = ui.interact(ruler, ui.scope_id().with("regla"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(live.zoom), "Zoom"));
        if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
            acts.push(Act::Zoom(low * (((at.x - ruler.left() - 5.0) / 360.0).clamp(0.0, 1.0) * span).exp()));
        } else if resp.hovered() {
            wheel(ui, live, acts);
        }
        text(ui, pos2(inner.left(), ruler.bottom() + 10.0), DATA, &format!("Zoom {}×", decimal(live.zoom)), p.on_peer, 200.0);
        board.right() + 12.0
    }
}

/// Zoom con la rueda.
fn wheel(ui: &Ui, live: &Live, acts: &mut Vec<Act>) {
    let id = ui.scope_id().with("rueda");
    let turned = ui.input(|i| i.smooth_scroll_delta.y);
    let (steps, rest) = wheel_steps(ui.data(|d| d.get_temp(id).unwrap_or(0.0)), turned);
    ui.data_mut(|d| d.insert_temp(id, rest));
    if steps != 0 {
        acts.push(Act::Zoom(live.zoom * cable::STEP.powi(steps)));
    }
}

/// Pasos de zoom que tocan y lo que sobra. El móvil no entiende menos de un paso, así que lo que falta se guarda.
fn wheel_steps(kept: f32, turned: f32) -> (i32, f32) {
    // Al cambiar de sentido no se arrastra lo de antes.
    let sum = if kept * turned < 0.0 { turned } else { kept + turned };
    let steps = (sum / 10.0) as i32;
    (steps, sum - steps as f32 * 10.0)
}

/// Desde qué zoom se puede mover la imagen.
const MOVABLE: f32 = 1.03;

const LENS: Style = Style(Face::Bold, 30.0, 1.0, -0.04);
const TIMES: Style = Style(Face::Semi, 16.0, 1.0, 0.0);

fn lens_width(ui: &Ui, mark: f32) -> f32 {
    let w = |s: Style, t: &str| galley(ui, s, t, Color32::BLACK, f32::INFINITY).size().x;
    (w(LENS, &decimal(mark)) + w(TIMES, "×") + 24.0).max(72.0)
}

/// Un decimal como mucho, con la coma o el punto del idioma.
fn decimal(v: f32) -> String {
    let v = (v * 10.0).round() / 10.0;
    let s = if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    if i18n::english() { s } else { s.replace('.', ",") }
}

fn since(minutes: u64, height: u32) -> String {
    match minutes {
        0 => tf!("Acaba de empezar, a {height}p.", "Just started, at {height}p."),
        1 => tf!("Desde hace 1 minuto, a {height}p.", "For 1 minute, at {height}p."),
        2..60 => tf!("Desde hace {minutes} minutos, a {height}p.", "For {minutes} minutes, at {height}p."),
        _ => {
            let (h, m) = (minutes / 60, minutes % 60);
            tf!("Desde hace {h} h {m} min, a {height}p.", "For {h} h {m} min, at {height}p.")
        }
    }
}

fn covered(ui: &Ui, p: &Palette, finder: Rect) {
    let h = 168.0 + 22.0 + 29.0 + 23.0;
    let (x, y) = (finder.center().x, finder.center().y - h / 2.0);
    let c = pos2(x, y + 84.0);
    ui.painter().circle_stroke(c, 75.0, Stroke::new(18.0, p.cap_ring));
    fill(ui, Rect::from_center_size(c, vec2(76.0, 14.0)), 7.0, p.on_cap);
    label(ui, pos2(x, y + 190.0), Align2::CENTER_TOP, NOTICE, t("Cámara tapada", "Camera covered"), p.on_cap);
    label(ui, pos2(x, y + 219.0), Align2::CENTER_TOP, BODY, t("Los demás ven esta imagen", "Others see this picture"), p.on_cap);
}

/// La hoja que sale encima del visor cuando se pierde el móvil.
fn gone(ui: &Ui, p: &Palette, finder: Rect, live: &Live, watcher: Option<String>) {
    let name = &live.name;
    let cut = live.status == Status::Unplugged && live.from.is_none();
    let change = live.from.is_some();
    let title = if live.web { t("El móvil ha parado la cámara", "The phone stopped the camera").into() } else if change { tf!("Cambiando al {name}", "Switching to the {name}") } else if cut { tf!("Se ha soltado el {name}", "The {name} came unplugged") } else { tf!("Se ha cortado con el {name}", "Lost the {name}") };
    let mut note = if live.web { t("Pasa si se bloquea o sales de la página. Vuelve a ella y pulsa «Seguir».", "It happens if it locks or you leave the page. Go back to it and tap “Continue”.") } else if change { t("Tarda un momento.", "It takes a moment.") } else if cut { t("Vuelve a enchufarlo y seguirá solo.", "Plug it back in and it will carry on.") } else { t("Volverá en cuanto lo encontremos.", "It will come back as soon as we find it.") }.to_string();
    note += &match watcher {
        Some(app) if !app.is_empty() => tf!(" Mientras tanto, {app} ve la tapa.", " Meanwhile, {app} sees the cover."),
        Some(_) => t(" Mientras tanto, los demás ven la tapa.", " Meanwhile, others see the cover.").to_string(),
        None => String::new(),
    };
    let w = 460.0_f32.min(finder.width() - 48.0);
    let note = galley(ui, BODY, &note, p.sub, w - 64.0);
    let title = balanced(ui, NOTICE, &title, p.on_peer, w - 64.0);
    let h = 28.0 + 28.0 + 12.0 + title.size().y + 8.0 + note.size().y + 28.0;
    let r = Rect::from_center_size(finder.center(), vec2(w, h));
    float(ui, p, r, 28.0);
    let (x, y) = (r.left() + 32.0, r.top() + 28.0);
    if cut {
        icon(ui, glyph!("unplug"), pos2(x + 14.0, y + 14.0), 28.0, p.on_peer);
    } else {
        spinner(ui, pos2(x + 14.0, y + 14.0), 28.0, 3.0, p.on_peer);
    }
    let next = y + 40.0 + title.size().y + 8.0;
    ui.painter().galley(pos2(x, y + 40.0), title, p.on_peer);
    ui.painter().galley(pos2(x, next), note, p.sub);
}

/// Solo lo que esta cámara sabe hacer.
fn tools(ui: &Ui, p: &Palette, board: Rect, live: &Live, acts: &mut Vec<Act>) {
    fill(ui, board, 28.0, p.band);
    let front = live.want.front;
    let pose = live.pose;
    let mut all: Vec<(&str, egui::ImageSource<'static>, bool, Act)> = Vec::new();
    if live.lenses.iter().any(|l| l.front) && live.lenses.iter().any(|l| !l.front) {
        all.push((t("Frontal", "Front"), glyph!("switch-camera"), front, Act::Want(Want { front: !front, ..live.want })));
    }
    all.push((t("Girar", "Rotate"), glyph!("rotate"), pose.quarters != 0, Act::Pose(Pose { quarters: (pose.quarters + 1) % 4, ..pose })));
    all.push((t("Espejo", "Mirror"), glyph!("mirror"), pose.mirror, Act::Pose(Pose { mirror: !pose.mirror, ..pose })));
    if !front && !live.web {
        all.push((t("Linterna", "Torch"), glyph!("torch"), live.torch, Act::Torch(!live.torch)));
    }
    let inner = Rect::from_min_max(board.min + vec2(20.0, 16.0), board.max - vec2(20.0, 16.0));
    let columns = if all.len() == 3 { 3 } else { 2 };
    let rows = all.len().div_ceil(columns);
    let size = vec2((inner.width() - 8.0 * (columns - 1) as f32) / columns as f32, (inner.height() - 8.0 * (rows - 1) as f32) / rows as f32);
    for (i, (name, image, on, act)) in all.into_iter().enumerate() {
        let at = inner.min + vec2((i % columns) as f32 * (size.x + 8.0), (i / columns) as f32 * (size.y + 8.0));
        let r = Rect::from_min_size(at, size);
        let resp = press(ui, p, r, 18.0, ("herramienta", i), name, Some(on));
        let (back, ink) = if on { (p.action, p.plug_btn_ink) } else { (p.well, p.on_peer) };
        fill(ui, r, 18.0, hover(&resp, back, ink));
        icon(ui, image, pos2(r.left() + 24.0, r.center().y), 20.0, ink);
        label(ui, pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, SMALL_SEMI, name, ink);
        if resp.clicked() {
            acts.push(act);
        }
    }
}

impl WebcamApp {
    fn settings(&mut self, ui: &mut Ui, p: &Palette, body: Rect, page: Page, acts: &mut Vec<Act>) {
        let back_to = if page == Page::Phones { Page::Settings } else { Page::Main };
        let left = body.left() + 48.0;
        let head = pos2(left + 22.0, body.top() + 12.0 + 22.0);
        let round = Rect::from_center_size(head, vec2(44.0, 44.0));
        let back = press(ui, p, round, 22.0, "volver", t("Volver", "Back"), None);
        fill(ui, round, 22.0, hover(&back, p.peer_slot, p.on_peer));
        icon(ui, glyph!("chevron-left"), head, 20.0, p.on_peer);
        label(ui, pos2(left + 60.0, head.y), Align2::LEFT_CENTER, PAGE, if page == Page::Phones { t("Móviles guardados", "Saved phones") } else { t("Ajustes", "Settings") }, p.on_peer);
        if back.clicked() {
            acts.push(Act::Page(back_to));
        }
        let before = self.cfg.clone();
        let area = Rect::from_min_max(pos2(body.left(), body.top() + 70.0), body.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let origin = ui.cursor().min;
                let room = Rect::from_min_max(pos2(left, origin.y), pos2(body.right() - 48.0, area.bottom()));
                let end = if page == Page::Phones { self.saved(ui, p, room) } else { self.sections(ui, p, room, acts) };
                ui.allocate_space(vec2(area.width() - 20.0, end + 32.0 - origin.y));
            });
        });
        // Escape cierra antes el desplegable que esté abierto.
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            acts.push(Act::Page(back_to));
        }
        if self.cfg != before && self.demo.is_none() {
            self.cfg.save();
        }
    }

    fn sections(&mut self, ui: &Ui, p: &Palette, area: Rect, acts: &mut Vec<Act>) -> f32 {
        let skin = Skin::plain(p);
        let (x, right) = (area.left() + 236.0 + 32.0 + 24.0, area.right() - 24.0);
        let mut y = area.top();
        let panel = |ui: &Ui, y: f32, title: &str, rows: usize| {
            text(ui, pos2(area.left(), y + 18.0), SECTION, title, p.on_peer, 236.0);
            let h = rows as f32 * 58.0 + 8.0;
            fill(ui, Rect::from_min_max(pos2(area.left() + 268.0, y), pos2(area.right(), y + h)), 28.0, p.band);
            y + h + 12.0
        };
        // Centro vertical de la fila `i` de un panel que empieza en `y`.
        let row = |y: f32, i: usize| y + 4.0 + 58.0 * i as f32 + 29.0;
        let line = |ui: &Ui, c: f32, title: &str, note: &str| {
            if note.is_empty() {
                label(ui, pos2(x, c), Align2::LEFT_CENTER, BODY_SEMI, title, p.ink);
            } else {
                text(ui, pos2(x, c - 22.0), BODY_SEMI, title, p.ink, 560.0);
                text(ui, pos2(x, c + 1.0), SMALL, note, p.sub, 560.0);
            }
        };

        let next = panel(ui, y, t("Imagen", "Picture"), 2);
        let c = row(y, 0);
        line(ui, c, t("Calidad al conectar", "Quality on connect"), t("Más imágenes gastan más batería", "More frames use more battery"));
        let options = [(1080, 60), (1080, 30), (720, 60), (720, 30)];
        let on = options.iter().position(|o| *o == (self.cfg.height, self.cfg.fps)).unwrap_or(0);
        if let Some(i) = select(ui, p, pos2(right, c), "calidad", &["1080p, 60 fps", "1080p, 30 fps", "720p, 60 fps", "720p, 30 fps"], on) {
            (self.cfg.height, self.cfg.fps) = options[i];
        }
        let c = row(y, 1);
        let name = t("Empezar con la cámara tapada", "Start with the camera covered");
        line(ui, c, name, t("Nadie te ve hasta que la destapes", "Nobody sees you until you uncover it"));
        if toggle(ui, p, &skin, pos2(right, c), name, self.cfg.start_covered) {
            self.cfg.start_covered ^= true;
        }
        y = next;

        let next = panel(ui, y, t("Conexión", "Connection"), 2);
        let c = row(y, 0);
        let name = t("Conectar solo con mis móviles", "Connect to my phones on its own");
        line(ui, c, name, t("En cuanto abras la app en ellos o los enchufes", "As soon as you open the app on them or plug them in"));
        if toggle(ui, p, &skin, pos2(right, c), name, self.cfg.auto_connect) {
            self.cfg.auto_connect ^= true;
        }
        let c = row(y, 1);
        let names = self.cfg.phones.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ");
        line(ui, c, t("Móviles guardados", "Saved phones"), if names.is_empty() { t("Ninguno todavía", "None yet") } else { &names });
        if !names.is_empty() {
            let name = t("Gestionar", "Manage");
            let w = pill_width(ui, name);
            if pill(ui, p, Rect::from_min_size(pos2(right - w, c - 22.0), vec2(w, 44.0)), name, p.peer_slot, p.on_peer) {
                acts.push(Act::Page(Page::Phones));
            }
        }
        y = next;

        let next = panel(ui, y, "Reflex Webcam", 4);
        let c = row(y, 0);
        let off = self.camera_missing();
        let (note, name) = if off {
            (t("Sin activar. Zoom y las demás apps no la ven", "Not turned on. Zoom and other apps cannot see it"), t("Activar la cámara", "Turn on the camera"))
        } else {
            (t("Activada. Zoom y las demás apps la ven", "On. Zoom and other apps can see it"), t("Quitar la cámara", "Remove the camera"))
        };
        line(ui, c, t("Cámara en este PC", "Camera on this PC"), note);
        let w = pill_width(ui, name);
        if pill(ui, p, Rect::from_min_size(pos2(right - w, c - 22.0), vec2(w, 44.0)), name, p.peer_slot, p.on_peer) {
            acts.push(if off { Act::Setup(false) } else { Act::AskRemove(true) });
        }
        let c = row(y, 1);
        line(ui, c, t("Tema", "Theme"), "");
        let themes = [Theme::System, Theme::Light, Theme::Dark, Theme::Graphite];
        let names = [t("Sistema", "System"), t("Claro", "Light"), t("Oscuro", "Dark"), t("Grafito", "Graphite")];
        let on = themes.iter().position(|x| *x == self.cfg.theme).unwrap_or(0);
        let widths: Vec<f32> = names.iter().enumerate().map(|(i, n)| galley(ui, if i == on { SMALL_SEMI } else { SMALL_MEDIUM }, n, p.ink, f32::INFINITY).size().x + 28.0).collect();
        let w = widths.iter().sum::<f32>() + 6.0 + 8.0;
        if let Some(i) = segments(ui, p, &skin, Rect::from_min_size(pos2(right - w, c - 22.0), vec2(w, 44.0)), &names, on, &widths) {
            self.cfg.theme = themes[i];
        }
        let c = row(y, 2);
        line(ui, c, t("Idioma", "Language"), "");
        if let Some(i) = select(ui, p, pos2(right, c), "idioma", &["Español", "English"], usize::from(i18n::english())) {
            i18n::set([Lang::Es, Lang::En][i]);
        }
        let c = row(y, 3);
        let (note, button) = match self.updater.as_ref().map(Updater::stage) {
            Some(Stage::Available(new)) => (tf!("La {} está lista", "{} is ready", new.version), Some(if new.can_install() { t("Actualizar", "Update") } else { t("Descargar", "Download") })),
            Some(Stage::Downloading { version, progress }) => (tf!("Descargando la {version}: {} %", "Downloading {version}: {}%", (progress * 100.0) as u32), None),
            Some(Stage::Failed { error, .. }) => (tf!("No se pudo actualizar: {error}", "Update failed: {error}"), Some(t("Probar otra vez", "Try again"))),
            _ => (t("Libre, open source y sin marca de agua", "Free, open source and no watermark").into(), None),
        };
        line(ui, c, &tf!("Versión {}", "Version {}", crate::app_id::get().version), &note);
        if let Some(name) = button {
            let w = pill_width(ui, name);
            if pill(ui, p, Rect::from_min_size(pos2(right - w, c - 22.0), vec2(w, 44.0)), name, p.peer_slot, p.on_peer) {
                acts.push(Act::Update);
            }
        }
        next
    }

    /// «Móviles guardados»: los que se conectan solos.
    fn saved(&mut self, ui: &Ui, p: &Palette, area: Rect) -> f32 {
        let top = area.top() + 6.0;
        let width = area.width().min(760.0);
        let mut y = top;
        if !self.cfg.phones.is_empty() {
            let panel = Rect::from_min_size(pos2(area.left(), top), vec2(width, self.cfg.phones.len() as f32 * 84.0 + 8.0));
            fill(ui, panel, 28.0, p.band);
            y = panel.bottom() + 18.0;
            let mut gone = None;
            for (i, phone) in self.cfg.phones.iter().enumerate() {
                let c = panel.top() + 4.0 + 84.0 * i as f32 + 42.0;
                let mut used = phone.used();
                if i == 0 && self.cfg.auto_connect {
                    used += t(". Es el primero que se conecta", ". It is the first to connect");
                }
                text(ui, pos2(panel.left() + 24.0, c - 24.0), PHONE, &phone.name, p.ink, width - 200.0);
                text(ui, pos2(panel.left() + 24.0, c + 3.0), SMALL, &used, p.sub, width - 200.0);
                let name = t("Olvidar", "Forget");
                let w = pill_width(ui, name);
                let r = Rect::from_min_size(pos2(panel.right() - 24.0 - w, c - 22.0), vec2(w, 44.0));
                let resp = press(ui, p, r, 22.0, ("olvidar", i), &tf!("Olvidar {}", "Forget {}", phone.name), None);
                fill(ui, r, 22.0, hover(&resp, p.peer_slot, p.on_peer));
                label(ui, r.center(), Align2::CENTER_CENTER, BODY_SEMI, name, p.on_peer);
                if resp.clicked() {
                    gone = Some(i);
                }
            }
            if let Some(i) = gone {
                self.cfg.phones.remove(i);
            }
        }
        let note = if self.cfg.phones.is_empty() {
            t("No hay ninguno. El próximo que uses se guardará aquí.", "There are none. The next one you use will be saved here.")
        } else {
            t("Solo estos móviles se conectan solos a este PC. Si olvidas uno, tendrás que pulsarlo la próxima vez.", "Only these phones connect to this PC on their own. If you forget one, you will have to click it next time.")
        };
        text(ui, pos2(area.left() + 24.0, y), SMALL, note, p.sub, (width - 48.0).min(520.0))
    }
}

/// La ventana va sin marco, y en Linux no hay nada que ajustar.
#[cfg(target_os = "linux")]
fn frame(_: &eframe::CreationContext<'_>) {}

/// Windows 11 redondea la ventana y no le pinta borde.
#[cfg(windows)]
fn frame(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute};
    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
    let (none, round) = (0xFFFF_FFFE_u32, 2_u32);
    // SAFETY: la ventana está viva y los valores son de 4 bytes.
    unsafe {
        DwmSetWindowAttribute(w.hwnd.get() as _, DWMWA_BORDER_COLOR as u32, (&raw const none).cast(), 4);
        DwmSetWindowAttribute(w.hwnd.get() as _, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const round).cast(), 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulsa en la ventana, sin enseñarla, el camino del móvil sin app: QR, imagen, tapar, zoom, frontal, desconectar. Con un navegador
    /// que abra lo que se deja en `WEB_CARPETA/enlace.txt`.
    #[test]
    #[ignore]
    fn real_window() {
        // SAFETY: esta prueba se lanza sola.
        unsafe { std::env::set_var("REFLEX_WEBCAM_DEMO", "vacio") };
        let ctx = Context::default();
        let mut app = WebcamApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()), Demo::from_env(), false);
        // Sin la cámara virtual: aquí no se mira, y puede ser de otra Reflex Webcam abierta.
        (app.demo, app.camera) = (None, Some(Camera::pretend()));
        let mut frame = eframe::Frame::_new_kittest();
        let (start, room) = (Instant::now(), Rect::from_min_size(pos2(0.0, 0.0), WINDOW));
        let mut run = |app: &mut WebcamApp, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(room), time: Some(start.elapsed().as_secs_f64()), events, ..Default::default() };
            let mut done = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            done.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(20));
            done.shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect().center())) } else { None }).collect::<Vec<_>>()
        };
        // Pulsa donde pone `what`, como lo haría una persona.
        let mut press = |app: &mut WebcamApp, what: &str| {
            let texts = run(app, vec![]);
            let at = texts.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no está «{what}» en {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1;
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            run(app, vec![egui::Event::PointerMoved(at)]);
            run(app, vec![button(true)]);
            run(app, vec![button(false)]);
            run(app, vec![]);
        };
        let wait = |app: &mut WebcamApp, done: &dyn Fn(&WebcamApp) -> bool| {
            let until = Instant::now() + Duration::from_secs(20);
            while !done(app) {
                assert!(Instant::now() < until, "no llega: puerta {}, estado {:?}", app.door().is_some(), app.live().map(|l| l.status));
                let input = egui::RawInput { screen_rect: Some(room), time: Some(start.elapsed().as_secs_f64()), ..Default::default() };
                ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert!(app.link.is_none() && app.door().is_none());
        press(&mut app, t("¿iPhone o sin app?", "iPhone or no app?"));
        wait(&mut app, &|a| a.qr.is_some());
        println!("{:.1} QR en pantalla", start.elapsed().as_secs_f32());
        press(&mut app, t("Volver a mis móviles", "Back to my phones"));
        assert!(app.link.is_none());
        press(&mut app, t("¿iPhone o sin app?", "iPhone or no app?"));
        wait(&mut app, &|a| a.qr.is_some());
        std::fs::write(std::path::PathBuf::from(std::env::var("WEB_CARPETA").unwrap()).join("enlace.txt"), &app.qr.as_ref().unwrap().0).unwrap();
        wait(&mut app, &|a| a.live().is_some_and(|l| l.status == Status::Live) && a.preview.is_some());
        println!("{:.1} imagen en la ventana", start.elapsed().as_secs_f32());
        for (what, on) in [(t("Tapar", "Cover"), true), (t("Destapar", "Uncover"), false)] {
            press(&mut app, what);
            assert_eq!(app.out.covered.load(Relaxed), on);
        }
        let zoom = |a: &WebcamApp| a.live().map_or(0.0, |l| l.zoom);
        press(&mut app, "2");
        assert!((zoom(&app) - 2.0).abs() < 0.1 && app.out.aim().zoom == zoom(&app), "la marca de 2×: {}", zoom(&app));
        for _ in 0..3 {
            let events = vec![egui::Event::PointerMoved(pos2(400.0, 250.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 1.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() }];
            let input = egui::RawInput { screen_rect: Some(room), time: Some(start.elapsed().as_secs_f64()), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        }
        println!("{:.1} zoom con la rueda: {:.2}", start.elapsed().as_secs_f32(), zoom(&app));
        assert!(zoom(&app) > 2.1);
        press(&mut app, t("Frontal", "Front"));
        wait(&mut app, &|a| a.live().is_some_and(|l| l.want.front && l.zoom == 1.0));
        println!("{:.1} frontal, sin zoom", start.elapsed().as_secs_f32());
        std::thread::sleep(Duration::from_secs(4));
        press(&mut app, t("Desconectar", "Disconnect"));
        assert!(app.link.is_none() && app.left.is_none());
        println!("{:.1} desconectado", start.elapsed().as_secs_f32());
    }

    #[test]
    fn the_wheel_keeps_what_is_left() {
        assert_eq!(wheel_steps(0.0, 4.0), (0, 4.0));
        assert_eq!(wheel_steps(8.0, 4.0), (1, 2.0));
        assert_eq!(wheel_steps(0.0, -25.0), (-2, -5.0));
        assert_eq!(wheel_steps(8.0, -4.0), (0, -4.0));
    }
}
