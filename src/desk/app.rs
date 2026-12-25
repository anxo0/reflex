//! Ventana de Reflex Desk con el diseño aprobado (especificación de la interfaz):
//! Inicio con los dos monitores y sus estados, petición entrante, sesión viendo otro
//! PC, panel flotante con marco mientras alguien está en este PC, y Ajustes.
//!
//! Seguridad que se ve aquí: solo se entra pulsando «Dejarle entrar», el aviso de que
//! hay alguien dentro no se puede quitar mientras dure la sesión y «Cortar» siempre
//! está a mano. Las reglas de verdad están en `call.rs`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Ui, UiBuilder, pos2, vec2};

use crate::call::{Call, Context, Outcome, Permissions, Role, State, Trust};
use crate::i18n::{self, Lang, t as tr, tf};
use crate::identity::{Identity, format_code, parse_code};
use crate::signal::{Command, Event, SignalClient};
use crate::store::{Direction, HistoryEntry, Store};
use crate::theme::{self, Palette, Weight, font};
use crate::ui::{self, Button, Icon, Run, ToastKind, Variant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Connecting,
    Ready,
    Offline { retry_at: Instant },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Settings,
}

/// Aviso pasajero: en el pie de la ventana, o en el borde de abajo durante una sesión.
struct Notice {
    text: String,
    kind: ToastKind,
    icon: Icon,
    until: Instant,
}

/// Tamaño de la ventana antes de pasar a panel flotante, para volver a él.
struct SavedWindow {
    size: egui::Vec2,
    pos: Option<Pos2>,
    maximized: bool,
}

pub struct DeskApp {
    identity: Arc<Mutex<Identity>>,
    store: Store,
    signal: SignalClient,
    link: Link,
    call: Call,
    view: View,
    code_input: String,
    /// A quién se llamó por última vez (para «Volver a llamar»).
    last_called: Option<String>,
    /// Permisos marcados en la petición entrante.
    perms: Permissions,
    /// Cuándo se pintó la ventana por última vez.
    drawn_at: Option<Instant>,
    /// Permisos de administrador marcados en la petición entrante. Nunca vienen puestos.
    ask_admin: bool,
    /// Pedidos al aceptar, hasta que la conexión se abre y los coge.
    pending_admin: Option<Arc<crate::admin::AdminLink>>,
    /// En el panel flotante, los ajustes rápidos a la vista en vez de los permisos.
    quick_settings: bool,
    /// Lo que mide de alto el panel ahora: crece con más de tres pantallas.
    panel_h: f32,
    /// En Linux, cuánto se ha arrastrado el panel desde su esquina.
    panel_off: egui::Vec2,
    /// Dónde se cogió el panel al arrastrarlo.
    panel_grab: Option<egui::Vec2>,
    #[cfg(target_os = "linux")]
    corners: Option<Arc<crate::linux::surface::Corners>>,
    /// Lo que se puede tocar del panel desde el otro PC: moverlo, minimizarlo y, si no lo
    /// ha quitado quien está delante, el portapapeles y el sonido.
    panel_free: Vec<Rect>,
    /// Si el portapapeles y el sonido los quitó el otro PC: entonces también puede ponerlos.
    off_by_other: (bool, bool),
    /// Pantallas de este PC, para la petición, y cuándo se miraron.
    my_screens: (Vec<crate::capture::Monitor>, Option<Instant>),
    /// Las que se han quitado en la petición: no se van a enseñar.
    hidden_screens: std::collections::HashSet<String>,
    /// Lo que ocupó la petición la última vez que se pintó.
    request_h: f32,
    /// «¿Quieres un código nuevo?» a la vista.
    confirm_new_code: bool,
    /// Formulario «Añadir» de tus equipos.
    adding: Option<(String, String)>,
    notices: Vec<Notice>,
    /// Cuándo se copió el código: el botón lo dice un momento.
    copied_at: Option<Instant>,
    updater: crate::update::Updater,
    /// Cuándo se abrió la app (para fingir una descarga en depuración).
    started: Instant,
    remote_tex: Option<(egui::TextureHandle, u64)>,
    /// Memoria de la última imagen subida, para reutilizarla en la siguiente.
    remote_img: Arc<egui::ColorImage>,
    /// Puntero del otro PC, por el número de su forma.
    pointer_tex: Option<(u32, egui::TextureHandle)>,
    presence_at: Option<Instant>,
    remote_input: RemoteInput,
    /// Mientras alguien está en este PC, la ventana es el panel flotante.
    panel: Option<SavedWindow>,
    /// Tras el panel: tamaño que debe recuperar la ventana, desde cuándo y último intento.
    restoring: Option<(egui::Vec2, Instant, Instant)>,
    /// Monitor que se envía (para el marco).
    sent_monitor: Option<crate::capture::Monitor>,
    /// Viendo otro PC a pantalla completa.
    fullscreen: bool,
    /// Si la ventana estaba maximizada al entrar en pantalla completa.
    was_maximized: bool,
    /// Posición y tamaño con los que se creó el marco (no se cambian después).
    frame_origin: Option<Pos2>,
    frame_size: Option<egui::Vec2>,
    /// Cuándo se creó el marco: no se enseña hasta que la ventana está lista.
    frame_since: Option<Instant>,
    /// Dónde se creó la ventana del número de cada pantalla, y lo último que se pintó.
    numbers: std::collections::HashMap<usize, (Pos2, ScreenNumber, NumberFade)>,
    /// Última vez que el ratón pasó por las pantallas de la petición.
    numbers_hover: Option<Instant>,
    /// Los números que tocan en este fotograma.
    show_numbers: Vec<ScreenNumber>,
    /// Última vez que el ratón estuvo arriba, en pantalla completa (para la barra).
    island_seen: Option<Instant>,
    /// Paquetes que faltan para usar la tarjeta gráfica (solo Linux).
    packages: Vec<&'static str>,
    /// Último aviso de ventana de administrador sin cerrar (sesión).
    session_warning: Option<String>,
    /// Ya se ha contestado al aviso del permiso para los atajos (ver `platform`).
    shortcuts_answered: bool,
    /// Última imagen de la pantalla de cada equipo (`None`: no hay).
    thumbs: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    /// Menú de los tres puntos abierto: equipo, posición y fotograma en que se abrió.
    /// Menú de los tres puntos abierto: equipo, los tres puntos de los que sale y cuándo se abrió.
    menu: Option<(String, Rect, u64)>,
    /// Cambiando el nombre de un equipo (código y texto).
    renaming: Option<(String, String)>,
    rename_focus: bool,
    /// Cuándo se guardó la última imagen de la pantalla que se ve.
    shot_at: Option<Instant>,
    shots_tx: std::sync::mpsc::Sender<String>,
    shots_rx: std::sync::mpsc::Receiver<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallKind {
    Calling,
    Connecting,
    Other,
}

/// Captura de ratón y teclado del PC que ve a otro.
#[derive(Default)]
struct RemoteInput {
    keyboard: Option<crate::input_capture::KeyboardCapture>,
    pointer: crate::input_capture::PointerTranslator,
    game: crate::game_mouse::Grab,
    /// Los movimientos, sin esperar al fotograma.
    #[cfg(windows)]
    mouse: Option<crate::input_capture::MouseCapture>,
    /// No se pudo poner: no se intenta en cada fotograma.
    #[cfg(windows)]
    mouse_failed: bool,
}

impl RemoteInput {
    /// Hay algún gancho puesto.
    fn running(&self) -> bool {
        #[cfg(windows)]
        if self.mouse.is_some() {
            return true;
        }
        self.keyboard.is_some()
    }

    /// Suelta todo lo pulsado y deja de capturar.
    fn stop(&mut self, send: Option<&dyn Fn(crate::input::InputEvent)>) {
        self.game.stop();
        if let Some(k) = &self.keyboard {
            k.set_active(false);
        }
        // Antes de soltar los botones: después ya no puede salir ningún movimiento.
        #[cfg(windows)]
        {
            self.mouse = None;
            self.mouse_failed = false;
        }
        let held = self.pointer.release();
        if let Some(send) = send {
            for ev in held {
                send(ev);
            }
            send(crate::input::InputEvent::ReleaseAll);
        }
        self.keyboard = None;
    }
}

impl DeskApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::instance::set_context(&cc.egui_ctx);
        crate::platform::no_window_border(cc);
        theme::install_fonts(&cc.egui_ctx);
        let identity = Arc::new(Mutex::new(Identity::load_or_create().expect("no se pudo crear la identidad de este PC")));
        let ctx = cc.egui_ctx.clone();
        let signal = SignalClient::start(identity.clone(), move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let mut call = Call::new(Arc::new(move || ctx.request_repaint()));
        // `request_repaint` pinta dos veces, y la segunda hacía esperar a la imagen
        // siguiente. Con un plazo que no sea cero, egui pinta una sola vez y ya mismo.
        let ctx = cc.egui_ctx.clone();
        call.wake_picture = Arc::new(move || ctx.request_repaint_after(Duration::from_nanos(1)));
        let store = Store::load();
        let perms = Permissions { control: true, clipboard: store.settings.clipboard_default, audio: true };
        // Solo en depuración: `REFLEX_DESK_VISTA=ajustes` abre en Ajustes.
        let (shots_tx, shots_rx) = std::sync::mpsc::channel();
        if std::env::args().any(|a| a == crate::platform::AT_START) {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        #[cfg(target_os = "macos")]
        let misplaced = crate::update::mac::misplaced();
        #[cfg(not(target_os = "macos"))]
        let misplaced = false;
        if store.settings.autostart && !cfg!(debug_assertions) && !misplaced {
            crate::platform::refresh_autostart();
        }
        let view = if cfg!(debug_assertions) && std::env::var("REFLEX_DESK_VISTA").is_ok_and(|v| v == "ajustes") { View::Settings } else { View::Home };
        Self {
            identity,
            store,
            signal,
            link: Link::Connecting,
            call,
            view,
            code_input: String::new(),
            last_called: None,
            perms,
            ask_admin: false,
            pending_admin: None,
            quick_settings: false,
            panel_h: PANEL_SIZE.y,
            panel_off: egui::Vec2::ZERO,
            panel_grab: None,
            #[cfg(target_os = "linux")]
            corners: cc.gl.as_ref().and_then(|gl| crate::linux::surface::Corners::new(gl)),
            panel_free: Vec::new(),
            off_by_other: (false, false),
            drawn_at: None,
            my_screens: (Vec::new(), None),
            hidden_screens: Default::default(),
            request_h: 0.0,
            confirm_new_code: false,
            adding: None,
            notices: if misplaced { vec![move_me()] } else { debug_notice() },
            copied_at: None,
            updater: crate::update::Updater::start(cc.egui_ctx.clone()),
            started: Instant::now(),
            remote_tex: None,
            remote_img: Arc::default(),
            pointer_tex: None,
            presence_at: None,
            remote_input: RemoteInput::default(),
            panel: None,
            restoring: None,
            sent_monitor: None,
            fullscreen: false,
            was_maximized: false,
            frame_origin: None,
            frame_size: None,
            frame_since: None,
            numbers: Default::default(),
            numbers_hover: None,
            show_numbers: Vec::new(),
            island_seen: None,
            #[cfg(target_os = "linux")]
            packages: crate::linux::gpu_encode::missing_packages(),
            #[cfg(not(target_os = "linux"))]
            packages: Vec::new(),
            session_warning: None,
            shortcuts_answered: false,
            thumbs: Default::default(),
            menu: None,
            renaming: None,
            rename_focus: false,
            shot_at: None,
            shots_tx,
            shots_rx,
        }
    }

    fn palette(&self, ctx: &egui::Context) -> Palette {
        use crate::store::Theme as T;
        // Solo en depuración: `REFLEX_DESK_TEMA=oscuro` fuerza el tema oscuro.
        if cfg!(debug_assertions) && std::env::var("REFLEX_DESK_TEMA").is_ok_and(|v| v == "oscuro") {
            return theme::DARK;
        }
        if cfg!(debug_assertions) && std::env::var("REFLEX_DESK_TEMA").is_ok_and(|v| v == "grafito") {
            return theme::GRAPHITE;
        }
        match self.store.settings.theme {
            T::Light => theme::LIGHT,
            T::Dark => theme::DARK,
            T::Graphite => theme::GRAPHITE,
            T::System => match ctx.system_theme() {
                Some(egui::Theme::Dark) => theme::DARK,
                _ => theme::LIGHT,
            },
        }
    }

    fn notice(&mut self, text: impl Into<String>, kind: ToastKind, icon: Icon) {
        self.notices.push(Notice { text: text.into(), kind, icon, until: Instant::now() + Duration::from_secs(7) });
    }

    fn name_of(&self, code: &str, fallback: &str) -> String {
        match self.store.device(code) {
            Some(d) if !d.name.is_empty() => d.name.clone(),
            _ if !fallback.is_empty() => fallback.to_string(),
            _ => format_code(code),
        }
    }
}

/// Lo que la interfaz pide hacer a la llamada; se aplica al final del fotograma.
enum Act {
    Call(String),
    /// Permisos, y si también los de administrador.
    Accept(Permissions, bool),
    Reject,
    HangUp,
    TrustAgain(String, String),
    NewCode,
    DismissOutcome,
}

impl eframe::App for DeskApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparente para el marco de alrededor de la pantalla; el resto lo pinta todo.
        [0.0, 0.0, 0.0, 0.0]
    }

    /// Fuera de Windows las teclas también le llegan a esta ventana, y aquí no deben hacer
    /// nada: ni las que van al otro PC (Tab e Intro pulsaban «Cortar») ni las que vienen de
    /// él mientras nos ayudan, para que nadie se dé permisos desde fuera.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        use egui::Event as E;
        let helped = matches!(self.call.state, State::Live { role: Role::Helped, .. });
        let sending = self.remote_input.keyboard.as_ref().is_some_and(|k| k.is_active());
        if crate::platform::KEYS_REACH_WINDOW && (helped || sending) {
            raw.events.retain(|e| !matches!(e, E::Key { .. } | E::Text(_) | E::Ime(_) | E::Copy | E::Cut | E::Paste(_)));
        }
    }

    /// Lo que tiene que seguir aunque la ventana esté minimizada: eframe no llama a `ui`
    /// en ese caso, y las peticiones de conexión no se atendían hasta abrirla.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if crate::instance::take_show_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Con la ventana minimizada no se llama a `ui`, y los números se quedarían puestos.
        if !self.numbers.is_empty() && ctx.input(|i| i.viewport().minimized == Some(true)) {
            self.numbers.keys().for_each(|n| crate::overlay::hide_overlay(&number_title(*n)));
        }
        self.pump(ctx);
        #[cfg(target_os = "macos")]
        crate::overlay::keep_in_front(matches!(self.call.state, State::Incoming { .. } | State::Connecting { role: Role::Helped, .. } | State::Live { role: Role::Helped, .. }));
        // Con la ventana minimizada, `ui` no se entera de que la sesión acabó.
        if !matches!(self.call.state, State::Live { role: Role::Helper, .. }) {
            self.remote_input.stop(None);
        }
        // También sin pintar (minimizada o tapada): si no, quedaría apuntado lo último que
        // se vio. El puntero solo cuenta si la ventana se ha pintado hace poco.
        let focus = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        let drawn = self.drawn_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        crate::input_inject::note_panel(focus, drawn && self.pointer_on_panel(ctx));
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = self.palette(&ctx);
        theme::apply(&ctx, &p);
        while let Ok(code) = self.shots_rx.try_recv() {
            self.thumbs.remove(&code);
        }

        let mut acts: Vec<Act> = Vec::new();
        let helped_live = matches!(self.call.state, State::Live { role: Role::Helped, .. });
        let viewing = matches!(self.call.state, State::Live { role: Role::Helper, .. });
        self.show_numbers = Vec::new();
        self.set_panel_mode(&ctx, helped_live);
        self.check_restored(&ctx);

        self.drawn_at = Some(Instant::now());
        // Donde el sistema no deja preguntar qué ventana está delante, lo dice la propia.
        let focus = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        crate::input_inject::note_panel(focus, self.pointer_on_panel(&ctx));

        if helped_live {
            self.panel_view(ui, &p, &mut acts);
            #[cfg(target_os = "macos")]
            crate::input_inject::note_free(self.panel_free.iter().map(|r| [r.min.x, r.min.y, r.width(), r.height()]).collect());
            if self.store.settings.show_frame && !crate::platform::SYSTEM_ASKS {
                self.control_frame(&ctx, &p);
            }
        } else if viewing {
            self.session_view(ui, &p, &mut acts);
        } else {
            self.remote_tex = None;
            self.remote_img = Arc::default();
            self.shot_at = None;
            self.remote_input.stop(None);
            if self.fullscreen {
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            // El pie va antes que la vista: así la vista ya cuenta con su hueco. En una
            // petición de conexión no sale, para no distraer de la pregunta.
            let asked = matches!(self.call.state, State::Incoming { .. } | State::Connecting { role: Role::Helped, .. });
            if !asked {
                self.footer(ui, &p);
            }
            match self.view {
                View::Home => self.home_view(ui, &p, &mut acts),
                View::Settings => self.settings_view(ui, &p),
            }
        }
        if !helped_live {
            ui::resize_edges(ui);
        }
        if !helped_live && !viewing {
            self.run_update(&ctx);
        }
        #[cfg(target_os = "linux")]
        if let Some(c) = self.corners.as_ref().filter(|_| !helped_live && ctx.input(|i| i.viewport().maximized != Some(true) && i.viewport().fullscreen != Some(true))) {
            c.cut(&ctx, 12.0);
        }
        self.screen_numbers(&ctx, &p);
        self.apply(acts);
        self.record_finished();
    }
}

// ---------------------------------------------------------------------------
// Bucle: servidor, sesión, presencia.

impl DeskApp {
    /// Si el puntero está sobre la ventana, fuera de lo que puede tocar el otro PC.
    fn pointer_on_panel(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| i.pointer.latest_pos()).is_some_and(|at| !self.panel_free.iter().any(|r| r.contains(at)))
    }

    fn context_parts(&self) -> (String, bool) {
        (self.store.settings.display_name(), self.store.settings.accept == crate::store::AcceptMode::Never)
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let (my_name, refuse_all) = self.context_parts();
        let devices = self.store.devices.clone();
        let trust = move |code: &str, key: &str| crate::store::trust_in(&devices, code, key);
        let identity = self.identity.clone();
        let id = identity.lock().unwrap();
        let cx = Context { identity: &id, signal: &self.signal, my_name: &my_name, refuse_all, trust: &trust };

        while let Ok(ev) = self.signal.events.try_recv() {
            match &ev {
                Event::Ready { .. } => {
                    self.link = Link::Ready;
                    self.presence_at = None;
                }
                Event::Offline { retry_in } => {
                    self.link = Link::Offline { retry_at: Instant::now() + *retry_in };
                    self.store.online.clear();
                }
                Event::Presence { online } => self.store.set_online(online.clone()),
                _ => {}
            }
            let was_idle = self.call.is_idle();
            self.call.on_signal(&cx, &ev);
            if was_idle && matches!(self.call.state, State::Incoming { .. }) {
                // Alguien quiere entrar: la ventana se pone delante. Sin nada elegido, para
                // que un Intro que ya se estaba pulsando no lo deje entrar.
                ctx.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
                self.view = View::Home;
                self.my_screens.1 = None;
                self.hidden_screens = debug_hidden_screens();
                self.ask_admin = false;
                self.perms = Permissions { control: true, clipboard: self.store.settings.clipboard_default, audio: true };
                if let State::Incoming { trust: Trust::KeyChanged, .. } = self.call.state {
                    self.perms = Permissions { control: false, clipboard: false, audio: false };
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                #[cfg(not(target_os = "linux"))]
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
                #[cfg(target_os = "linux")]
                if let State::Incoming { remote, .. } = &self.call.state
                    && !ctx.input(|i| i.viewport().focused.unwrap_or(false))
                {
                    crate::platform::call_notice(&format!("{} ({})", remote.name, format_code(&remote.code)));
                }
            }
        }
        #[cfg(target_os = "linux")]
        if !matches!(self.call.state, State::Incoming { .. }) || ctx.input(|i| i.viewport().focused == Some(true)) {
            crate::platform::clear_call_notice();
        }
        let was_live = matches!(self.call.state, State::Live { .. });
        self.call.use_gpu = self.store.settings.use_gpu;
        self.call.send_gpu = self.store.settings.sends_with_card();
        let _ = self.call.poll_session();
        if !was_live {
            if let State::Live { role: Role::Helped, .. } = self.call.state {
                self.sent_monitor = self.call.io.as_ref().and_then(|io| io.monitor());
            }
        }
        self.call.tick(&cx);
        // Lo pedido al aceptar pasa a la sesión en cuanto se abre; si no llega a abrirse,
        // se suelta y la copia elevada se cierra.
        match (&self.call.state, &self.call.io) {
            (State::Live { role: Role::Helped, .. }, Some(io)) => {
                if let Some(link) = self.pending_admin.take() {
                    io.set_admin(link);
                }
            }
            (State::Connecting { .. }, _) => {}
            _ => self.pending_admin = None,
        }
        drop(cx);
        drop(id);
        self.debug_helpers();

        if let Some(io) = &self.call.io {
            for n in io.take_notices() {
                if n == crate::input::InputNotice::ElevatedWindow.message() {
                    self.session_warning = Some(n);
                } else {
                    self.notice(n, ToastKind::Warn, Icon::TriangleAlert);
                }
            }
        }
        if let Some((gone, now)) = self.call.io.as_ref().and_then(|io| io.take_lost_screen()) {
            self.notice(tf!("Ya no puedes ver la pantalla {gone}. Ahora estás en la {now}.", "Screen {gone} is no longer shared with you. Switched to screen {now}."), ToastKind::Normal, Icon::EyeOff);
        }
        // Los finales normales se cuentan con un aviso; los fallos, en la pantalla.
        if let Some(o) = &self.call.outcome {
            let text = match o {
                Outcome::Ended { by_me, seconds } => Some(if *by_me { tf!("Has cortado la conexión. Ha durado {}.", "You disconnected after {}.", duration_text(*seconds)) } else { tf!("Se ha terminado la conexión. Ha durado {}.", "Session ended after {}.", duration_text(*seconds)) }),
                Outcome::Lost { seconds } => Some(tf!("Se ha perdido la conexión. Ha durado {}.", "Connection lost after {}.", duration_text(*seconds))),
                Outcome::Cancelled => Some(tr("Petición cancelada.", "Request canceled.").to_string()),
                _ => None,
            };
            if let Some(t) = text {
                let lost = matches!(o, Outcome::Lost { .. });
                self.call.outcome = None;
                self.notice(t, if lost { ToastKind::Warn } else { ToastKind::Normal }, if lost { Icon::WifiOff } else { Icon::Info });
            }
        }

        // Estado de tus equipos: al conectar y cada 2 minutos mientras la ventana se ve.
        let visible = !ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.link == Link::Ready && visible && !self.store.devices.is_empty() && self.presence_at.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
            self.signal.send(Command::Presence(self.store.device_codes()));
            self.presence_at = Some(Instant::now());
        }
        if self.call.seconds_left().is_some() || !matches!(self.call.state, State::Idle) || matches!(self.link, Link::Offline { .. }) || !self.notices.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// Solo en depuración, para revisar las pantallas sin tocar el ratón:
    /// `REFLEX_DESK_LLAMAR=<código>` llama a ese código al conectar con el servidor y
    /// `REFLEX_DESK_ACEPTAR=<segundos>` acepta una petición pasados esos segundos y
    /// `REFLEX_DESK_CORTAR=<segundos>` corta una sesión pasados esos segundos.
    fn debug_helpers(&mut self) {
        // `REFLEX_DESK_ELEGIR=1`: a los 5 s de sesión pide la pantalla 2 del otro PC.
        if let (State::Live { role: Role::Helper, since, .. }, Some(i)) = (&self.call.state, std::env::var("REFLEX_DESK_ELEGIR").ok().and_then(|v| v.parse::<usize>().ok())) {
            if since.elapsed() > Duration::from_secs(5) && self.call.io.as_ref().and_then(|io| io.screens()).is_some_and(|s| s.current != i && s.list.len() > i) {
                self.call.choose_screen(i);
            }
        }
        if !cfg!(debug_assertions) {
            return;
        }
        // `REFLEX_DESK_QUITAR`: a los 4 s quita el acceso a la pantalla que se está viendo y
        // a los 8 s lo devuelve.
        if let (State::Live { role: Role::Helped, since, .. }, Some(io), true) = (&self.call.state, &self.call.io, std::env::var_os("REFLEX_DESK_QUITAR").is_some()) {
            let list = io.shared_screens();
            let s = since.elapsed().as_secs();
            if s >= 8 {
                list.iter().filter(|(_, _, on)| !on).for_each(|(_, m, _)| {
                    io.share_screen(&m.name, true);
                });
            } else if s >= 4 && list.iter().all(|(_, _, on)| *on) {
                if let Some(m) = io.monitor() {
                    io.share_screen(&m.name, false);
                }
            }
        }
        // `REFLEX_DESK_PAUSA`: quita ratón y teclado entre los segundos 5 y 9 de la sesión.
        if let (State::Live { role: Role::Helped, since, .. }, true) = (&self.call.state, std::env::var_os("REFLEX_DESK_PAUSA").is_some()) {
            let control = !(5..9).contains(&since.elapsed().as_secs());
            self.call.set_perms(Permissions { control, ..self.call.perms });
        }
        // `REFLEX_DESK_RATON`: la persona de este PC usa su ratón entre los segundos 5 y 7.
        if let (State::Live { role: Role::Helped, since, .. }, Some(io), true) = (&self.call.state, &self.call.io, std::env::var_os("REFLEX_DESK_RATON").is_some()) {
            if (5..7).contains(&since.elapsed().as_secs()) {
                io.person_mouse.note();
            }
        }
        // `REFLEX_DESK_MARCO`: quita el marco entre los segundos 3 y 6 de la sesión.
        if let (State::Live { since, .. }, true) = (&self.call.state, std::env::var_os("REFLEX_DESK_MARCO").is_some()) {
            self.store.settings.show_frame = !(3..6).contains(&since.elapsed().as_secs());
        }
        if let Some(secs) = std::env::var("REFLEX_DESK_CORTAR").ok().and_then(|s| s.parse::<u64>().ok()) {
            if let State::Live { since, .. } = &self.call.state {
                if since.elapsed() >= Duration::from_secs(secs) {
                    self.apply(vec![Act::HangUp]);
                }
            }
        }
        if self.link == Link::Ready && self.last_called.is_none() {
            if let Some(code) = std::env::var("REFLEX_DESK_LLAMAR").ok().and_then(|c| parse_code(&c)) {
                self.apply(vec![Act::Call(code)]);
            }
        }
        if let Some(secs) = std::env::var("REFLEX_DESK_ACEPTAR").ok().and_then(|s| s.parse::<u64>().ok()) {
            if let State::Incoming { since, .. } = &self.call.state {
                if since.elapsed() >= Duration::from_secs(secs) {
                    let mut perms = self.perms;
                    // `REFLEX_DESK_SOLO_VER`: acepta sin control ni sonido, para no molestar.
                    if std::env::var_os("REFLEX_DESK_SOLO_VER").is_some() {
                        perms = Permissions { control: false, clipboard: false, audio: false };
                    }
                    // `REFLEX_DESK_UAC`: con control y permisos de administrador (ver `admin`).
                    let admin = std::env::var_os("REFLEX_DESK_UAC").is_some();
                    if admin {
                        perms = Permissions { control: true, clipboard: false, audio: false };
                    }
                    self.apply(vec![Act::Accept(perms, admin)]);
                }
            }
        }
    }

    fn apply(&mut self, acts: Vec<Act>) {
        if acts.is_empty() {
            return;
        }
        let (my_name, refuse_all) = self.context_parts();
        for act in acts {
            if let Act::TrustAgain(code, key) = &act {
                self.store.trust_new_key(code, key);
            }
            if let Act::NewCode = act {
                self.signal.send(Command::NewCode);
                self.confirm_new_code = false;
                self.notice(tr("Tienes un código nuevo. El anterior ya no sirve.", "You have a new code. The old one won't work anymore."), ToastKind::Ok, Icon::Check);
                continue;
            }
            let devices = self.store.devices.clone();
            let trust = move |code: &str, key: &str| crate::store::trust_in(&devices, code, key);
            let identity = self.identity.clone();
            let id = identity.lock().unwrap();
            let cx = Context { identity: &id, signal: &self.signal, my_name: &my_name, refuse_all, trust: &trust };
            match act {
                Act::Call(code) | Act::TrustAgain(code, _) => {
                    self.call.outcome = None;
                    self.last_called = Some(code.clone());
                    self.call.call(&cx, &code);
                }
                Act::Accept(perms, admin) => {
                    // Sin quitar ninguna, también valen las que se conecten después.
                    let names: Vec<String> = crate::capture::monitors().into_iter().map(|m| m.name).filter(|n| !self.hidden_screens.contains(n)).collect();
                    self.call.accept(&cx, perms, (!self.hidden_screens.is_empty()).then_some(names));
                    // El aviso de Windows sale ya, con la persona delante, y no a mitad.
                    if admin && perms.control && matches!(self.call.state, State::Connecting { .. }) {
                        self.pending_admin = Some(crate::admin::AdminLink::start());
                    }
                }
                Act::Reject => self.call.reject(&cx),
                Act::HangUp => {
                    if let Some(sink) = self.call.input_sink() {
                        self.remote_input.stop(Some(&|ev: crate::input::InputEvent| sink(ev.channel(), ev.encode())));
                    }
                    self.call.hang_up(&cx);
                }
                Act::DismissOutcome => self.call.outcome = None,
                Act::NewCode => {}
            }
        }
    }

    fn record_finished(&mut self) {
        for f in std::mem::take(&mut self.call.finished) {
            // Los PC en los que entras se guardan en «Tus equipos» con su clave.
            self.store.remember(&f.remote.code, &f.remote.name, &f.remote.pubkey, f.role == Role::Helper);
            self.store.push_history(HistoryEntry {
                direction: if f.role == Role::Helper { Direction::Outgoing } else { Direction::Incoming },
                code: f.remote.code,
                name: f.remote.name,
                started: crate::store::now() - f.seconds as i64,
                seconds: f.seconds,
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Ayudas de maquetación.

/// Contenido centrado en vertical dentro de `rect`: se mide en un fotograma y se
/// centra en el siguiente.
fn centered(ui: &mut Ui, rect: Rect, key: &str, add: impl FnOnce(&mut Ui)) -> f32 {
    let id = ui.scope_id().with(("centrado", key));
    let last: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let top = rect.top() + ((rect.height() - last) / 2.0).max(0.0);
    let inner = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), rect.bottom().max(top + last)));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    child.spacing_mut().item_spacing = vec2(10.0, 0.0);
    add(&mut child);
    let h = child.min_rect().height();
    if (h - last).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, h));
        ui.ctx().request_repaint();
    }
    h
}

fn text(ui: &mut Ui, s: &str, size: f32, w: Weight, color: Color32) {
    let wrap = ui.available_width();
    ui.label(ui::job(&[Run(s, font(size, w), color)], wrap));
}

fn gap(ui: &mut Ui, h: f32) {
    ui.add_space(h);
}

/// Tamaño de letra para que `s` quepa en `width`, como mucho `max`.
fn fit_size(ui: &Ui, s: &str, w: Weight, max: f32, width: f32) -> f32 {
    let at = ui::text_size(ui, s, &font(max, w)).x;
    if at <= width { max } else { (max * width / at).floor().max(max.min(24.0) * 0.5) }
}

/// Fila de estado (icono o spinner + texto).
fn status(ui: &mut Ui, ic: Option<Icon>, s: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (r, _) = ui.allocate_exact_size(vec2(18.0, 21.0), Sense::hover());
        match ic {
            Some(ic) => ui::icon(ui.painter(), ic, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), color),
            None => ui::spinner(ui, r.center(), 18.0, color),
        }
        ui.label(ui::job(&[Run(s, font(14.0, Weight::Medium), color)], f32::INFINITY));
    });
}

/// La imagen del otro PC, lista para egui. Si egui ya ha soltado la anterior y mide lo
/// mismo, se escribe encima: reservar varios megas en cada una costaba más que copiarla.
fn picture_for_egui(last: &mut Arc<egui::ColorImage>, size: [usize; 2], rgba: &[u8]) -> Arc<egui::ColorImage> {
    match Arc::get_mut(last).filter(|i| i.size == size) {
        Some(img) => img.as_raw_mut().copy_from_slice(rgba),
        None => *last = Arc::new(egui::ColorImage::from_rgba_premultiplied(size, rgba)),
    }
    last.clone()
}

/// Imagen recortada para llenar `rect` sin deformarse (como `object-fit: cover`).
fn paint_cover(ui: &Ui, tex: &egui::TextureHandle, rect: Rect, radius: CornerRadius, tint: Color32) {
    let size = tex.size_vec2();
    let (ra, ta) = (rect.width() / rect.height().max(1.0), size.x / size.y.max(1.0));
    let uv = if ta > ra {
        let w = ra / ta;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = ta / ra;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    };
    egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).uv(uv).corner_radius(radius).tint(tint).paint_at(ui, rect);
}

/// Tarjeta grande de dos partes: a la izquierda la última imagen de su pantalla (o
/// su código si no hay), a la derecha el panel azul. Devuelve el hueco del panel.
fn split_card(ui: &mut Ui, p: &Palette, rect: Rect, thumb: Option<&egui::TextureHandle>, code: &str, dim: bool, content: f32) -> Rect {
    let r = 28u8;
    let stacked = rect.width() < 760.0;
    let (img, panel) = if stacked {
        // La imagen cede sitio a lo que se lee: los botones tienen que verse siempre.
        let h = (rect.height() * 0.38).clamp(140.0, 320.0).min(rect.height() - content - 40.0).max(56.0);
        (Rect::from_min_size(rect.min, vec2(rect.width(), h)), Rect::from_min_max(pos2(rect.left(), rect.top() + h), rect.max))
    } else {
        let pw = (rect.width() / 2.35).max(380.0f32.min(rect.width() * 0.6));
        (Rect::from_min_max(rect.min, pos2(rect.right() - pw, rect.bottom())), Rect::from_min_max(pos2(rect.right() - pw, rect.top()), rect.max))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(r), p.brand_screen);
    let img_radius = if stacked { CornerRadius { nw: r, ne: r, sw: 0, se: 0 } } else { CornerRadius { nw: r, ne: 0, sw: r, se: 0 } };
    match thumb {
        Some(t) => paint_cover(ui, t, img, img_radius, if dim { Color32::from_gray(150) } else { Color32::WHITE }),
        None => {
            ui.painter().rect_filled(img, img_radius, p.peer_slot);
            let size = (img.width() * 0.13).clamp(40.0, 96.0);
            let size = fit_size(ui, "000 000 000", Weight::Bold, size, img.width() - 48.0);
            let c = img.center();
            if img.height() < 120.0 {
                ui.painter().text(c, Align2::CENTER_CENTER, tf!("Su código: {}", "Their code: {}", format_code(code)), font(22.0, Weight::Semibold), p.on_peer);
            } else {
            ui.painter().text(c - vec2(0.0, size * 0.62), Align2::CENTER_BOTTOM, tr("Su código", "Their code"), font(22.0, Weight::Medium), p.on_peer);
            ui.painter().text(c + vec2(0.0, size * 0.1), Align2::CENTER_CENTER, format_code(code), font(size, Weight::Bold), p.on_peer);
            }
        }
    }
    let pad = if panel.width() < 440.0 { 28.0 } else { 48.0 };
    let pad_y = if stacked && panel.height() < content + 56.0 { 16.0 } else { 28.0 };
    Rect::from_min_max(panel.min + vec2(pad, pad_y), panel.max - vec2(pad, pad_y))
}

fn weekday(d: chrono::Weekday) -> &'static str {
    let i = d.num_days_from_monday() as usize;
    tr(
        ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"][i],
        ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][i],
    )
}

fn month(month0: u32) -> &'static str {
    let i = month0 as usize;
    tr(
        ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"][i],
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][i],
    )
}

/// «Hoy», «Ayer», «El sábado» o «12 dic».
fn day_text(ts: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    match (Local::now().date_naive() - t.date_naive()).num_days() {
        0 => tr("Hoy", "Today").into(),
        1 => tr("Ayer", "Yesterday").into(),
        2..=6 => tf!("El {}", "{}", weekday(t.weekday())),
        _ => format!("{} {}", t.day(), month(t.month0())),
    }
}

/// Guarda en segundo plano la imagen de la pantalla de `code` (800 px de ancho como
/// mucho) y avisa por `done` al terminar.
fn save_screen(code: String, w: usize, h: usize, px: Vec<u8>, done: std::sync::mpsc::Sender<String>) {
    let _ = std::thread::Builder::new().name("desk-captura".into()).spawn(move || {
        let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, px) else { return };
        let tw = 800u32.min(w as u32).max(1);
        let th = ((h as u32) * tw / (w as u32).max(1)).max(1);
        let small = image::imageops::thumbnail(&img, tw, th);
        let mut out = std::io::Cursor::new(Vec::new());
        if small.write_to(&mut out, image::ImageFormat::Png).is_ok() && crate::store::write_atomic(&crate::store::screen_path(&code), out.get_ref()).is_ok() {
            let _ = done.send(code);
        }
    });
}

// ---------------------------------------------------------------------------
// Inicio.

impl DeskApp {
    fn title_bar(&mut self, ui: &mut Ui, p: &Palette, top: f32) {
        let width = ui.ctx().content_rect().width();
        let bar = Rect::from_min_size(pos2(0.0, top), vec2(width, 44.0));
        ui::drag_area(ui, Rect::from_min_max(bar.min, pos2(bar.right() - 138.0 - 98.0, bar.bottom())));
        ui::logo(ui.painter(), Rect::from_min_size(pos2(16.0, top + 13.0), vec2(18.0, 18.0)));
        ui.painter().text(pos2(44.0, top + 22.0), Align2::LEFT_CENTER, "Reflex Desk", font(14.0, Weight::Semibold), p.on_peer);
        if self.view == View::Home {
            let r = Rect::from_min_size(pos2(width - 138.0 - 98.0, top), vec2(98.0, 44.0));
            let resp = ui.interact(r, ui.scope_id().with("ajustes"), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, p.peer_slot);
            }
            ui::icon(ui.painter(), Icon::Sliders, Rect::from_center_size(pos2(r.left() + 14.0 + 8.0, r.center().y), vec2(16.0, 16.0)), p.on_peer);
            ui.painter().text(pos2(r.left() + 14.0 + 16.0 + 8.0, r.center().y), Align2::LEFT_CENTER, tr("Ajustes", "Settings"), font(13.0, Weight::Medium), p.on_peer);
            if resp.clicked() {
                self.view = View::Settings;
            }
        }
        if let Some(a) = ui::window_buttons(ui, p, width, top) {
            ui::apply_window_action(ui.ctx(), a);
        }
    }

    /// Última imagen guardada de la pantalla de un equipo, como textura.
    fn thumb(&mut self, ctx: &egui::Context, code: &str) -> Option<egui::TextureHandle> {
        if !self.store.settings.save_screens {
            return None;
        }
        if let Some(t) = self.thumbs.get(code) {
            return t.clone();
        }
        let tex = std::fs::read(crate::store::screen_path(code)).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
            let img = img.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            ctx.load_texture(format!("pantalla-{code}"), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR)
        });
        self.thumbs.insert(code.to_string(), tex.clone());
        tex
    }

    /// Inicio «Conexiones rápidas»: arriba tu código y el campo para conectar, debajo
    /// las tarjetas de tus equipos o la tarjeta grande de la llamada en curso.
    fn home_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        if matches!(self.call.state, State::Incoming { .. } | State::Connecting { role: Role::Helped, .. }) {
            self.request_view(ui, p, acts);
            return;
        }
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            let full = ui.max_rect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let origin = ui.min_rect().top();
                let width = full.width();
                self.title_bar(ui, p, origin);
                let margin = if width < 640.0 { 20.0 } else if width < 1000.0 { 40.0 } else { 56.0 };
                let inner_w = width - margin * 2.0;
                let two = inner_w >= 760.0;
                let right_w = if two { (inner_w * 0.35).clamp(300.0, 460.0) } else { inner_w };
                let left_w = if two { inner_w - right_w - 64.0 } else { inner_w };
                let top = origin + 44.0 + 36.0;

                let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(margin, top), vec2(left_w, 1000.0))).layout(egui::Layout::top_down(egui::Align::Min)));
                c.spacing_mut().item_spacing = vec2(10.0, 0.0);
                self.code_column(&mut c, p, width, acts);
                let left_bottom = c.min_rect().bottom();
                let right_top = if two { top } else { left_bottom + 40.0 };
                let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(width - margin - right_w, right_top), vec2(right_w, 1000.0))).layout(egui::Layout::top_down(egui::Align::Min)));
                c.spacing_mut().item_spacing = vec2(10.0, 0.0);
                self.connect_column(&mut c, p, acts);
                let head_bottom = left_bottom.max(c.min_rect().bottom());

                let bottom_limit = origin + full.height() - 16.0;
                let calling = matches!(self.call.state, State::Calling { .. } | State::Connecting { role: Role::Helper, .. });
                let bottom = if calling || self.call.outcome.is_some() {
                    let card_top = head_bottom + 52.0;
                    let rect = Rect::from_min_max(pos2(margin, card_top), pos2(width - margin, bottom_limit.max(card_top + 400.0)));
                    self.call_card(ui, p, rect, acts);
                    rect.bottom()
                } else {
                    let heading = head_bottom + 64.0;
                    ui.painter().text(pos2(margin, heading), Align2::LEFT_TOP, tr("Conexiones rápidas", "Quick connections"), font(22.0, Weight::Semibold), p.on_peer);
                    self.quick_grid(ui, p, heading + 30.0 + 18.0, margin, inner_w, bottom_limit, acts)
                };
                ui.allocate_rect(Rect::from_min_max(pos2(0.0, origin), pos2(width, bottom + 16.0)), Sense::hover());
            });
        });
        self.add_dialog(ui, p);
        self.device_menu(ui, p, acts);
    }

    /// Columna de la izquierda: tu código, sin servidor o «¿Cambiar el código?».
    fn code_column(&mut self, ui: &mut Ui, p: &Palette, width: f32, acts: &mut Vec<Act>) {
        let my_code = self.identity.lock().unwrap().code.clone();
        let w = ui.available_width();
        let big = (width * 0.084).clamp(72.0, 120.0);
        let note_w = w.min(520.0);
        if let Link::Offline { retry_at } = self.link {
            let retry = retry_at.saturating_duration_since(Instant::now()).as_secs();
            status(ui, Some(Icon::WifiOff), tr("Sin conexión con el servidor", "Can't reach the server"), p.danger);
            gap(ui, 6.0);
            let size = fit_size(ui, "000 000 000", Weight::Bold, big, w);
            text(ui, &format_code(&my_code), size, Weight::Bold, p.on_peer.gamma_multiply(0.4));
            gap(ui, 10.0);
            ui.label(ui::job(&[Run(tr("Tu código no funciona hasta que vuelva la conexión. Comprueba el wifi o el cable.", "Nobody can use your code until you're back online. Check your Wi-Fi or network cable."), font(15.0, Weight::Regular), p.on_peer)], note_w));
            gap(ui, 22.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if Button::new(tr("Reintentar ahora", "Retry now"), Variant::Primary).show(ui, p).clicked() {
                    self.signal.send(Command::RetryNow);
                    self.link = Link::Connecting;
                }
                if retry > 0 {
                    status(ui, None, &tf!("Otro intento en {retry} s", "Retrying in {retry} s"), p.on_peer);
                }
            });
        } else if self.confirm_new_code {
            text(ui, tr("Código nuevo", "New code"), 22.0, Weight::Semibold, p.on_peer);
            gap(ui, 10.0);
            let title = tf!("¿Cambiar el {} por otro?", "Replace {} with a new code?", format_code(&my_code).replace(' ', "\u{a0}")); // el código, sin partir
            ui.label(ui::job(&[Run(&title, font((width * 0.035).clamp(34.0, 50.0), Weight::Bold), p.on_peer)], w));
            gap(ui, 12.0);
            ui.label(ui::job(&[Run(tr("El de ahora dejará de servir. Quien te tenga guardado tendrá que pedirte el nuevo.", "Your current code will stop working. Anyone who saved it will need the new one from you."), font(15.0, Weight::Regular), p.on_peer)], note_w));
            gap(ui, 22.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if Button::new(tr("Cambiarlo", "Get a new code"), Variant::Primary).show(ui, p).clicked() {
                    acts.push(Act::NewCode);
                }
                if Button::new(tr("Dejarlo como está", "Keep this one"), Variant::Quiet).show(ui, p).clicked() {
                    self.confirm_new_code = false;
                }
            });
        } else {
            let connecting = self.link == Link::Connecting;
            let never = self.store.settings.accept == crate::store::AcceptMode::Never;
            text(ui, tr("Tu código", "Your code"), 22.0, Weight::Semibold, p.on_peer);
            gap(ui, 4.0);
            let size = fit_size(ui, "000 000 000", Weight::Bold, big, w);
            text(ui, &format_code(&my_code), size, Weight::Bold, if connecting { p.on_peer.gamma_multiply(0.5) } else { p.on_peer });
            gap(ui, 8.0);
            let note = if never { tr("Ahora no aceptas conexiones. Puedes cambiarlo en Ajustes.", "You're not accepting connections. You can change this in Settings.") } else { tr("Díctaselo a quien vaya a conectarse. Nadie entra sin que lo aceptes.", "Share it with the person who's going to connect. Nobody gets in unless you accept.") };
            ui.label(ui::job(&[Run(note, font(15.0, Weight::Regular), p.on_peer)], note_w));
            gap(ui, 22.0);
            let mut copied = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let just = self.copied_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                if just {
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
                if Button::new(if just { tr("Copiado", "Copied") } else { tr("Copiar", "Copy") }, Variant::Primary).show(ui, p).clicked() {
                    ui.ctx().copy_text(format_code(&my_code));
                    copied = true;
                }
                if Button::new(tr("Código nuevo", "New code"), Variant::Quiet).show(ui, p).clicked() {
                    self.confirm_new_code = true;
                }
                if connecting {
                    status(ui, None, tr("Conectando", "Connecting"), p.on_peer);
                }
            });
            if copied {
                self.copied_at = Some(Instant::now());
            }
        }
    }

    /// Columna de la derecha: «Conectar a otro PC».
    fn connect_column(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        let w = ui.available_width();
        let busy = match &self.call.state {
            State::Calling { to, .. } => Some(to.clone()),
            State::Connecting { remote, .. } => Some(remote.code.clone()),
            _ => None,
        };
        let ready = self.link == Link::Ready;
        let offline = matches!(self.link, Link::Offline { .. });
        text(ui, tr("Conectar a otro PC", "Connect to another PC"), 22.0, Weight::Semibold, p.on_peer);
        gap(ui, 12.0);
        let mut input = match &busy {
            Some(code) => format_code(code),
            None => std::mem::take(&mut self.code_input),
        };
        let enabled = busy.is_none() && !offline;
        let size = fit_size(ui, "000 000 000", Weight::Bold, 34.0, w - 40.0);
        let resp = ui::field_fill(ui, p, &mut input, vec2(w, 80.0), font(size, Weight::Bold), "000 000 000", enabled, false, 14.0, p.band);
        if busy.is_some() {
            input = std::mem::take(&mut self.code_input);
        } else if resp.changed() {
            ui::group_code(ui.ctx(), &resp, &mut input);
        }
        let target = parse_code(&input);
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        gap(ui, 22.0);
        let go = Button::new(tr("Conectar", "Connect"), Variant::Primary).enabled(target.is_some() && ready && busy.is_none()).show(ui, p);
        if (go.clicked() || enter) && ready && busy.is_none() {
            if let Some(t) = &target {
                acts.push(Act::Call(t.clone()));
            }
        }
        self.code_input = input;
    }

    /// Tarjeta grande mientras llamas, conectas o después de una llamada fallida.
    fn call_card(&mut self, ui: &mut Ui, p: &Palette, rect: Rect, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let code = match &self.call.state {
            State::Calling { to, .. } => to.clone(),
            State::Connecting { remote, .. } => remote.code.clone(),
            _ => self.last_called.clone().unwrap_or_default(),
        };
        let name = self.name_of(&code, "");
        let thumb = self.thumb(&ctx, &code);
        let off = self.call.is_idle() && matches!(self.call.outcome, Some(Outcome::Offline));
        let panel = split_card(ui, p, rect, thumb.as_ref(), &code, off, 0.0);
        let title_size = (ctx.content_rect().width() * 0.035).clamp(34.0, 50.0);
        let title_size = if panel.width() < 360.0 { 30.0 } else { title_size };
        let secs = self.call.seconds_left().unwrap_or(0);
        let state = match &self.call.state {
            State::Calling { .. } => CallKind::Calling,
            State::Connecting { .. } => CallKind::Connecting,
            _ => CallKind::Other,
        };
        let outcome = self.call.outcome.clone();
        let last_seen = self.store.device(&code).and_then(|d| d.last_seen);
        centered(ui, panel, "llamada", |ui| {
            let w = ui.available_width().min(460.0);
            let line = |ui: &mut Ui, ic: Option<Icon>, s: &str, title: &str, note: &str| {
                status(ui, ic, s, p.on_brand_soft);
                gap(ui, 10.0);
                ui.label(ui::job(&[Run(title, font(title_size, Weight::Bold), p.on_brand)], w));
                gap(ui, 12.0);
                ui.label(ui::job(&[Run(note, font(15.0, Weight::Regular), p.on_brand_soft)], w));
                gap(ui, 24.0);
            };
            match state {
                CallKind::Calling => {
                    line(ui, None, &tf!("Quedan {secs} s", "{secs} s left"), &tf!("Llamando a {name}", "Calling {name}"), tr("Le ha aparecido tu petición en su Reflex Desk. Si no contesta, se cancela sola.", "They can see your request in Reflex Desk. If they don't answer, the call ends automatically."));
                    if Button::new(tr("Cancelar", "Cancel"), Variant::Ghost).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                }
                CallKind::Connecting => {
                    line(ui, None, tr("Ha aceptado", "Accepted"), &tf!("Conectando con {name}", "Connecting to {name}"), tr("Buscando el camino directo entre los dos PC. Tarda unos segundos.", "Setting up a direct connection between the two PCs. This takes a few seconds."));
                    if Button::new(tr("Cancelar", "Cancel"), Variant::Ghost).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                }
                CallKind::Other => {
                    let Some(o) = &outcome else { return };
                    let (ic, s, title, note): (Option<Icon>, String, String, String) = match o {
                        Outcome::Rejected => (Some(Icon::CircleX), tr("Conexión rechazada", "Request declined").into(), tf!("{name} ha dicho que no", "{name} declined"), tr("Mejor hablad antes de volver a intentarlo.", "Check with them before you try again.").into()),
                        Outcome::NoAnswer => (Some(Icon::Clock), tr("Han pasado 30 segundos", "No answer after 30 seconds").into(), tf!("{name} no ha contestado", "{name} didn't answer"), tr("Puede que no esté delante del PC.", "They might be away from their PC.").into()),
                        Outcome::Offline => (Some(Icon::Info), last_seen_text(last_seen), tf!("{name} no está disponible", "{name} isn't available"), tr("Para entrar, ese PC tiene que estar encendido, con Reflex Desk abierto y alguien delante que lo acepte.", "That PC needs to be on, with Reflex Desk open and someone there to accept.").into()),
                        Outcome::Busy => (Some(Icon::Clock), tr("Ya está en otra conexión", "Already in a session").into(), tf!("{name} está ocupado", "{name} is busy"), tr("Ese PC tiene ahora otra conexión. Prueba cuando termine.", "That PC is in another session. Try again when it's over.").into()),
                        Outcome::KeyChanged { .. } => (Some(Icon::ShieldAlert), tr("Su identidad ha cambiado", "Identity changed").into(), tr("No es el PC de siempre", "This may not be the same PC").into(), tr("Contesta con otra clave. Puede que haya reinstalado Reflex Desk o que alguien se haya quedado con su código. Confírmalo con esa persona antes de entrar.", "Its security key is different from last time. They may have reinstalled Reflex Desk, or someone else could be using their code. Check with them before you connect.").into()),
                        Outcome::Tampered => (Some(Icon::ShieldAlert), tr("La identidad no cuadra", "Identity check failed").into(), tr("Se ha cortado por seguridad", "Connection blocked for your safety").into(), tr("Lo que ha llegado no coincide con la clave de ese PC. Vuelve a intentarlo; si se repite, no entres.", "The response doesn't match that PC's security key. Try again, and if it keeps happening, don't connect.").into()),
                        Outcome::NoRoute => (Some(Icon::WifiOff), tr("No hay camino directo", "No direct connection").into(), tr("No se ha podido conectar", "Couldn't connect").into(), tr("Alguna de las dos redes no deja la conexión directa entre PC. Prueba desde otra red o con los dos PC en la misma.", "One of the two networks is blocking direct connections. Try a different network, or put both PCs on the same one.").into()),
                        Outcome::RateLimited | Outcome::Blocked => (Some(Icon::Clock), tr("Demasiados intentos", "Too many attempts").into(), tr("Espera un poco", "Wait a moment").into(), outcome_text(o)),
                        _ => (Some(Icon::TriangleAlert), tr("Algo ha fallado", "Something went wrong").into(), tr("No se ha podido conectar", "Couldn't connect").into(), outcome_text(o)),
                    };
                    line(ui, ic, &s, &title, &note);
                    let retry = !matches!(o, Outcome::Offline | Outcome::KeyChanged { .. } | Outcome::RateLimited | Outcome::Blocked);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if let Outcome::KeyChanged { code, pubkey } = o {
                            if Button::new(tr("Es el mismo PC: entrar", "I trust this PC, connect"), Variant::OnBrand).show(ui, p).clicked() {
                                acts.push(Act::TrustAgain(code.clone(), pubkey.clone()));
                            }
                        } else if retry && !code.is_empty() && Button::new(tr("Volver a llamar", "Call again"), Variant::OnBrand).show(ui, p).clicked() {
                            acts.push(Act::Call(code.clone()));
                        }
                        if Button::new(tr("Cerrar", "Close"), Variant::Ghost).show(ui, p).clicked() {
                            acts.push(Act::DismissOutcome);
                        }
                    });
                }
            }
        });
    }

    /// Petición entrante (o conectando tras aceptarla): la tarjeta a toda la ventana.
    fn request_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            let full = ui.max_rect();
            self.title_bar(ui, p, full.top());
            let ctx = ui.ctx().clone();
            let rect = Rect::from_min_max(pos2(full.left() + 12.0, full.top() + 44.0), full.max - vec2(12.0, 12.0));
            let (remote, trust) = match &self.call.state {
                State::Incoming { remote, trust, .. } => (remote.clone(), Some(*trust)),
                State::Connecting { remote, .. } => (remote.clone(), None),
                _ => return,
            };
            let name = self.name_of(&remote.code, &remote.name);
            let thumb = if trust == Some(Trust::Unknown) { None } else { self.thumb(&ctx, &remote.code) };
            let panel = split_card(ui, p, rect, thumb.as_ref(), &remote.code, false, self.request_h);
            let title_size = (full.width() * 0.035).clamp(34.0, 50.0);
            let title_size = if panel.width() < 380.0 || full.height() < 720.0 { 28.0 } else { title_size };
            let secs = self.call.seconds_left().unwrap_or(0);
            let mut perms = self.perms;
            if self.my_screens.1.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                let mut list = crate::capture::monitors();
                list.extend(debug_screens(list.len()));
                self.my_screens = (list, Some(Instant::now()));
                let list = &self.my_screens.0;
                self.hidden_screens.retain(|n| list.iter().any(|m| m.name == *n));
                if list.iter().all(|m| self.hidden_screens.contains(&m.name)) {
                    self.hidden_screens.clear();
                }
            }
            let my_screens = &self.my_screens.0;
            let hidden = &mut self.hidden_screens;
            let ask_admin = &mut self.ask_admin;
            let numbers = &mut self.show_numbers;
            let numbers_hover = &mut self.numbers_hover;
            // Si aun así no cabe, se puede bajar con la rueda.
            let mut area = ui.new_child(UiBuilder::new().max_rect(panel));
            let fits = self.request_h <= panel.height() + 0.5;
            let bar = if fits { egui::scroll_area::ScrollBarVisibility::AlwaysHidden } else { egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded };
            let out = egui::ScrollArea::vertical().scroll_bar_visibility(bar).auto_shrink(false).show(&mut area, |ui| {
            let at = Rect::from_min_size(ui.min_rect().min, panel.size());
            let h = centered(ui, at, "peticion", |ui| {
                let w = ui.available_width().min(480.0);
                let small = full.height() < 720.0;
                let Some(trust) = trust else {
                    status(ui, None, tr("Conectando los dos PC", "Connecting the two PCs"), p.on_brand_soft);
                    gap(ui, 10.0);
                    ui.label(ui::job(&[Run(&tf!("{name} va a entrar", "{name} is connecting"), font(title_size, Weight::Bold), p.on_brand)], w));
                    gap(ui, 12.0);
                    ui.label(ui::job(&[Run(tr("En unos segundos verás el aviso de que está dentro. Puedes cortar cuando quieras.", "You'll see a notice once they're in. You can disconnect them at any time."), font(15.0, Weight::Regular), p.on_brand_soft)], w));
                    gap(ui, 24.0);
                    if Button::new(tr("Cortar", "Disconnect"), Variant::Ghost).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                    return;
                };
                ui.label(ui::job(&[Run(&tf!("Se rechaza sola en {secs} s", "Declines automatically in {secs} s"), font(14.0, Weight::Semibold), p.on_brand_soft)], w));
                gap(ui, 10.0);
                ui.label(ui::job(&[Run(&tf!("{name} quiere entrar en tu PC", "{name} wants to connect to your PC"), font(title_size, Weight::Bold), p.on_brand)], w));
                gap(ui, 12.0);
                let (ic, color, msg) = match trust {
                    Trust::Known => (Icon::ShieldCheck, p.ok_on_brand, tr("Lo tienes guardado y su clave es la de siempre", "Saved PC, identity verified")),
                    Trust::Unknown => (Icon::UserPlus, p.warn_on_brand, tr("Es la primera vez. Comprueba que el código es el suyo.", "First time connecting. Make sure this is their code.")),
                    Trust::KeyChanged => (Icon::ShieldAlert, p.danger_on_brand, tr("Su clave ha cambiado, puede que no sea la misma persona. Si no esperabas la llamada, recházala.", "Their security key has changed, so this may be someone else. If you weren't expecting them, decline.")),
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 22.0), Sense::hover());
                    ui::icon(ui.painter(), ic, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), color);
                    let (tw, ink) = match trust {
                        Trust::Known => (Weight::Regular, p.on_brand_soft),
                        Trust::Unknown => (Weight::Medium, p.warn_on_brand),
                        Trust::KeyChanged => (Weight::Medium, p.on_brand),
                    };
                    ui.add(egui::Label::new(ui::job(&[Run(msg, font(15.0, tw), ink)], w - 26.0)).wrap());
                });
                gap(ui, if small { 14.0 } else { 20.0 });
                // Lo de siempre en un bloque; lo de administrador, aparte.
                let row = if small { 38.0 } else { 46.0 };
                ui::ask_group(ui, p, w, row, &mut [
                    ui::Ask { on: &mut perms.control, icon: Icon::Cursor, text: tr("Puede usar tu ratón y teclado", "Control your mouse and keyboard"), note: "", enabled: true },
                    ui::Ask { on: &mut perms.clipboard, icon: Icon::Clipboard, text: tr("Puede usar tu portapapeles", "Use your clipboard"), note: "", enabled: true },
                    ui::Ask { on: &mut perms.audio, icon: Icon::Volume, text: tr("Puede escuchar el audio de tu PC", "Hear your PC's sound"), note: "", enabled: true },
                ]);
                gap(ui, 8.0);
                *ask_admin &= perms.control && crate::admin::NEEDED;
                if crate::platform::SYSTEM_ASKS {
                    // El segundo aviso, el del escritorio, se explica antes de que salga.
                    let text = if perms.control { tr("Al aceptar, tu sistema te pedirá confirmarlo: marca la pantalla y activa el interruptor que permite controlarla.", "Your system will ask you to confirm. Select the screen and turn on the switch that allows remote control.") } else { tr("Al aceptar, tu sistema te pedirá confirmarlo: marca la pantalla que quieres enseñar.", "Your system will ask you to confirm. Select the screen you want to share.") };
                    ui.add(egui::Label::new(ui::job(&[Run(text, font(14.0, Weight::Regular), p.on_brand_soft)], w)).wrap());
                }
                if let Some(text) = missing_permissions_note(perms.control) {
                    ui.add(egui::Label::new(ui::job(&[Run(text, font(14.0, Weight::Regular), p.on_brand_soft)], w)).wrap());
                }
                let note = if perms.control { tr("Al aceptar, Windows te pedirá confirmarlo", "Windows will ask you to confirm") } else { tr("Necesita el ratón y el teclado", "Requires mouse and keyboard control") };
                if crate::admin::NEEDED {
                    ui::ask_group(ui, p, w, if small { 50.0 } else { 60.0 }, &mut [ui::Ask { on: ask_admin, icon: Icon::Shield, text: tr("Puede usar ventanas de administrador", "Use administrator windows"), note, enabled: perms.control }]);
                }
                if my_screens.len() > 1 {
                    gap(ui, if small { 12.0 } else { 18.0 });
                    // Hasta tres, colocadas como en Windows; con más, en línea.
                    let n = my_screens.len();
                    let tile = if small { 40.0 } else { 58.0 };
                    let rects = if n <= 3 {
                        desk_rects(my_screens, w, tile)
                    } else {
                        let cols = n.min(6);
                        row_rects(n, cols, vec2(((w + 6.0) / cols as f32 - 6.0).min(104.0), tile))
                    };
                    let shown = |m: &crate::capture::Monitor| !hidden.contains(&m.name);
                    let last = my_screens.iter().filter(|m| shown(m)).count() == 1;
                    let tiles: Vec<_> = my_screens.iter().enumerate().map(|(i, m)| share_tile(i + 1, m, shown(m), false, last)).collect();
                    let top = ui.cursor().top();
                    let picked = share_tiles(ui, p, &tiles, &rects, w, true, false);
                    // El número sale en cada pantalla al acercar el ratón a estas, y aguanta
                    // un momento para que no parpadee al pasar de una a otra.
                    let block = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                    if ui.rect_contains_pointer(block) || (cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_NUMEROS").is_some()) {
                        *numbers_hover = Some(Instant::now());
                    }
                    // Las ventanas se quedan preparadas mientras dura la petición: crearlas y
                    // quitarlas cada vez que pasaba el ratón hacía parpadear los números.
                    let visible = numbers_hover.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                    *numbers = my_screens.iter().zip(&tiles).map(|(m, t)| ScreenNumber::new(m, t, visible)).collect();
                    if visible {
                        ui.ctx().request_repaint_after(Duration::from_millis(200));
                    }
                    if let Some(m) = picked.map(|i| &my_screens[i]) {
                        if !hidden.remove(&m.name) {
                            hidden.insert(m.name.clone());
                        }
                    }
                }
                gap(ui, 20.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if trust == Trust::KeyChanged {
                        if Button::new(tr("Rechazar", "Decline"), Variant::OnBrand).show(ui, p).clicked() {
                            acts.push(Act::Reject);
                        }
                        if Button::new(tr("Dejar entrar igualmente", "Accept anyway"), Variant::Ghost).show(ui, p).clicked() {
                            acts.push(Act::Accept(perms, *ask_admin));
                        }
                    } else {
                        if Button::new(tr("Dejar entrar", "Accept"), Variant::OnBrand).show(ui, p).clicked() {
                            acts.push(Act::Accept(perms, *ask_admin));
                        }
                        if Button::new(tr("Rechazar", "Decline"), Variant::Ghost).show(ui, p).clicked() {
                            acts.push(Act::Reject);
                        }
                    }
                });
            });
            ui.advance_cursor_after_rect(Rect::from_min_size(at.min, vec2(at.width(), h.max(at.height()))));
            h
            });
            self.request_h = out.inner;
            self.perms = perms;
        });
    }

    /// Tus equipos como tarjetas: la del último con el que te conectaste, grande; las
    /// demás pequeñas, y al final «Añadir equipo». Devuelve dónde acaba.
    fn quick_grid(&mut self, ui: &mut Ui, p: &Palette, top: f32, x0: f32, w: f32, bottom_limit: f32, acts: &mut Vec<Act>) -> f32 {
        let ctx = ui.ctx().clone();
        if self.store.devices.is_empty() {
            let h = (bottom_limit - top).clamp(240.0, 320.0);
            let rect = Rect::from_min_size(pos2(x0, top), vec2(w, h));
            ui.painter().rect_filled(rect, CornerRadius::same(28), p.peer_slot);
            let inner = rect.shrink2(vec2(if w < 600.0 { 28.0 } else { 48.0 }, 28.0));
            let mut open = false;
            centered(ui, inner, "sin-equipos", |ui| {
                let tw = ui.available_width().min(560.0);
                ui.label(ui::job(&[Run(tr("Aún no hay ninguna", "Nothing here yet"), font(34.0, Weight::Bold), p.on_peer)], tw));
                gap(ui, 10.0);
                ui.label(ui::job(&[Run(tr("Cuando te conectes a un PC, se quedará aquí para volver a entrar con un clic.", "PCs you connect to will show up here, so you can reconnect in one click."), font(15.0, Weight::Regular), p.on_peer)], tw));
                gap(ui, 22.0);
                open = Button::new(tr("Añadir equipo", "Add PC"), Variant::Primary).show(ui, p).clicked();
            });
            if open {
                self.adding = Some((String::new(), String::new()));
            }
            return rect.bottom();
        }
        // El más reciente primero; los que nunca se han usado, al final.
        let mut devices = self.store.devices.clone();
        let last = |code: &str| self.store.last_session(code).map(|h| h.started).unwrap_or(i64::MIN);
        devices.sort_by_key(|d| std::cmp::Reverse(last(&d.code)));
        let gap_px = 12.0;
        let n = devices.len() + 1; // y «Añadir equipo»
        let mut rects = Vec::with_capacity(n);
        let bottom;
        if w >= 760.0 {
            let unit = (w - gap_px * 3.0) / 4.0;
            let row_h = ((bottom_limit - top - gap_px) / 2.0).clamp(150.0, 300.0);
            rects.push(Rect::from_min_size(pos2(x0, top), vec2(unit * 2.0 + gap_px, row_h * 2.0 + gap_px)));
            for i in 1..n {
                let r = if i <= 4 {
                    let (col, row) = ((i - 1) % 2, (i - 1) / 2);
                    Rect::from_min_size(pos2(x0 + (unit + gap_px) * (2 + col) as f32, top + (row_h + gap_px) * row as f32), vec2(unit, row_h))
                } else {
                    let (col, row) = ((i - 5) % 4, (i - 5) / 4);
                    Rect::from_min_size(pos2(x0 + (unit + gap_px) * col as f32, top + (row_h + gap_px) * (2 + row) as f32), vec2(unit, row_h))
                };
                rects.push(r);
            }
        } else {
            let unit = (w - gap_px) / 2.0;
            let row_h = 190.0;
            rects.push(Rect::from_min_size(pos2(x0, top), vec2(w, 280.0)));
            for i in 1..n {
                let (col, row) = ((i - 1) % 2, (i - 1) / 2);
                rects.push(Rect::from_min_size(pos2(x0 + (unit + gap_px) * col as f32, top + 280.0 + gap_px + (row_h + gap_px) * row as f32), vec2(unit, row_h)));
            }
        }
        bottom = rects.iter().map(|r| r.bottom()).fold(top, f32::max);
        for (i, d) in devices.iter().enumerate() {
            let thumb = self.thumb(&ctx, &d.code);
            self.quick_card(ui, p, rects[i], d, i == 0, thumb.as_ref(), acts);
        }
        // «Añadir equipo».
        let r = rects[n - 1];
        let resp = ui.interact(r, ui.scope_id().with("anadir-equipo"), Sense::click());
        let fill = if resp.hovered() { p.peer_slot.lerp_to_gamma(p.on_peer, 0.06) } else { p.peer_slot };
        ui.painter().rect_filled(r, CornerRadius::same(20), fill);
        ui::focus_ring(ui, p, &resp, r, 20.0);
        ui::icon(ui.painter(), Icon::Plus, Rect::from_center_size(r.center() - vec2(0.0, 14.0), vec2(22.0, 22.0)), p.on_peer);
        ui.painter().text(r.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, tr("Añadir equipo", "Add PC"), font(15.0, Weight::Semibold), p.on_peer);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            self.adding = Some((String::new(), String::new()));
        }
        bottom
    }

    fn quick_card(&mut self, ui: &mut Ui, p: &Palette, rect: Rect, d: &crate::store::Device, big: bool, thumb: Option<&egui::TextureHandle>, acts: &mut Vec<Act>) {
        let ready = self.link == Link::Ready;
        let online = self.store.online.contains(&d.code);
        let radius = if big { 28u8 } else { 20u8 };
        let footer_h = if big { 102.0 } else { 74.0 };
        let resp = ui.interact(rect, ui.scope_id().with(("tarjeta", &d.code)), Sense::click());
        let painter = ui.painter();
        let base = if resp.hovered() { p.brand_screen.lerp_to_gamma(p.on_brand, 0.06) } else { p.brand_screen };
        painter.rect_filled(rect, CornerRadius::same(radius), base);
        let img = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - footer_h));
        let img_radius = CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 };
        // Sin servidor o apagado: la imagen un poco más oscura, opaca (sin el azul de detrás).
        let dim = !ready || !online;
        match thumb {
            Some(t) => paint_cover(ui, t, img, img_radius, if dim && self.link != Link::Connecting { Color32::from_gray(150) } else { Color32::WHITE }),
            None => {
                ui.painter().rect_filled(img, img_radius, p.peer_slot);
            }
        }
        ui::focus_ring(ui, p, &resp, rect, radius as f32);
        if ready {
            let (label, bg, fg) = if online { (tr("Encendido", "Online"), p.on_brand, p.brand_screen) } else { (tr("Apagado", "Offline"), p.brand_screen, p.on_brand_soft) };
            let f = font(13.0, Weight::Semibold);
            let tw = ui::text_size(ui, label, &f).x;
            let pill = Rect::from_min_size(rect.min + vec2(if big { 20.0 } else { 12.0 }, if big { 20.0 } else { 12.0 }), vec2(tw + 24.0, 30.0));
            ui.painter().rect_filled(pill, CornerRadius::same(15), bg);
            ui.painter().text(pill.center(), Align2::CENTER_CENTER, label, f, fg);
        }
        // Pie: nombre, última conexión y los tres puntos.
        let pad_x = if big { 28.0 } else { 18.0 };
        let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - footer_h), rect.max);
        let dots = Rect::from_center_size(pos2(rect.right() - if big { 38.0 } else { 30.0 }, foot.center().y), vec2(44.0, 44.0));
        let name_w = dots.left() - 8.0 - (rect.left() + pad_x);
        let renaming = self.renaming.as_ref().is_some_and(|(c, _)| c == &d.code);
        let sub = match self.store.last_session(&d.code) {
            Some(h) => format!("{}, {}", day_text(h.started), duration_text(h.seconds)),
            None => tr("Aún no has entrado", "Never connected").into(),
        };
        let name_size = fit_size(ui, &d.name, Weight::Bold, if big { 34.0 } else { 20.0 }, name_w).max(13.0);
        let (name_y, sub_y) = if big { (foot.center().y - 12.0, foot.center().y + 20.0) } else { (foot.center().y - 9.0, foot.center().y + 15.0) };
        if renaming {
            let fr = Rect::from_min_size(pos2(rect.left() + pad_x - 6.0, foot.center().y - 20.0), vec2(name_w + 6.0, 40.0));
            let mut c = ui.new_child(UiBuilder::new().max_rect(fr));
            let (code, text_now) = self.renaming.as_mut().unwrap();
            let code = code.clone();
            let r = ui::field_fill(&mut c, p, text_now, fr.size(), font(16.0, Weight::Semibold), tr("Nombre", "Name"), true, false, 10.0, p.band);
            if self.rename_focus {
                r.request_focus();
                self.rename_focus = false;
            }
            let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            if escape {
                self.renaming = None;
            } else if r.lost_focus() || enter {
                let new_name = text_now.trim().to_string();
                if !new_name.is_empty() {
                    self.store.rename_device(&code, &new_name);
                }
                self.renaming = None;
            }
        } else {
            ui.painter().text(pos2(rect.left() + pad_x, name_y), Align2::LEFT_CENTER, &d.name, font(name_size, if big { Weight::Bold } else { Weight::Semibold }), p.on_brand);
            ui.painter().text(pos2(rect.left() + pad_x, sub_y), Align2::LEFT_CENTER, &sub, font(14.0, Weight::Medium), p.on_brand_soft);
        }
        let dresp = ui.interact(dots, ui.scope_id().with(("puntos", &d.code)), Sense::click());
        if dresp.hovered() {
            ui.painter().circle_filled(dots.center(), 22.0, p.on_brand_ghost);
        }
        for dy in [-6.0, 0.0, 6.0] {
            ui.painter().circle_filled(dots.center() + vec2(0.0, dy), 2.0, p.on_brand);
        }
        if resp.hovered() || dresp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Depuración: REFLEX_DESK_MENU abre el menú del primer equipo al arrancar.
        let debug_menu = std::env::var_os("REFLEX_DESK_MENU").is_some() && self.menu.is_none() && ui.ctx().cumulative_pass_nr() == 10;
        if dresp.clicked() || debug_menu {
            // Otro clic en los mismos puntos lo cierra.
            let open_here = self.menu.as_ref().is_some_and(|(c, _, _)| *c == d.code);
            self.menu = if open_here && !debug_menu { None } else { Some((d.code.clone(), dots, ui.ctx().cumulative_pass_nr())) };
        } else if resp.clicked() && !renaming && self.call.is_idle() && ready {
            acts.push(Act::Call(d.code.clone()));
        }
    }

    /// Menú de los tres puntos de una tarjeta.
    fn device_menu(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        let Some((code, dots, opened)) = self.menu.clone() else { return };
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        // Un globo que sale de los tres puntos: el «tallo» rodea los puntos y el menú
        // se apoya en él, hacia arriba si cabe y, si no, hacia abajo.
        let stem = Rect::from_center_size(dots.center(), vec2(44.0, 44.0));
        let up = stem.top() - MENU_H >= screen.top() + 8.0;
        let x = (stem.right() - MENU_W).max(screen.left() + 8.0);
        let menu = if up { Rect::from_min_size(pos2(x, stem.top() - MENU_H), vec2(MENU_W, MENU_H)) } else { Rect::from_min_size(pos2(x, stem.bottom()), vec2(MENU_W, MENU_H)) };
        let mut chosen = None;
        let area = egui::Area::new(ui.scope_id().with("menu-equipo")).order(egui::Order::Foreground).fixed_pos(menu.min).show(&ctx, |ui| {
            let painter = ui.painter().clone().with_clip_rect(screen);
            let shadow = egui::epaint::Shadow { offset: [0, 12], blur: 32, spread: 0, color: p.shadow };
            painter.add(shadow.as_shape(menu, CornerRadius::same(20)));
            painter.add(shadow.as_shape(stem, CornerRadius::same(22)));
            let (menu_r, stem_r) = if up {
                (CornerRadius { nw: 20, ne: 20, sw: 20, se: 0 }, CornerRadius { nw: 0, ne: 0, sw: 22, se: 22 })
            } else {
                (CornerRadius { nw: 20, ne: 0, sw: 20, se: 20 }, CornerRadius { nw: 22, ne: 22, sw: 0, se: 0 })
            };
            painter.rect_filled(menu, menu_r, p.band);
            painter.rect_filled(stem, stem_r, p.band);
            // Curva hacia dentro donde el tallo se une al menú, para que parezca una sola pieza.
            let f = 12.0;
            let (corner, sign) = if up { (pos2(stem.left(), stem.top()), 1.0) } else { (pos2(stem.left(), stem.bottom()), -1.0) };
            let center = corner + vec2(-f, sign * f);
            let mut pts = vec![corner];
            for i in 0..=12 {
                let a = std::f32::consts::FRAC_PI_2 * i as f32 / 12.0;
                pts.push(center + vec2(f * a.cos(), -sign * f * a.sin()));
            }
            painter.add(egui::Shape::convex_polygon(pts, p.band, egui::Stroke::NONE));
            for dy in [-6.0, 0.0, 6.0] {
                painter.circle_filled(dots.center() + vec2(0.0, dy), 2.0, p.ink);
            }
            let items: [(&str, Icon, Color32); 3] = [(tr("Conectar", "Connect"), Icon::Monitor, p.ink), (tr("Cambiar nombre", "Rename"), Icon::Pencil, p.ink), (tr("Olvidar equipo", "Remove PC"), Icon::Trash, p.danger)];
            for (i, (label, ic, color)) in items.iter().enumerate() {
                let r = Rect::from_min_size(menu.min + vec2(8.0, 8.0 + 44.0 * i as f32), vec2(MENU_W - 16.0, 44.0));
                let resp = ui.interact(r, ui.scope_id().with(("item", i)), Sense::click());
                if resp.hovered() {
                    painter.rect_filled(r, CornerRadius::same(12), p.well);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                ui::icon(&painter, *ic, Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(18.0, 18.0)), *color);
                painter.text(pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, *label, font(15.0, Weight::Medium), *color);
                if resp.clicked() {
                    chosen = Some(i);
                }
            }
            ui.allocate_rect(menu, Sense::hover());
        });
        let outside = ctx.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !stem.contains(p)));
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        match chosen {
            Some(0) => {
                if self.call.is_idle() && self.link == Link::Ready {
                    acts.push(Act::Call(code.clone()));
                }
                self.menu = None;
            }
            Some(1) => {
                let name = self.store.device(&code).map(|d| d.name.clone()).unwrap_or_default();
                self.renaming = Some((code.clone(), name));
                self.rename_focus = true;
                self.menu = None;
            }
            Some(_) => {
                self.store.remove_device(&code);
                self.thumbs.remove(&code);
                self.notice(tr("Equipo olvidado.", "PC removed."), ToastKind::Normal, Icon::Info);
                self.menu = None;
            }
            None if escape || (outside && ctx.cumulative_pass_nr() > opened) => self.menu = None,
            None => {}
        }
    }

    /// «Añadir equipo»: ventana con su código y el nombre que le pones.
    fn add_dialog(&mut self, ui: &mut Ui, p: &Palette) {
        let Some((mut code, mut name)) = self.adding.take() else { return };
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let mut close = false;
        egui::Area::new(ui.scope_id().with("velo-anadir")).order(egui::Order::Middle).fixed_pos(screen.min).show(&ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, p.scrim);
            if resp.clicked() {
                close = true;
            }
        });
        let w = 440.0f32.min(screen.width() - 40.0);
        let mut save = false;
        egui::Area::new(ui.scope_id().with("anadir-equipo")).order(egui::Order::Foreground).fixed_pos(pos2(screen.center().x - w / 2.0, screen.center().y - 170.0)).show(&ctx, |ui| {
            let top = ui.cursor().min;
            let bg = ui.painter().add(egui::Shape::Noop);
            let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(top + vec2(28.0, 28.0), vec2(w - 56.0, 600.0))).layout(egui::Layout::top_down(egui::Align::Min)));
            c.spacing_mut().item_spacing = vec2(10.0, 0.0);
            let iw = w - 56.0;
            text(&mut c, tr("Añadir equipo", "Add PC"), 22.0, Weight::Semibold, p.ink);
            gap(&mut c, 18.0);
            text(&mut c, tr("Su código", "Their code"), 14.0, Weight::Medium, p.sub);
            gap(&mut c, 6.0);
            let r = ui::field(&mut c, p, &mut code, vec2(iw, 48.0), font(20.0, Weight::Semibold), "000 000 000", true, false, 14.0);
            if r.changed() {
                ui::group_code(c.ctx(), &r, &mut code);
            }
            gap(&mut c, 14.0);
            text(&mut c, tr("Nombre", "Name"), 14.0, Weight::Medium, p.sub);
            gap(&mut c, 6.0);
            ui::field(&mut c, p, &mut name, vec2(iw, 48.0), font(16.0, Weight::Medium), tr("Mamá, Trabajo...", "Mom, Work..."), true, false, 14.0);
            gap(&mut c, 24.0);
            let valid = parse_code(&code).is_some() && !name.trim().is_empty();
            c.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                save = Button::new(tr("Guardar", "Save"), Variant::Primary).enabled(valid).show(ui, p).clicked();
                if Button::new(tr("Cancelar", "Cancel"), Variant::Quiet).show(ui, p).clicked() {
                    close = true;
                }
            });
            let rect = Rect::from_min_max(top, pos2(top.x + w, c.min_rect().bottom() + 28.0));
            ui.painter().set(bg, egui::Shape::rect_filled(rect, CornerRadius::same(28), p.band));
            ui.allocate_rect(rect, Sense::hover());
            if valid && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = true;
            }
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if save {
            if let Some(c) = parse_code(&code) {
                let n: String = name.trim().chars().take(40).collect();
                self.store.add_device(&c, &n);
                self.presence_at = None;
            }
        } else if !close {
            self.adding = Some((code, name));
        }
    }
}

// ---------------------------------------------------------------------------
// Sesión viendo otro PC.

impl DeskApp {
    fn session_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let State::Live { remote, since, media: crate::call::Media::Viewing(viewer), .. } = &self.call.state else { return };
        let remote = remote.clone();
        let since = *since;
        {
            let shown = viewer.shown.lock().unwrap();
            // Última imagen para la tarjeta de conexiones rápidas: a los 3 s y cada 30 s.
            if let Some(f) = &shown.frame {
                if self.store.settings.save_screens && since.elapsed() > Duration::from_secs(3) && self.shot_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                    self.shot_at = Some(Instant::now());
                    save_screen(remote.code.clone(), f.width, f.height, f.pixels.clone(), self.shots_tx.clone());
                }
            }
            if let Some(f) = &shown.frame {
                if self.remote_tex.as_ref().map(|(_, s)| *s) != Some(shown.seq) {
                    let img = picture_for_egui(&mut self.remote_img, [f.width, f.height], &f.pixels);
                    match &mut self.remote_tex {
                        Some((tex, seq)) => {
                            tex.set(img, egui::TextureOptions::LINEAR);
                            *seq = shown.seq;
                        }
                        None => self.remote_tex = Some((ctx.load_texture("remoto", img, egui::TextureOptions::LINEAR), shown.seq)),
                    }
                }
            }
        }
        let name = self.name_of(&remote.code, &remote.name);
        let remote_perms = self.call.io.as_ref().and_then(|io| io.remote_perms());
        let control = remote_perms.is_some_and(|r| r.control);
        let ctrl_alt_del = false;
        let mut cut = false;
        let mut toggle_full = false;
        let mut choose: Option<usize> = None;
        let mut toggle_sound = false;
        // Sonido: (lo deja el otro PC, lo escuchamos).
        let sound = self.call.io.as_ref().map(|io| (io.remote_perms().is_some_and(|p| p.audio), io.listening())).unwrap_or((false, true));
        let full = self.fullscreen;
        // Pantallas del otro PC: el selector solo sale si tiene más de una.
        let screens = self.call.io.as_ref().and_then(|io| io.screens()).filter(|s| s.list.len() > 1);

        if !full {
            egui::Panel::top("barra-sesion").exact_size(64.0).frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
                let r = ui.max_rect();
                let cy = r.center().y;
                let mut x = r.left() + 12.0;
                let cut_b = Button::new(tr("Cortar", "Disconnect"), Variant::Danger).height(42.0);
                // Lo que queda a la izquierda de los controles: con la ventana estrecha se
                // recorta el nombre y, si ni así cabe, se quita la miniatura.
                let controls = 138.0 + 12.0 + cut_b.size(ui).x + 8.0 + 44.0 + 8.0 + 42.0 + screens.as_ref().map_or(0.0, |s| 8.0 + screen_picker_width(s));
                let free = r.right() - controls - 12.0 - x;
                let t = since.elapsed().as_secs();
                let time = if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) };
                let tf = font(13.0, Weight::Medium);
                let time_w = ui::text_size(ui, &time, &tf).x;
                let with_thumb = free >= 76.0 + 60.0 + 12.0 + time_w;
                // Miniatura de su pantalla, nombre y tiempo.
                if with_thumb {
                    let th = Rect::from_min_size(pos2(x, cy - 20.0), vec2(64.0, 40.0));
                    match &self.remote_tex {
                        Some((tex, _)) => paint_cover(ui, tex, th, CornerRadius::same(10), Color32::WHITE),
                        None => {
                            ui.painter().rect_filled(th, CornerRadius::same(10), p.peer_slot);
                        }
                    }
                    x += 64.0 + 12.0;
                }
                let name_w = r.right() - controls - 12.0 - x - 12.0 - time_w;
                if name_w >= 40.0 {
                    let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), font(20.0, Weight::Semibold), p.on_peer);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let w = galley.size().x;
                    ui.painter().galley(pos2(x, cy - galley.size().y / 2.0), galley, p.on_peer);
                    x += w + 12.0;
                }
                if x + time_w <= r.right() - controls {
                    ui.painter().text(pos2(x, cy + 1.0), Align2::LEFT_CENTER, &time, tf, p.on_peer);
                    x += time_w + 16.0;
                }

                // Controles a la derecha.
                let mut right = r.right() - 138.0 - 12.0;
                right -= cut_b.size(ui).x;
                if cut_b.show_at(ui, p, pos2(right, cy - 21.0)).clicked() {
                    cut = true;
                }
                right -= 8.0 + 44.0;
                let fr = Rect::from_min_size(pos2(right, cy - 22.0), vec2(44.0, 44.0));
                let fresp = ui.interact(fr, ui.scope_id().with("completa"), Sense::click());
                ui::paint_icon_button(ui, p, Icon::Maximize, fr, &fresp, 18.0, p.on_peer, 22.0);
                if fresp.clicked() {
                    toggle_full = true;
                }
                // Ctrl+Alt+Supr no se ofrece: solo lo puede mandar un servicio de Windows.
                right -= 8.0 + 42.0;
                if sound_button(ui, p, Rect::from_min_size(pos2(right, cy - 21.0), vec2(42.0, 42.0)), &sound, p.on_peer) {
                    toggle_sound = true;
                }
                if let Some(sc) = &screens {
                    right -= 8.0 + screen_picker_width(sc);
                    if let Some(i) = screen_picker(ui, p, pos2(right, cy - 18.0), sc, false) {
                        choose = Some(i);
                    }
                }
                ui::drag_area(ui, Rect::from_min_max(pos2(x, r.top()), pos2(right - 8.0, r.bottom())));
                if let Some(a) = ui::window_buttons(ui, p, r.right(), r.top() + 10.0) {
                    ui::apply_window_action(ui.ctx(), a);
                }
            });
        }

        let mut image_rect = None;
        let mut over_bar = false;
        let mut bar_rect = None;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(if full { Color32::BLACK } else { p.well })).show(ui, |ui| {
            let area = ui.max_rect();
            match &self.remote_tex {
                Some((tex, _)) => {
                    let size = tex.size_vec2();
                    let scale = (area.width() / size.x).min(area.height() / size.y);
                    let rect = Rect::from_center_size(area.center(), size * scale);
                    ui.painter().image(tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    image_rect = Some(rect);
                }
                None => {
                    ui::spinner(ui, area.center() - vec2(0.0, 16.0), 24.0, p.on_peer);
                    ui.painter().text(area.center() + vec2(0.0, 12.0), Align2::CENTER_TOP, tf!("Esperando la imagen de {name}", "Waiting for {name}'s screen"), font(15.0, Weight::Medium), p.on_peer);
                }
            }
            // Avisos sobre la imagen.
            // Un solo aviso a la vez, el más importante, pegado al borde de abajo.
            let now = Instant::now();
            self.notices.retain(|n| n.until > now);
            if let Some(w) = self.session_warning.clone() {
                if ui::edge_tab(ui, p, area, ToastKind::Warn, Icon::TriangleAlert, &w, true) {
                    self.session_warning = None;
                }
            } else if let Some(n) = self.notices.last() {
                ui.ctx().request_repaint_after(n.until - now);
                if ui::edge_tab(ui, p, area, n.kind, n.icon, &n.text, true) {
                    self.notices.pop();
                }
            } else if control && !self.shortcuts_answered && crate::platform::shortcuts_need_permission() {
                let text = tr("Cmd+Tab y otros atajos de macOS se quedan en este Mac. Para mandarlos al otro PC, falta un permiso.", "Cmd+Tab and other macOS shortcuts stay on this Mac. Sending them to the other PC needs a permission.");
                let (open, close) = ui::edge_tab_action(ui, p, area, ToastKind::Normal, Icon::Info, text, Some(tr("Abrir Ajustes", "Open Settings")), true);
                if open {
                    crate::platform::ask_shortcuts_permission();
                }
                self.shortcuts_answered = open || close;
            } else if remote_perms.is_some() && !control {
                ui::edge_tab(ui, p, area, ToastKind::Normal, Icon::Eye, tr("Solo puedes ver. No te han dejado usar el ratón ni el teclado.", "View only. You haven't been given mouse and keyboard control."), false);
            }
            if full {
                // En pantalla completa: arriba, al acercar el ratón, una isla que baja con
                // salir, el nombre, las pantallas, Ctrl+Alt+Supr y cortar.
                let hover_y = ui.input(|i| i.pointer.hover_pos()).map(|h| h.y);
                // Sale al tocar el borde de arriba y se queda mientras el ratón esté cerca.
                let key = ui.scope_id().with("isla");
                let open_before = self.island_seen.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                // Se abre con el ratón en la franja de arriba y, ya abierta, aguanta en una
                // zona más grande y 0,6 s más: así no parpadea al rozar el borde.
                if hover_y.is_some_and(|y| y < area.top() + if open_before { 110.0 } else { 32.0 }) {
                    self.island_seen = Some(Instant::now());
                }
                let near = self.island_seen.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                if near {
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                let t = ui.ctx().animate_bool_with_time_and_easing(key, near, 0.22, egui::emath::easing::cubic_out);
                if t > 0.0 {
                    let nf = font(15.0, Weight::Semibold);
                    let cut_r = Button::new(tr("Cortar", "Disconnect"), Variant::Danger).height(40.0);
                    let cw = cut_r.size(ui).x;
                    let sw = screens.as_ref().map(|s| screen_picker_width(s) + 8.0).unwrap_or(0.0);
                    let nw = ui::text_size(ui, &name, &nf).x.min(320.0);
                    let w = 6.0 + 40.0 + 8.0 + nw + 12.0 + 40.0 + 8.0 + sw + 4.0 + cw + 6.0;
                    // Baja desde fuera de la pantalla y aparece a la vez.
                    let y = area.top() - 38.0 + 70.0 * t;
                    let r = Rect::from_center_size(pos2(area.center().x, y), vec2(w, 52.0));
                    let layer = egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("isla-capa"));
                    let mut bar = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(r));
                    bar.set_opacity(t);
                    ui::card(&mut bar, p, r, 26.0);
                    let exit = Rect::from_min_size(pos2(r.left() + 6.0, r.center().y - 20.0), vec2(40.0, 40.0));
                    let eresp = bar.interact(exit, bar.scope_id().with("salir-completa"), Sense::click());
                    ui::paint_icon_button(&mut bar, p, Icon::Minimize, exit, &eresp, 18.0, p.ink, 20.0);
                    if eresp.clicked() {
                        toggle_full = true;
                    }
                    let name_rect = Rect::from_min_size(pos2(exit.right() + 8.0, r.top()), vec2(nw, r.height()));
                    bar.painter().with_clip_rect(name_rect).text(pos2(name_rect.left(), r.center().y), Align2::LEFT_CENTER, &name, nf, p.ink);
                    let sb = Rect::from_min_size(pos2(name_rect.right() + 12.0, r.center().y - 20.0), vec2(40.0, 40.0));
                    if sound_button(&mut bar, p, sb, &sound, p.ink) {
                        toggle_sound = true;
                    }
                    if let Some(sc) = &screens {
                        let x = sb.right() + 8.0;
                        if let Some(i) = screen_picker(&mut bar, p, pos2(x, r.center().y - 18.0), sc, true) {
                            choose = Some(i);
                        }
                    }
                    if cut_r.show_at(&mut bar, p, pos2(r.right() - 6.0 - cw, r.center().y - 20.0)).clicked() {
                        cut = true;
                    }
                    // Los clics en la barra son para la barra, no para el otro PC.
                    bar_rect = Some(r.expand(8.0));
                    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| r.expand(8.0).contains(h)) {
                        over_bar = true;
                    }
                    ui.ctx().request_repaint();
                }
            }
        });
        drive_remote_input(&mut self.remote_input, &self.call, &ctx, image_rect, bar_rect, over_bar, ctrl_alt_del);
        // La persona del otro PC está usando su ratón: el nuestro no hace nada hasta que
        // lo deje quieto (ver `local_mouse`).
        let busy = control && self.call.io.as_ref().is_some_and(|io| io.mouse_busy());
        if busy && !over_bar && ctx.input(|i| i.pointer.hover_pos()).zip(image_rect).is_some_and(|(h, r)| r.contains(h)) {
            ctx.set_cursor_icon(egui::CursorIcon::NotAllowed);
        }
        if let (Some(io), Some(r)) = (&self.call.io, image_rect) {
            let over = control && !busy && !over_bar;
            // La imagen puede llegar reducida; el puntero viene en píxeles de aquella pantalla.
            let wide = io.screens().and_then(|s| s.list.get(s.current).map(|m| m.width as f32)).filter(|w| *w > 0.0);
            let scale = wide.or(self.remote_tex.as_ref().map(|(t, _)| t.size_vec2().x)).map_or(1.0, |w| r.width() / w);
            draw_remote_pointer(&ctx, &mut self.pointer_tex, &io.remote_pointer.lock().unwrap(), r, scale, over);
        }
        if let Some(r) = image_rect {
            self.remote_input.game.cursor(&ctx, r);
        }
        if toggle_sound {
            if let Some(io) = &self.call.io {
                io.set_listening(!io.listening());
            }
        }
        if let Some(i) = choose {
            self.call.choose_screen(i);
            if let Some(io) = &self.call.io {
                io.mark_screen(i);
            }
        }
        if toggle_full {
            self.fullscreen = !self.fullscreen;
            if self.fullscreen {
                // Maximizada, Windows le deja el tamaño sin la barra de tareas y queda
                // una franja abajo: se quita el maximizado antes y se vuelve a poner al salir.
                self.was_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                if self.was_maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            } else {
                // Primero maximizada y luego sin pantalla completa: así sale directa a la
                // ventana grande, sin pasar un momento por la ventana pequeña.
                if self.was_maximized {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
        if cut {
            acts.push(Act::HangUp);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// El puntero del otro PC, que no va en la imagen (ver `cursor.rs`). Si lo llevamos
/// nosotros (`mine`), el nuestro toma su forma y va sin retardo. Si lo mueve la persona de
/// allí, o solo miramos, se pinta donde está.
fn draw_remote_pointer(ctx: &egui::Context, cache: &mut Option<(u32, egui::TextureHandle)>, remote: &crate::cursor::Remote, image: Rect, scale: f32, mine: bool) {
    let Some(shape) = &remote.shape else { return };
    let hover = ctx.input(|i| i.pointer.hover_pos()).filter(|h| mine && image.contains(*h));
    let paint = |cache: &mut Option<(u32, egui::TextureHandle)>, at: egui::Pos2| {
        let Some(pic) = remote.pictures.get(&shape.id) else { return false };
        if cache.as_ref().map(|(id, _)| *id) != Some(shape.id) {
            let img = egui::ColorImage::from_rgba_unmultiplied(pic.size, &pic.rgba);
            *cache = Some((shape.id, ctx.load_texture("puntero", img, egui::TextureOptions::LINEAR)));
        }
        let Some((_, tex)) = cache else { return false };
        let r = Rect::from_min_size(at - vec2(shape.hot.0 as f32, shape.hot.1 as f32) * scale, tex.size_vec2() * scale);
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("puntero-remoto"));
        ctx.layer_painter(layer).with_clip_rect(image).image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        true
    };
    if let Some(at) = hover {
        use egui::CursorIcon as C;
        let icon = match shape.std.as_str() {
            _ if shape.hidden => Some(C::None),
            "arrow" => Some(C::Default),
            "text" => Some(C::Text),
            "hand" => Some(C::PointingHand),
            "wait" => Some(C::Wait),
            "progress" => Some(C::Progress),
            "cross" => Some(C::Crosshair),
            "ew" => Some(C::ResizeHorizontal),
            "ns" => Some(C::ResizeVertical),
            "nwse" => Some(C::ResizeNwSe),
            "nesw" => Some(C::ResizeNeSw),
            "move" => Some(C::AllScroll),
            "no" => Some(C::NotAllowed),
            "help" => Some(C::Help),
            _ => None,
        };
        match icon {
            Some(i) => ctx.set_cursor_icon(i),
            None if paint(cache, at) => ctx.set_cursor_icon(C::None),
            None => {}
        }
    }
    if let Some(p) = remote.place.filter(|p| !shape.hidden && (p.own || hover.is_none())) {
        if (0.0..=1.0).contains(&p.cx) && (0.0..=1.0).contains(&p.cy) {
            paint(cache, image.min + vec2(p.cx * image.width(), p.cy * image.height()));
        }
    }
}

/// Manda ratón y teclado al otro PC si nos deja controlarlo. El teclado va al otro PC
/// siempre que la ventana de la sesión esté delante (como en AnyDesk), esté donde esté
/// el ratón. El ratón solo cuenta sobre la imagen y fuera de la barra (`bar`, si se ve). En
/// Windows los movimientos salen de `MouseCapture` y de aquí solo los botones y la rueda.
#[cfg_attr(not(windows), allow(unused_variables))]
fn drive_remote_input(input: &mut RemoteInput, call: &Call, ctx: &egui::Context, image: Option<Rect>, bar: Option<Rect>, over_bar: bool, ctrl_alt_del: bool) {
    let Some(sink) = call.input_sink() else { return };
    let send = move |ev: crate::input::InputEvent| sink(ev.channel(), ev.encode());
    let control = call.io.as_ref().and_then(|io| io.remote_perms()).is_some_and(|p| p.control);
    let Some(image) = image.filter(|_| control) else {
        input.game.stop();
        if input.running() {
            input.stop(Some(&send));
        }
        return;
    };
    if input.keyboard.is_none() {
        match crate::input_capture::KeyboardCapture::start(send.clone()) {
            Ok(k) => input.keyboard = Some(k),
            Err(e) => crate::logs::log(format!("Teclado: no se pudo capturar ({e:#})")),
        }
    }
    let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
    if let Some(k) = &input.keyboard {
        k.set_active(focused);
    }
    // Con un juego que atrapa el ratón, las posiciones pasan por `filter`, que no las manda.
    let in_game = input.game.begin(call.io.as_deref(), &send);
    #[cfg(windows)]
    let ui_moves = {
        if input.mouse.is_none() && !input.mouse_failed {
            match crate::input_capture::MouseCapture::start(input.pointer.moves(), send.clone()) {
                Ok(m) => input.mouse = Some(m),
                Err(e) => {
                    input.mouse_failed = true;
                    crate::logs::log(format!("Ratón: los movimientos salen de la interfaz ({e:#})"));
                }
            }
        }
        let area = (focused && !over_bar && !in_game).then(|| crate::input_capture::Area::new(image, bar, ctx.pixels_per_point()));
        let moved = ctx.input(|i| crate::input_capture::moved(&i.events));
        !input.mouse.as_mut().is_some_and(|m| m.begin(area, moved)) && focused || in_game
    };
    #[cfg(not(windows))]
    let ui_moves = true;
    if !over_bar {
        ctx.input(|i| input.pointer.send_events(&i.events, i.pointer.hover_pos(), image, ui_moves, |ev| {
            if let Some(ev) = input.game.filter(ev) {
                send(ev);
            }
        }));
    }
    if !focused || over_bar {
        for ev in input.pointer.release() {
            send(ev);
        }
    }
    input.game.update(ctx, call.io.as_deref(), image, focused && !over_bar, call.input_sink());
    #[cfg(windows)]
    if let Some(m) = &mut input.mouse {
        m.end(ctx.input(|i| crate::input_capture::button_events(&i.events)), input.pointer.dragging());
    }
    if ctrl_alt_del {
        send(crate::input::InputEvent::CtrlAltDel);
    }
}

/// Botón del altavoz: oír o no el sonido del otro PC. Apagado si el otro no lo deja.
/// Devuelve si se ha pulsado.
fn sound_button(ui: &mut Ui, p: &Palette, r: Rect, sound: &(bool, bool), ink: Color32) -> bool {
    let (allowed, listening) = *sound;
    let resp = ui.interact(r, ui.scope_id().with("sonido"), if allowed { Sense::click() } else { Sense::hover() });
    let resp = resp.on_hover_text(match (allowed, listening) {
        (false, _) => tr("El otro PC no deja escuchar su sonido", "The other PC isn't sharing its sound"),
        (true, true) => tr("Silenciar el sonido del otro PC", "Mute the other PC"),
        (true, false) => tr("Escuchar el sonido del otro PC", "Unmute the other PC"),
    });
    let icon = if allowed && listening { Icon::Volume } else { Icon::VolumeOff };
    let color = if allowed { ink } else { ink.gamma_multiply(0.4) };
    ui::paint_icon_button(ui, p, icon, r, &resp, 18.0, color, r.height() / 2.0);
    allowed && resp.clicked()
}

/// Solo en depuración: `REFLEX_DESK_AVISO=<texto>` abre con ese aviso puesto un minuto.
fn debug_notice() -> Vec<Notice> {
    let text = std::env::var("REFLEX_DESK_AVISO").ok().filter(|_| cfg!(debug_assertions));
    text.map(|text| Notice { text, kind: ToastKind::Warn, icon: Icon::WifiOff, until: Instant::now() + Duration::from_secs(60) }).into_iter().collect()
}

/// Solo en depuración: `REFLEX_DESK_COMPARTIR=2` quita en la petición todas las
/// pantallas menos la 2.
fn debug_hidden_screens() -> std::collections::HashSet<String> {
    let only = std::env::var("REFLEX_DESK_COMPARTIR").ok().filter(|_| cfg!(debug_assertions)).and_then(|v| v.parse::<usize>().ok());
    let Some(only) = only else { return Default::default() };
    crate::capture::monitors().into_iter().enumerate().filter(|(i, _)| i + 1 != only).map(|(_, m)| m.name).collect()
}

/// Las pantallas que salen en los ajustes rápidos.
fn panel_screens(io: &crate::session_io::Shared) -> Vec<(usize, crate::capture::Monitor, bool)> {
    let mut list = io.shared_screens();
    for m in debug_screens(list.len()) {
        list.push((list.len() + 1, m, list.len() % 2 == 0));
    }
    list
}

/// Solo en depuración: con `REFLEX_DESK_PANTALLAS=6`, las que faltan hasta 6, fingidas.
fn debug_screens(have: usize) -> Vec<crate::capture::Monitor> {
    let n = std::env::var("REFLEX_DESK_PANTALLAS").ok().filter(|_| cfg!(debug_assertions)).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    (have..n).map(|i| crate::capture::Monitor { name: format!("fingida {}", i + 1), left: 1920 * (i as i32 - 1), top: 300, width: 1920, height: 1080, primary: false }).collect()
}

/// Qué pantallas de este PC se van a ver, dicho en una frase.
fn share_text(on: &[usize], total: usize) -> String {
    match on {
        _ if on.len() == total => tr("Puede ver todas tus pantallas", "All your screens are shared").into(),
        [n] => tf!("Solo puede ver la pantalla {n}", "Only screen {n} is shared"),
        _ if total > 4 => tf!("Puede ver {} de tus {total} pantallas", "{} of your {total} screens are shared", on.len()),
        [rest @ .., last] => tf!("Puede ver las pantallas {} y {last}", "Screens {} and {last} are shared", rest.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")),
        [] => String::new(),
    }
}

/// Una pantalla de este PC en el selector de las que se enseñan.
struct ShareTile {
    n: usize,
    hint: String,
    shown: bool,
    /// Si el otro PC la está viendo.
    seen: bool,
}

fn share_tile(n: usize, m: &crate::capture::Monitor, shown: bool, seen: bool, last: bool) -> ShareTile {
    let hint = if shown && last {
        tr("Tiene que ver al menos una", "At least one screen has to be shared").to_string()
    } else {
        tf!("{} la pantalla {n}{} ({}x{})", "{} screen {n}{} ({}x{})", if shown { tr("No enseñar", "Stop sharing") } else { tr("Enseñar", "Share") }, if m.primary { tr(", la principal", ", main display") } else { "" }, m.width, m.height)
    };
    ShareTile { n, hint, shown, seen }
}

/// `n` pantallas en filas de `cols`, cada una de `tile` y a 6 de la siguiente.
fn row_rects(n: usize, cols: usize, tile: egui::Vec2) -> Vec<Rect> {
    (0..n).map(|i| Rect::from_min_size(pos2((i % cols) as f32 * (tile.x + 6.0), (i / cols) as f32 * (tile.y + 6.0)), tile)).collect()
}

/// Las pantallas colocadas como en Windows: una más alta que otra, a su lado o encima.
/// La más alta mide `tile`.
fn desk_rects(screens: &[crate::capture::Monitor], width: f32, tile: f32) -> Vec<Rect> {
    let left = screens.iter().map(|m| m.left).min().unwrap_or(0);
    let top = screens.iter().map(|m| m.top).min().unwrap_or(0);
    let right = screens.iter().map(|m| m.left + m.width as i32).max().unwrap_or(1);
    let bottom = screens.iter().map(|m| m.top + m.height as i32).max().unwrap_or(1);
    let (tw, th) = ((right - left).max(1) as f32, (bottom - top).max(1) as f32);
    let tallest = screens.iter().map(|m| m.height).max().unwrap_or(1).max(1) as f32;
    let scale = ((width + 4.0) / tw).min((tile + 4.0) * 2.0 / th).min((tile + 4.0) / tallest);
    let rect = |m: &crate::capture::Monitor| {
        let min = pos2((m.left - left) as f32, (m.top - top) as f32) * scale;
        Rect::from_min_size(min, vec2(m.width as f32, m.height as f32) * scale - vec2(4.0, 4.0))
    };
    screens.iter().map(rect).collect()
}

/// Las pantallas de este PC, cada una en su sitio de `rects`, con la frase que lo resume:
/// se pulsa cada una para dejar verla o no. Siempre queda al menos una. `locked`: ahora
/// no se pueden dar más. Devuelve la que se pulse.
fn share_tiles(ui: &mut Ui, p: &Palette, tiles: &[ShareTile], rects: &[Rect], width: f32, on_brand: bool, locked: bool) -> Option<usize> {
    let on: Vec<usize> = tiles.iter().filter(|t| t.shown).map(|t| t.n).collect();
    let ink = if on_brand { p.on_brand } else { p.on_peer };
    ui.label(ui::job(&[Run(&share_text(&on, tiles.len()), font(15.0, Weight::Semibold), ink)], width));
    gap(ui, 10.0);
    let (area, _) = ui.allocate_exact_size(vec2(width, rects.iter().map(|r| r.bottom()).fold(0.0, f32::max)), Sense::hover());
    let mut picked = None;
    for (i, (t, r)) in tiles.iter().zip(rects).enumerate() {
        let r = r.translate(area.min.to_vec2());
        let fixed = (t.shown && on.len() == 1) || (!t.shown && locked);
        let resp = ui.interact(r, ui.scope_id().with(("compartir", t.n)), if fixed { Sense::hover() } else { Sense::click() }).on_hover_text(&t.hint);
        let k = ui.ctx().animate_bool_with_time(resp.id.with("on"), t.shown, 0.15);
        let (off, lit) = if on_brand { ((p.on_brand_ghost, p.on_brand), (p.switch_on, theme::ON_GREEN)) } else { ((p.peer_slot, p.on_peer), (p.action, p.plug_btn_ink)) };
        let mut fill = off.0.lerp_to_gamma(lit.0, k);
        let text = if t.shown { lit.1 } else { off.1 };
        if !fixed && resp.hovered() {
            fill = fill.lerp_to_gamma(text, 0.08);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().rect_filled(r, CornerRadius::same(10), fill);
        let c = r.center() - vec2(0.0, if t.seen { 8.0 } else { 0.0 });
        ui.painter().text(c, Align2::CENTER_CENTER, t.n.to_string(), font(20.0, Weight::Bold), text);
        if t.seen {
            ui.painter().text(c + vec2(0.0, 21.0), Align2::CENTER_CENTER, tr("La ve ahora", "Viewing now"), font(13.0, Weight::Medium), text);
        }
        ui::focus_ring(ui, p, &resp, r, 10.0);
        if resp.clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Ancho del selector de pantallas.
fn screen_picker_width(s: &crate::session_io::Screens) -> f32 {
    s.list.len() as f32 * SCREEN_BUTTON
}

/// Ancho de cada monitor del selector (con su margen para el clic).
const SCREEN_BUTTON: f32 = 28.0;

/// Un monitor pequeño por pantalla del otro PC, del tamaño de los demás iconos de la
/// barra y con su número dentro. La que se ve lleva el color de la marca y una raya
/// debajo. Devuelve la que se pulse.
fn screen_picker(ui: &mut Ui, p: &Palette, at: Pos2, s: &crate::session_io::Screens, light: bool) -> Option<usize> {
    let ink = if light { p.ink } else { p.on_peer };
    // El color sale del tema, no de la barra: el hielo solo se lee sobre fondo oscuro.
    let accent = if p.dark { p.ice } else { p.brand };
    let idle = ink;
    let mut picked = None;
    for (i, info) in s.list.iter().enumerate() {
        let b = Rect::from_min_size(pos2(at.x + i as f32 * SCREEN_BUTTON, at.y), vec2(SCREEN_BUTTON, 36.0));
        let resp = ui.interact(b, ui.scope_id().with(("pantalla", i)), Sense::click()).on_hover_text(tf!(
            "Ver la pantalla {}{} ({}x{})", "View screen {}{} ({}x{})",
            s.number(i),
            if info.primary { tr(", la principal", ", main display") } else { "" },
            info.width,
            info.height
        ));
        let on = i == s.current;
        let painter = ui.painter();
        if resp.hovered() && !on {
            painter.rect_filled(b.shrink(2.0), CornerRadius::same(8), p.hover);
        }
        let color = if on { accent } else if resp.hovered() { ink } else { idle };
        let stroke = egui::Stroke::new(1.2, color);
        // Monitor mínimo centrado en el botón: pantalla de 16x12 y, debajo, una rayita de pie.
        let c = b.center().round();
        let screen = Rect::from_min_size(pos2(c.x - 8.0, c.y - 7.0), vec2(16.0, 12.0));
        painter.rect_stroke(screen, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
        painter.line_segment([pos2(c.x - 4.0, screen.bottom() + 2.5), pos2(c.x + 4.0, screen.bottom() + 2.5)], stroke);
        painter.text(screen.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, s.number(i).to_string(), font(9.0, Weight::Semibold), color);
        // La que se ve: raya debajo, como una pestaña elegida.
        let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
        if t > 0.0 {
            let w = 14.0 * t;
            painter.rect_filled(Rect::from_center_size(pos2(c.x, c.y + 11.0), vec2(w, 2.0)), CornerRadius::same(1), accent);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() && !on {
            picked = Some(i);
        }
    }
    picked
}

// ---------------------------------------------------------------------------
// Tu PC en una conexión: panel flotante y marco.

const PANEL_SIZE: egui::Vec2 = egui::Vec2::new(372.0, 436.0);
/// Alto del panel mientras se espera el permiso del sistema.
const SHARE_H: f32 = 384.0;

/// Cómo queda un permiso del panel al pulsarlo. Desde el otro PC (`other`) se puede quitar,
/// pero solo volver a poner lo que quitó él mismo (`off_by_other`).
fn by_other(was: bool, now: bool, other: bool, off_by_other: &mut bool) -> bool {
    if now == was || (now && other && !*off_by_other) {
        return was;
    }
    *off_by_other = !now && other;
    now
}
/// Tamaño mínimo de la ventana normal.
pub const WINDOW_MIN: egui::Vec2 = egui::Vec2::new(480.0, 660.0);

/// Lo que mide la ventana por dentro. En Wayland no se sabe su sitio y egui no da el
/// rectángulo: vale lo último que se ha pintado.
fn inner_size(ctx: &egui::Context) -> Option<egui::Vec2> {
    let rect = ctx.input(|i| i.viewport().inner_rect);
    rect.or_else(|| cfg!(target_os = "linux").then(|| ctx.viewport_rect())).map(|r| r.size())
}

/// El tamaño `want`, o lo que quepa en una pantalla de ese tamaño con las barras del
/// escritorio puestas. En Linux nadie más lo recorta, y la ventana se salía por arriba.
pub fn fit_window(want: egui::Vec2, monitor: egui::Vec2) -> egui::Vec2 {
    want.min(monitor * 0.82).max(WINDOW_MIN)
}

impl DeskApp {
    /// Pasa la ventana a panel flotante (siempre encima, abajo a la derecha) mientras
    /// alguien está en este PC, y la devuelve a su sitio al terminar.
    fn set_panel_mode(&mut self, ctx: &egui::Context, on: bool) {
        use egui::ViewportCommand as C;
        match (on, self.panel.is_some()) {
            (true, false) => {
                let info = ctx.input(|i| i.viewport().clone());
                // Si la ventana estaba minimizada o aún con el tamaño de otro panel, lo que
                // mide no vale para volver.
                let size = inner_size(ctx).filter(|s| s.x >= WINDOW_MIN.x - 1.0 && s.y >= WINDOW_MIN.y - 1.0).unwrap_or(vec2(1280.0, 860.0));
                self.restoring = None;
                self.panel_h = PANEL_SIZE.y;
                self.off_by_other = (false, false);
                self.quick_settings = cfg!(debug_assertions) && std::env::var("REFLEX_DESK_VISTA").is_ok_and(|v| v == "rapidos");
                let monitor = info.monitor_size.unwrap_or(vec2(1920.0, 1080.0));
                let size = if cfg!(target_os = "linux") { fit_window(size, monitor) } else { size };
                self.panel = Some(SavedWindow { size, pos: info.outer_rect.map(|r| r.min), maximized: info.maximized.unwrap_or(false) });
                // En Wayland una ventana no elige su sitio: se maximiza, transparente, y el
                // panel se pinta en su esquina (ver `floating_panel`).
                if cfg!(target_os = "linux") {
                    self.panel_off = egui::Vec2::ZERO;
                    ctx.send_viewport_cmd(C::Maximized(true));
                    return;
                }
                if info.maximized.unwrap_or(false) {
                    ctx.send_viewport_cmd(C::Maximized(false));
                }
                ctx.send_viewport_cmd(C::Minimized(false));
                ctx.send_viewport_cmd(C::MinInnerSize(PANEL_SIZE));
                ctx.send_viewport_cmd(C::InnerSize(PANEL_SIZE));
                ctx.send_viewport_cmd(C::OuterPosition(pos2(monitor.x - PANEL_SIZE.x - 32.0, monitor.y - PANEL_SIZE.y - 76.0)));
                ctx.send_viewport_cmd(C::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            }
            (false, true) => {
                let saved = self.panel.take().unwrap();
                #[cfg(target_os = "linux")]
                crate::linux::surface::clicks_only_in(ctx, None);
                // Primero a su estado normal: maximizada no se le puede cambiar el tamaño.
                ctx.send_viewport_cmd(C::Minimized(false));
                ctx.send_viewport_cmd(C::Maximized(false));
                ctx.send_viewport_cmd(C::WindowLevel(egui::WindowLevel::Normal));
                ctx.send_viewport_cmd(C::MinInnerSize(WINDOW_MIN));
                ctx.send_viewport_cmd(C::InnerSize(saved.size));
                if let Some(pos) = saved.pos {
                    ctx.send_viewport_cmd(C::OuterPosition(pos));
                }
                if saved.maximized {
                    ctx.send_viewport_cmd(C::Maximized(true));
                }
                ctx.send_viewport_cmd(C::Focus);
                self.sent_monitor = None;
                self.frame_since = None;
                self.restoring = Some((saved.size, Instant::now(), Instant::now()));
            }
            _ => {}
        }
    }

    /// Comprueba unos segundos que la ventana ha dejado el tamaño del panel, y si no lo
    /// vuelve a pedir: a alguien se le quedó así tras perder la conexión.
    fn check_restored(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as C;
        let Some((size, since, tried)) = self.restoring else { return };
        if since.elapsed() > Duration::from_secs(10) {
            self.restoring = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(300));
        if tried.elapsed() < Duration::from_millis(500) {
            return;
        }
        let info = ctx.input(|i| i.viewport().clone());
        let Some(now) = inner_size(ctx) else { return };
        if info.minimized == Some(true) || info.maximized == Some(true) || (now.x >= WINDOW_MIN.x - 1.0 && now.y >= WINDOW_MIN.y - 1.0) {
            return;
        }
        crate::logs::log(format!("Ventana: tras la conexión mide {:.0}x{:.0} y no {:.0}x{:.0}; se vuelve a pedir", now.x, now.y, size.x, size.y));
        ctx.send_viewport_cmd(C::MinInnerSize(WINDOW_MIN));
        ctx.send_viewport_cmd(C::InnerSize(size));
        self.restoring = Some((size, since, Instant::now()));
    }

    /// En los ajustes rápidos, el panel crece hacia arriba si las pantallas ocupan más de
    /// una fila, y al salir vuelve a su alto.
    fn fit_panel(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as C;
        let screens = self.call.io.as_ref().filter(|_| self.quick_settings).map(|io| panel_screens(io)).unwrap_or_default();
        let n = screens.len();
        let rows = if n > 3 { n.div_ceil(if n == 4 { 2 } else { 3 }) } else { 1 };
        // Mientras se espera el permiso del sistema hay poco que enseñar.
        let waiting = !self.quick_settings && !matches!(crate::platform::share_state(), crate::platform::ShareState::Ready { .. });
        // Sin el bloque de administrador sobra su hueco (76 y 8 de separación). Los ajustes
        // rápidos con pantallas para elegir ocupan algo más.
        let spare = match (crate::admin::NEEDED, n > 1 || screens.iter().any(|(_, _, on)| !on)) {
            (true, _) => 0.0,
            (false, true) => 60.0,
            (false, false) => 84.0,
        };
        let h = if waiting { SHARE_H } else { PANEL_SIZE.y - spare + 64.0 * (rows - 1) as f32 };
        if h == self.panel_h {
            return;
        }
        if cfg!(target_os = "linux") {
            self.panel_h = h; // solo se pinta más alto
            return;
        }
        let outer = ctx.input(|i| i.viewport().outer_rect);
        // En Mac aún puede medir lo de antes de ser el panel, y volvería a aquel sitio.
        if cfg!(target_os = "macos") && outer.is_some_and(|r| r.width() > PANEL_SIZE.x + 1.0) {
            ctx.request_repaint();
            return;
        }
        let up = h - self.panel_h;
        self.panel_h = h;
        ctx.send_viewport_cmd(C::MinInnerSize(vec2(PANEL_SIZE.x, h)));
        ctx.send_viewport_cmd(C::InnerSize(vec2(PANEL_SIZE.x, h)));
        if let Some(outer) = outer {
            ctx.send_viewport_cmd(C::OuterPosition(outer.min - vec2(0.0, up)));
        }
    }

    /// En Linux, dónde va el panel dentro de la ventana, que ocupa todo el escritorio sin
    /// verse: abajo a la derecha o donde se haya arrastrado. Lo pinta y deja que los clics
    /// de fuera lleguen a lo que haya debajo.
    fn floating_panel(&mut self, ui: &Ui, p: &Palette) -> Option<Rect> {
        self.panel_free.clear();
        if !cfg!(target_os = "linux") {
            return None;
        }
        let all = ui.ctx().viewport_rect();
        let size = vec2(PANEL_SIZE.x, self.panel_h).min(all.size());
        let corner = all.max - size - vec2(24.0, 24.0).min(all.size() - size);
        let at = (corner + self.panel_off).clamp(all.min, all.max - size);
        self.panel_off = at - corner;
        let rect = Rect::from_min_size(at, size);
        let shadow = egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(70) };
        ui.painter().add(shadow.as_shape(rect, CornerRadius::same(16)));
        ui.painter().rect_filled(rect, CornerRadius::same(16), p.bg);
        #[cfg(target_os = "linux")]
        crate::linux::surface::clicks_only_in(ui.ctx(), Some(rect));
        Some(rect)
    }

    /// Arrastrar el panel desde `rect`.
    fn drag_panel(&mut self, ui: &mut Ui, rect: Rect) {
        if !cfg!(target_os = "linux") {
            return ui::drag_area(ui, rect);
        }
        self.panel_free.push(rect);
        let resp = ui.interact(rect, ui.scope_id().with("arrastre"), Sense::drag());
        if resp.drag_started() {
            self.panel_grab = resp.interact_pointer_pos().map(|at| at - self.panel_off.to_pos2());
        }
        // Por el sitio del puntero y no por lo que se mueve: así no se queda atrás.
        match (resp.dragged(), resp.interact_pointer_pos(), self.panel_grab) {
            (true, Some(at), Some(grab)) => self.panel_off = at.to_vec2() - grab,
            _ => self.panel_grab = None,
        }
    }

    fn panel_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        self.fit_panel(ui.ctx());
        let State::Live { since, .. } = &self.call.state else { return };
        let since = *since;
        let mut perms = self.call.perms;
        let floating = self.floating_panel(ui, p);
        let mut draw = |ui: &mut Ui| {
            let r = ui.max_rect();
            let x = r.left() + 24.0;
            let w = r.width() - 48.0;
            let head = r.top() + 38.0;
            let button = |x: f32| Rect::from_center_size(pos2(x, head), vec2(40.0, 40.0));
            if self.quick_settings {
                self.drag_panel(ui, Rect::from_min_max(pos2(x + 40.0, r.top()), pos2(r.right(), r.top() + 62.0)));
                let back = button(x + 10.0);
                let resp = ui.interact(back, ui.scope_id().with("volver"), Sense::click()).on_hover_text(tr("Volver a los permisos", "Back to permissions"));
                ui::paint_icon_button(ui, p, Icon::ArrowLeft, back, &resp, 18.0, p.on_peer, 20.0);
                if resp.clicked() {
                    self.quick_settings = false;
                }
                ui.painter().text(pos2(x + 36.0, head), Align2::LEFT_CENTER, tr("Ajustes rápidos", "Quick settings"), font(20.0, Weight::Semibold), p.on_peer);
                self.quick_settings_view(ui, p, Rect::from_min_max(pos2(x, r.top() + 76.0), pos2(x + w, r.bottom() - 90.0)));
            } else {
                self.drag_panel(ui, Rect::from_min_max(r.min, pos2(r.right() - 98.0, r.top() + 62.0)));
                let elapsed = since.elapsed().as_secs();
                let time = if elapsed < 60 { tr("Conectado hace un momento", "Connected just now").to_string() } else { tf!("Conectado desde hace {}", "Connected for {}", duration_text(elapsed)) };
                ui.painter().text(pos2(x, head - 8.0), Align2::LEFT_CENTER, "Reflex Desk", font(20.0, Weight::Semibold), p.on_peer);
                ui.painter().text(pos2(x, head + 13.0), Align2::LEFT_CENTER, time, font(13.0, Weight::Regular), p.on_peer);
                // El de encoger va en la esquina: es lo único que se puede tocar desde el
                // otro PC sin permisos de administrador (ver `input_inject`).
                let (sliders, small) = (button(r.right() - 74.0), button(r.right() - 34.0));
                let resp = ui.interact(sliders, ui.scope_id().with("rapidos"), Sense::click()).on_hover_text(tr("Ajustes rápidos", "Quick settings"));
                ui::paint_icon_button(ui, p, Icon::Sliders, sliders, &resp, 18.0, p.on_peer, 20.0);
                if resp.clicked() {
                    self.quick_settings = true;
                }
                self.panel_free.push(small);
                let resp = ui.interact(small, ui.scope_id().with("encoger"), Sense::click()).on_hover_text(tr("Minimizar", "Minimize"));
                ui::paint_icon_button(ui, p, Icon::Shrink, small, &resp, 18.0, p.on_peer, 20.0);
                if resp.clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                let y = r.top() + 76.0;
                let share = crate::platform::share_state();
                if !matches!(share, crate::platform::ShareState::Ready { .. }) {
                    self.share_view(ui, p, Rect::from_min_max(pos2(x, y), pos2(x + w, r.bottom() - 90.0)), share, acts);
                } else {
                // Permisos: cada uno es un bloque que se pulsa.
                let half = (w - 8.0) / 2.0;
                let tile = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
                if share == (crate::platform::ShareState::Ready { control: true }) {
                    let note = if perms.control { tr("Puede usarlos", "Allowed") } else { tr("Solo puede mirar", "View only") };
                    ui::permission_tile(ui, p, tile(x, y, w, 76.0), &mut perms.control, Icon::Cursor, tr("Ratón y teclado", "Mouse and keyboard"), note);
                } else if cfg!(target_os = "macos") {
                    // Falta un permiso que se da en Ajustes: con el color de un botón, para que se vea.
                    let mut idle = true;
                    ui::permission_tile(ui, p, tile(x, y, w, 76.0), &mut idle, Icon::Cursor, tr("Falta el permiso del ratón y teclado", "Mouse and keyboard need permission"), tr("Pulsa y activa Reflex Desk en la lista", "Click and turn on Reflex Desk in the list"));
                    if !idle {
                        perms.control = true;
                        crate::platform::ask_share_again();
                    }
                } else {
                    // Se compartió la pantalla sin activar el control en el aviso del sistema.
                    let mut on = false;
                    ui::permission_tile(ui, p, tile(x, y, w, 76.0), &mut on, Icon::Cursor, tr("Ratón y teclado", "Mouse and keyboard"), tr("Solo mira. Pulsa para permitirlo", "View only. Click to allow"));
                    if on {
                        perms.control = true;
                        crate::platform::ask_share_again();
                    }
                }
                let sound = tile(x + half + 8.0, y + 84.0, half, 100.0);
                if perms.clipboard || self.off_by_other.0 {
                    self.panel_free.push(tile(x, y + 84.0, half, 100.0));
                }
                if perms.audio || self.off_by_other.1 {
                    self.panel_free.push(sound);
                }
                let note = if perms.clipboard { tr("Lo comparte", "Shared") } else { tr("No lo comparte", "Not shared") };
                ui::permission_tile(ui, p, tile(x, y + 84.0, half, 100.0), &mut perms.clipboard, Icon::Clipboard, tr("Portapapeles", "Clipboard"), note);
                let note = if perms.audio { tr("Lo escucha", "Shared") } else { tr("No lo escucha", "Not shared") };
                ui::permission_tile(ui, p, sound, &mut perms.audio, Icon::Volume, tr("Sonido", "Sound"), note);
                if crate::admin::NEEDED {
                    self.admin_tile(ui, p, tile(x, y + 192.0, w, 76.0), perms.control);
                }
                }
            }
            // Cortar.
            let cut = Button::new(tr("Cortar", "Disconnect"), Variant::Danger).wide(w);
            if cut.show_at(ui, p, pos2(x, r.bottom() - 24.0 - 50.0)).clicked() {
                acts.push(Act::HangUp);
            }
        };
        match floating {
            Some(rect) => draw(&mut ui.new_child(UiBuilder::new().max_rect(rect))),
            None => _ = egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, draw),
        }
        if perms != self.call.perms {
            let was = self.call.perms;
            let other = crate::platform::KEYS_REACH_WINDOW && crate::input_inject::remote_click_recent();
            perms.control = by_other(was.control, perms.control, other, &mut false);
            perms.clipboard = by_other(was.clipboard, perms.clipboard, other, &mut self.off_by_other.0);
            perms.audio = by_other(was.audio, perms.audio, other, &mut self.off_by_other.1);
            if perms != was {
                self.call.set_perms(perms);
            }
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    /// Mientras el sistema no da su permiso: qué hay que hacer en su aviso, y volver a
    /// pedirlo. Aceptarlo sin marcar ninguna pantalla lo deja sin contestar para siempre,
    /// así que el botón está desde el principio.
    fn share_view(&mut self, ui: &mut Ui, p: &Palette, area: Rect, state: crate::platform::ShareState, acts: &mut Vec<Act>) {
        if cfg!(target_os = "macos") {
            return self.share_view_mac(ui, p, area, state, acts);
        }
        let refused = state == crate::platform::ShareState::Refused;
        let again = !refused && crate::platform::share_without_screen();
        let title = if refused { tr("No se comparte la pantalla", "Your screen isn't being shared") } else if again { tr("No marcaste ninguna pantalla", "No screen selected") } else { tr("Confirma en el aviso de tu sistema", "Confirm in your system's prompt") };
        let body = if refused { tr("Falta el permiso de tu sistema, así que el otro PC no ve nada. Puedes volver a pedirlo o cortar.", "Your system hasn't given permission, so the other PC can't see anything. Ask again or disconnect.") } else if again { tr("El aviso ha vuelto a salir. Pulsa en el recuadro de la pantalla para que quede marcada, activa el interruptor y pulsa compartir.", "The prompt is open again. Click a screen to select it, turn on the switch and click Share.") } else { tr("1. Pulsa en la pantalla para marcarla.\n2. Activa el interruptor de control.\n3. Pulsa compartir.\n\nSi ya no ves el aviso, vuelve a pedirlo.", "1. Click a screen to select it.\n2. Turn on the remote control switch.\n3. Click Share.\n\nCan't see the prompt anymore? Ask again.") };
        ui.painter().rect_filled(area, CornerRadius::same(20), p.peer_slot);
        let inner = area.shrink(18.0);
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        c.add(egui::Label::new(ui::job(&[Run(title, font(16.0, Weight::Semibold), p.on_peer)], inner.width())).wrap());
        c.add_space(8.0);
        c.add(egui::Label::new(ui::job(&[Run(body, font(14.0, Weight::Regular), p.on_peer)], inner.width())).wrap());
        let again = Button::new(tr("Volver a pedirlo", "Ask again"), Variant::Primary).wide(inner.width());
        if again.show_at(ui, p, pos2(inner.left(), inner.bottom() - 44.0)).clicked() {
            crate::platform::ask_share_again();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    /// Lo mismo en Mac: falta el permiso de Grabación de pantalla, que se da en Ajustes, o la
    /// persona ha dejado de compartir desde la barra de menús.
    fn share_view_mac(&mut self, ui: &mut Ui, p: &Palette, area: Rect, state: crate::platform::ShareState, acts: &mut Vec<Act>) {
        let stopped = state == crate::platform::ShareState::Refused;
        let title = if stopped { tr("No se comparte la pantalla", "Your screen isn't being shared") } else { tr("Falta un permiso de macOS", "macOS needs your permission") };
        let body = if stopped {
            tr("Has dejado de compartirla desde la barra de menús. Puedes volver a compartirla o cortar.", "You stopped sharing from the menu bar. Share it again or disconnect.")
        } else {
            tr("En Ajustes, activa Reflex Desk en Grabación de pantalla. Si ya lo está, reabre la app: se cortará la conexión y tendrán que volver a llamarte.", "In Settings, turn on Reflex Desk under Screen Recording. If it's already on, reopen the app: this disconnects them and they'll need to call again.")
        };
        ui.painter().rect_filled(area, CornerRadius::same(20), p.peer_slot);
        let inner = area.shrink(18.0);
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        c.add(egui::Label::new(ui::job(&[Run(title, font(16.0, Weight::Semibold), p.on_peer)], inner.width())).wrap());
        c.add_space(8.0);
        c.add(egui::Label::new(ui::job(&[Run(body, font(14.0, Weight::Regular), p.on_peer)], inner.width())).wrap());
        let y = inner.bottom() - 44.0;
        let half = (inner.width() - 8.0) / 2.0;
        let main = if stopped { Button::new(tr("Volver a compartir", "Share again"), Variant::Primary).wide(inner.width()) } else { Button::new(tr("Abrir Ajustes", "Open Settings"), Variant::Primary).wide(half) };
        if main.show_at(ui, p, pos2(inner.left(), y)).clicked() {
            crate::platform::ask_share_again();
        }
        if !stopped && Button::new(tr("Reabrir", "Reopen"), Variant::Quiet).wide(half).show_at(ui, p, pos2(inner.left() + half + 8.0, y)).clicked() {
            acts.push(Act::HangUp);
            crate::platform::reopen_after_exit();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    /// Lo que se quiere tocar sin salir de la conexión: las pantallas, el marco y el tema.
    fn quick_settings_view(&mut self, ui: &mut Ui, p: &Palette, area: Rect) {
        let mut area = area;
        // Qué pantallas ve el otro PC. Dar más, como el permiso de administrador, no
        // puede hacerlo un clic suyo; quitarlas, sí.
        if let Some(io) = self.call.io.clone() {
            let list = panel_screens(&io);
            // Una sola sale si no está permitida: es la que se eligió en el aviso del sistema.
            if list.len() > 1 || list.iter().any(|(_, _, on)| !on) {
                let now = io.monitor();
                let last = list.iter().filter(|(_, _, on)| *on).count() == 1;
                let tiles: Vec<_> = list.iter().map(|(n, m, on)| share_tile(*n, m, *on, now.as_ref() == Some(m), last)).collect();
                self.show_numbers = list.iter().zip(&tiles).map(|((_, m, _), t)| ScreenNumber::new(m, t, true)).collect();
                let locked = crate::input_inject::remote_click_recent();
                // Cuatro van de dos en dos; las demás, de tres en tres.
                let cols = if list.len() == 4 { 2 } else { 3 };
                let mut rects = row_rects(list.len(), cols, vec2((area.width() + 6.0) / cols as f32 - 6.0, 58.0));
                // Si la última fila no se llena, va centrada.
                let rest = list.len() % cols;
                if list.len() > cols && rest > 0 {
                    let start = list.len() - rest;
                    let shift = (area.width() - rects[start + rest - 1].right()) / 2.0;
                    rects[start..].iter_mut().for_each(|r| *r = r.translate(vec2(shift, 0.0)));
                }
                let mut c = ui.new_child(UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)));
                c.spacing_mut().item_spacing = vec2(0.0, 0.0);
                if let Some((_, m, on)) = share_tiles(&mut c, p, &tiles, &rects, area.width(), false, locked).map(|i| &list[i]) {
                    io.share_screen(&m.name, !on);
                    ui.ctx().request_repaint();
                }
                if locked {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                area.min.y = c.min_rect().bottom() + 14.0;
            }
        }
        let s = &mut self.store.settings;
        let before = (s.show_frame, s.theme);
        let row = Rect::from_min_size(area.min + vec2(0.0, 4.0), vec2(area.width(), 44.0));
        if crate::platform::SYSTEM_ASKS {
            // Las pantallas se eligen en el aviso del sistema, y aquí no hay marco.
            ui.painter().text(pos2(row.left(), row.top() + 12.0), Align2::LEFT_CENTER, tr("Pantallas", "Screens"), font(15.0, Weight::Semibold), p.on_peer);
            ui.painter().text(pos2(row.left(), row.top() + 33.0), Align2::LEFT_CENTER, tr("Se eligen en el aviso del sistema", "Chosen in your system's prompt"), font(13.0, Weight::Regular), p.sub);
            let b = Button::new(tr("Cambiar", "Change"), Variant::Quiet).enabled(!crate::input_inject::remote_click_recent());
            if b.show_at(ui, p, pos2(row.right() - 96.0, row.top() + 1.0)).clicked() {
                crate::platform::ask_share_again();
                self.quick_settings = false;
            }
        } else {
            ui.painter().text(pos2(row.left(), row.top() + 12.0), Align2::LEFT_CENTER, tr("Marco en la pantalla", "Screen border"), font(15.0, Weight::Semibold), p.on_peer);
            ui.painter().text(pos2(row.left(), row.top() + 33.0), Align2::LEFT_CENTER, tr("El borde azul mientras hay alguien dentro", "Shown while someone is connected"), font(13.0, Weight::Regular), p.sub);
            let mut c = ui.new_child(UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center)));
            ui::switch(&mut c, p, &mut s.show_frame, false, true);
            // El marco avisa de que hay alguien dentro: no lo quita un clic del otro PC.
            if before.0 && !s.show_frame && crate::input_inject::remote_click_recent() {
                s.show_frame = true;
            }
        }
        let y = row.bottom() + 28.0;
        ui.painter().text(pos2(area.left(), y), Align2::LEFT_CENTER, tr("Tema", "Theme"), font(15.0, Weight::Semibold), p.on_peer);
        let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(area.left(), y + 18.0), vec2(area.width(), 42.0))));
        theme_picker(&mut c, p, &mut s.theme, tr("Sistema", "System"), Some(area.width()));
        if before != (s.show_frame, s.theme) {
            self.store.save_settings();
        }
    }

    /// Bloque de las ventanas de administrador: solo con control, y solo las permite
    /// quien está delante. Si se quita el control después, quedan en pausa.
    fn admin_tile(&mut self, ui: &mut Ui, p: &Palette, rect: Rect, control: bool) {
        use crate::admin::AdminState as A;
        let Some(io) = self.call.io.clone() else { return };
        let state = io.admin().map(|a| a.state()).filter(|s| control || matches!(s, A::Active | A::Asking));
        let given = state == Some(A::Active);
        let active = given && control;
        let asking = state == Some(A::Asking);
        let note = match state {
            Some(A::Asking) => tr("Acepta el aviso de Windows", "Accept the Windows prompt"),
            Some(A::Active) if control => tr("Puede usarlas", "Allowed"),
            Some(A::Active) => tr("En pausa, sin ratón ni teclado", "Paused, view only"),
            Some(A::Refused) => tr("No se dio el permiso", "Permission denied"),
            _ => tr("No puede usarlas", "Not allowed"),
        };
        let (bg, ink) = ui::tile_colors(p, active);
        ui.painter().rect_filled(rect, CornerRadius::same(20), bg);
        let ic = Rect::from_min_size(pos2(rect.left() + 16.0, rect.center().y - 11.0), vec2(22.0, 22.0));
        if asking {
            ui::spinner(ui, ic.center(), 18.0, ink);
        } else {
            ui::icon(ui.painter(), if active { Icon::ShieldCheck } else { Icon::Shield }, ic, ink);
        }
        ui::tile_text(ui, pos2(rect.left() + 48.0, rect.center().y), tr("Ventanas de administrador", "Administrator windows"), note, 14.0, ink);
        if asking || !(control || given) {
            return;
        }
        // Si el otro PC acaba de hacer clic, el clic podría ser suyo: no cuenta para dar
        // permisos (para quitarlos, sí).
        let remote_busy = !given && crate::input_inject::remote_click_recent();
        let label = if given { tr("Quitar", "Remove") } else { tr("Permitir", "Allow") };
        let f = font(13.0, Weight::Semibold);
        let bw = ui::text_size(ui, label, &f).x + 24.0;
        let b = Rect::from_min_size(pos2(rect.right() - 12.0 - bw, rect.center().y - 18.0), vec2(bw, 36.0));
        let resp = ui.interact(b, ui.scope_id().with("administrador"), if remote_busy { Sense::hover() } else { Sense::click() });
        let (mut fill, mut text) = if active { (p.plug_btn_ink, p.action) } else { (p.action, p.plug_btn_ink) };
        if remote_busy {
            (fill, text) = (fill.gamma_multiply(0.45), text.gamma_multiply(0.45));
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        } else if resp.hovered() {
            fill = fill.lerp_to_gamma(text, 0.1);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().rect_filled(b, CornerRadius::same(18), fill);
        ui::focus_ring(ui, p, &resp, b, 18.0);
        ui.painter().text(b.center(), Align2::CENTER_CENTER, label, f, text);
        if resp.clicked() {
            if given { io.drop_admin() } else { io.request_admin() }
        }
    }

    /// El número de cada pantalla, en grande y abajo a la izquierda de cada una, mientras
    /// se elige cuáles se enseñan. Como el marco: no coge clics ni sale en la imagen que
    /// recibe el otro PC.
    fn screen_numbers(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut list = std::mem::take(&mut self.show_numbers);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if crate::platform::SYSTEM_ASKS {
            list.clear(); // allí no se pueden poner ventanas encima (ver `overlay`)
        }
        self.numbers.retain(|n, _| list.iter().any(|s| s.n == *n));
        let ppp = crate::overlay::scale(ctx.pixels_per_point());
        for s in list {
            let id = egui::ViewportId::from_hash_of(("reflex-desk-numero", s.n));
            // Nace fuera de la vista: Windows la abre con un fondo blanco.
            let start = pos2(s.monitor.left as f32, crate::overlay::birth_y(&s.monitor) as f32) / ppp;
            // Como en el marco, la posición del builder no cambia después de crearla.
            let entry = self.numbers.entry(s.n).or_insert_with(|| (start, s.clone(), NumberFade::new()));
            // Entra y sale con un fundido: la ventana sigue ahí, siempre pintada.
            if let Some(again) = entry.2.step(s.visible) {
                ctx.request_repaint_after(again);
            }
            crate::overlay::fade_overlay(&number_title(s.n), entry.2.level);
            if entry.1 != s {
                entry.1 = s.clone();
                ctx.request_repaint_of(id);
            }
            // Nace oculta, y también vuelve si se escondió al minimizar: oculta, no se pinta.
            if !minimized && crate::overlay::show_overlay(&number_title(s.n)) {
                ctx.request_repaint_of(id);
            }
            let builder = egui::ViewportBuilder::default()
                .with_title(number_title(s.n))
                .with_decorations(false)
                .with_transparent(true)
                .with_mouse_passthrough(true)
                .with_always_on_top()
                .with_taskbar(false)
                .with_resizable(false)
                .with_active(false)
                .with_visible(false)
                .with_position(entry.0)
                .with_inner_size(NUMBER_SIZE);
            let (fill, ink) = if s.shown { (p.action, p.plug_btn_ink) } else { (p.peer_slot, p.on_peer) };
            ctx.show_viewport_deferred(id, builder, move |ui, _| {
                // En píxeles físicos, con la escala de su propia pantalla.
                let scale = crate::overlay::scale(ui.ctx().pixels_per_point());
                let size = NUMBER_SIZE * scale;
                let bottom = s.monitor.top + s.monitor.height as i32 - (40.0 * scale) as i32;
                crate::overlay::place_overlay(&number_title(s.n), s.monitor.left, bottom - size.y as i32, size.x as i32, size.y as i32);
                egui::CentralPanel::no_frame().frame(egui::Frame::NONE).show(ui, |ui| {
                    let r = ui.ctx().content_rect();
                    let k = r.height() / NUMBER_SIZE.y;
                    let card = r.shrink(40.0 * k);
                    let radius = CornerRadius::same((28.0 * k) as u8);
                    let shadow = egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(60) };
                    ui.painter().add(shadow.as_shape(card, radius));
                    ui.painter().rect_filled(card, radius, fill);
                    let x = card.left() + 26.0 * k;
                    ui.painter().text(pos2(x - 4.0 * k, card.top() + 84.0 * k), Align2::LEFT_CENTER, s.n.to_string(), font(120.0 * k, Weight::Bold), ink);
                    ui.painter().text(pos2(x, card.bottom() - 33.0 * k), Align2::LEFT_CENTER, s.note, font(16.0 * k, Weight::Semibold), ink);
                });
            });
        }
    }

    /// Marco de color alrededor de la pantalla que se ve, con una pestaña arriba. No
    /// coge clics y está siempre encima.
    fn control_frame(&mut self, ctx: &egui::Context, p: &Palette) {
        let State::Live { remote, .. } = &self.call.state else { return };
        let name = self.name_of(&remote.code, &remote.name);
        let control = self.call.perms.control;
        let ppp = crate::overlay::scale(ctx.pixels_per_point());
        // La pantalla que se envía puede cambiar si el otro PC elige otra.
        if let Some(m) = self.call.io.as_ref().and_then(|io| io.monitor()) {
            self.sent_monitor = Some(m);
        }
        let (pos, size) = match &self.sent_monitor {
            Some(m) => (pos2(m.left as f32 / ppp, crate::overlay::birth_y(m) as f32 / ppp), vec2(m.width as f32 / ppp, m.height as f32 / ppp)),
            None => (pos2(0.0, 0.0), ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0))),
        };
        let builder = egui::ViewportBuilder::default()
            .with_title(crate::overlay::FRAME_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_mouse_passthrough(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false)
            .with_visible(false)
            // La posición del builder no cambia (si cambiara, egui movería la ventana en
            // puntos y, entre monitores con distinta escala, rebota). La de verdad se pone
            // en píxeles físicos dentro de la ventana, con SetWindowPos.
            // Nace fuera de la vista y no se enseña hasta que está lista (ver `SETTLE`).
            .with_position(*self.frame_origin.get_or_insert(pos))
            .with_inner_size(*self.frame_size.get_or_insert(size));
        let since = *self.frame_since.get_or_insert_with(Instant::now);
        // La ventana nace oculta: hay que enseñarla en cuanto exista.
        if crate::overlay::show_overlay(crate::overlay::FRAME_TITLE) {
            ctx.request_repaint_of(egui::ViewportId::from_hash_of("reflex-desk-marco"));
        }
        if since.elapsed() < crate::overlay::SETTLE {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        let io = self.call.io.clone();
        let sent = self.sent_monitor.clone();
        let tab = if control { tf!("{name} controla tu PC", "{name} is controlling your PC") } else { tf!("{name} ve tu pantalla", "{name} is viewing your screen") };
        // Diferido y no inmediato: eframe no siempre puede crear una ventana inmediata
        // (si el fotograma no sale del bucle de eventos), y entonces egui se cae con
        // «the user callback was never called».
        let font_tab = font(16.0, Weight::Semibold);
        let (fill, ink) = (p.brand_screen, p.on_brand);
        ctx.show_viewport_deferred(egui::ViewportId::from_hash_of("reflex-desk-marco"), builder, move |ui, _| {
            // La pantalla se mira aquí y no al crear la ventana: puede haber cambiado.
            let mut gap = 0.0;
            if let Some(m) = io.as_ref().and_then(|io| io.monitor()).or_else(|| sent.clone()) {
                crate::overlay::place_frame(&m);
                gap = crate::overlay::top_gap(&m);
                let wait = crate::overlay::SETTLE.saturating_sub(since.elapsed());
                if wait.is_zero() {
                    crate::overlay::fade_overlay(crate::overlay::FRAME_TITLE, 1.0);
                } else {
                    ui.ctx().request_repaint_after(wait);
                }
            }
            egui::CentralPanel::no_frame().frame(egui::Frame::NONE).show(ui, |ui| {
                let r = ui.ctx().content_rect();
                let painter = ui.painter();
                painter.rect_stroke(r, 0.0, egui::Stroke::new(8.0, fill), egui::StrokeKind::Inside);
                let f = font_tab.clone();
                let tw = ui::text_size(ui, &tab, &f).x;
                let t = Rect::from_min_size(pos2(r.center().x - (tw + 48.0) / 2.0, r.top() + gap), vec2(tw + 48.0, 40.0));
                painter.rect_filled(t, CornerRadius { nw: 0, ne: 0, sw: 20, se: 20 }, fill);
                painter.text(t.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, &tab, f, ink);
            });
        });
    }
}

/// Cuánto se ve ahora mismo el número de una pantalla.
struct NumberFade {
    since: Instant,
    last: Instant,
    level: f32,
}

impl NumberFade {
    fn new() -> Self {
        Self { since: Instant::now(), last: Instant::now(), level: 0.0 }
    }

    /// Avanza el fundido hacia lo que toca. Devuelve cuándo hay que seguir, si no ha acabado.
    fn step(&mut self, visible: bool) -> Option<Duration> {
        let wait = crate::overlay::SETTLE.saturating_sub(self.since.elapsed());
        if !wait.is_zero() {
            // Recién creada: se sigue mirando hasta que exista y esté lista.
            return Some(wait.min(Duration::from_millis(30)));
        }
        // Tras un rato sin pintar, el fundido empieza desde el principio, sin saltos.
        let dt = self.last.elapsed().as_secs_f32().min(0.034);
        self.last = Instant::now();
        let to = if visible { 1.0 } else { 0.0 };
        self.level = if visible { self.level + dt / 0.15 } else { self.level - dt / 0.15 }.clamp(0.0, 1.0);
        (self.level != to).then_some(Duration::ZERO)
    }
}

/// Lo que dice el número grande de una pantalla.
#[derive(Clone, PartialEq)]
struct ScreenNumber {
    n: usize,
    monitor: crate::capture::Monitor,
    shown: bool,
    note: &'static str,
    /// Si toca enseñarlo ahora.
    visible: bool,
}

impl ScreenNumber {
    fn new(m: &crate::capture::Monitor, t: &ShareTile, visible: bool) -> Self {
        let note = match (t.seen, t.shown) {
            (true, _) => tr("La ve ahora", "Viewing now"),
            (_, true) => tr("Puede verla", "Shared"),
            _ => tr("No puede verla", "Not shared"),
        };
        Self { n: t.n, monitor: m.clone(), shown: t.shown, note, visible }
    }
}

/// Ventana del número: la tarjeta de 200x193 y 40 alrededor para su sombra.
const NUMBER_SIZE: egui::Vec2 = egui::Vec2::new(280.0, 273.0);

fn number_title(n: usize) -> String {
    format!("Reflex Desk: pantalla {n}")
}

// ---------------------------------------------------------------------------
// Ajustes.

impl DeskApp {
    fn settings_view(&mut self, ui: &mut Ui, p: &Palette) {
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            let full = ui.max_rect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let origin = ui.min_rect().top();
                self.title_bar(ui, p, origin);
                let width = full.width();
                let margin = if width < 640.0 { 20.0 } else { 56.0 };
                let col = (width - margin * 2.0).min(1068.0);
                let x0 = (width - col) / 2.0;
                let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(x0, origin + 44.0 + 28.0), vec2(col, 10_000.0))).layout(egui::Layout::top_down(egui::Align::Min)));
                child.spacing_mut().item_spacing = vec2(8.0, 0.0);
                self.settings_content(&mut child, p, col, width >= 1000.0);
                let bottom = child.min_rect().bottom() + 64.0;
                ui.allocate_rect(Rect::from_min_max(pos2(0.0, origin), pos2(width, bottom)), Sense::hover());
            });
        });
    }

    fn settings_content(&mut self, ui: &mut Ui, p: &Palette, w: f32, two_cols: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (r, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
            ui.painter().circle_filled(r.center(), 22.0, if resp.hovered() { p.peer_slot.lerp_to_gamma(p.on_peer, 0.08) } else { p.peer_slot });
            ui::focus_ring(ui, p, &resp, r, 22.0);
            ui::icon(ui.painter(), Icon::ArrowLeft, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), p.on_peer);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.view = View::Home;
            }
            ui.label(ui::job(&[Run(tr("Ajustes", "Settings"), font(34.0, Weight::Bold), p.on_peer)], f32::INFINITY));
        });
        gap(ui, 24.0);
        let panel_w = if two_cols { w - 280.0 - 48.0 } else { w };
        let code = self.identity.lock().unwrap().code.clone();
        let mut changed = false;
        let mut go_new_code = false;
        let mut copied = false;
        let mut screens_off = false;
        let mut command_copied = false;
        let packages = &self.packages;
        let s = &mut self.store.settings;

        section(ui, p, tr("Este PC", "This PC"), tr("Así te ven los demás cuando les pides entrar o te tienen guardado.", "How you appear to other people when you connect or when they save your PC."), two_cols, panel_w, false, |ui| {
            row(ui, panel_w, |ui| {
                text(ui, tr("Nombre", "Name"), 14.0, Weight::Medium, p.on_peer);
                gap(ui, 6.0);
                let mut name = if s.pc_name.is_empty() { crate::platform::pc_name() } else { s.pc_name.clone() };
                let resp = ui::field(ui, p, &mut name, vec2(420.0f32.min(panel_w - 56.0), 44.0), font(15.0, Weight::Medium), "", true, false, 12.0);
                if resp.changed() {
                    s.pc_name = name.chars().take(40).collect();
                }
                if resp.lost_focus() {
                    changed = true;
                }
                gap(ui, 6.0);
                text(ui, tr("Lo ve quien te llama y quien te tiene guardado.", "Visible to people who connect to you or have saved your PC."), 13.0, Weight::Regular, p.sub);
            });
            let top = ui.cursor().min;
            ui.painter().text(top + vec2(0.0, 14.0), Align2::LEFT_TOP, tr("Tu código", "Your code"), font(15.0, Weight::Medium), p.on_peer);
            ui.painter().text(top + vec2(0.0, 36.0), Align2::LEFT_TOP, format_code(&code), font(22.0, Weight::Bold), p.on_peer);
            let b = Button::new(tr("Código nuevo", "New code"), Variant::Quiet);
            let bw = b.size(ui).x;
            if b.show_at(ui, p, pos2(top.x + panel_w - 56.0 - bw, top.y + 20.0)).clicked() {
                go_new_code = true;
            }
            ui.allocate_exact_size(vec2(panel_w - 56.0, 72.0), Sense::hover());
        });

        section(ui, p, "General", "", two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, tr("Iniciar con el PC", "Open at startup"), tr("Se abre minimizado al encender el PC, y así tu código funciona desde el principio.", "Opens minimized when you turn on your PC, so people can reach you right away."), |ui| {
                if ui::switch(ui, p, &mut s.autostart, false, true).changed() {
                    crate::platform::set_autostart(crate::platform::AUTOSTART_NAME, s.autostart);
                    changed = true;
                }
            });
            setting_row(ui, p, panel_w, tr("Tema", "Theme"), "", |ui| changed |= theme_picker(ui, p, &mut s.theme, if panel_w > 520.0 { tr("El del sistema", "System") } else { tr("Sistema", "System") }, None));
            // «Español» y «English» van siempre en su propio idioma.
            setting_row(ui, p, panel_w, tr("Idioma", "Language"), "", |ui| {
                let all = [Lang::Auto, Lang::Es, Lang::En];
                let cur = all.iter().position(|l| *l == i18n::pref()).unwrap_or(0);
                if let Some(i) = ui::segmented(ui, p, cur, &[tr("El del sistema", "System"), "Español", "English"], 42.0, None) {
                    i18n::set(all[i]);
                }
            });
            // En Linux el aviso de que se comparte la pantalla lo pone el escritorio.
            if !crate::platform::SYSTEM_ASKS {
                setting_row(ui, p, panel_w, tr("Mostrar el marco en la pantalla", "Show a border around the screen"), tr("El borde de color y el aviso de arriba mientras alguien está en tu PC.", "A border and a label at the top while someone is connected to your PC."), |ui| {
                    changed |= ui::switch(ui, p, &mut s.show_frame, false, true).changed();
                });
            }
        });

        section(ui, p, tr("Cuando alguien quiera entrar", "When someone wants to connect"), tr("Nunca entra nadie sin que lo aceptes en ese momento.", "Nobody gets in unless you accept each time."), two_cols, panel_w, true, |ui| {
            use crate::store::AcceptMode as A;
            if ui::radio(ui, p, s.accept == A::AskAlways, tr("Preguntarme siempre", "Always ask"), tr("Ves quién es y decides. Si no contestas en 30 segundos, se rechaza sola.", "See who it is and decide. If you don't answer within 30 seconds, the request is declined."), panel_w - 56.0).clicked() {
                s.accept = A::AskAlways;
                changed = true;
            }
            gap(ui, 8.0);
            if ui::radio(ui, p, s.accept == A::Never, tr("No aceptar conexiones", "Don't accept connections"), tr("Nadie puede pedirte entrar hasta que lo vuelvas a cambiar.", "Nobody can send you a request until you change this."), panel_w - 56.0).clicked() {
                s.accept = A::Never;
                changed = true;
            }
            let (screen, control) = crate::platform::missing_permissions();
            if screen {
                setting_row(ui, p, panel_w, tr("Permiso para enseñar la pantalla", "Permission to share the screen"), tr("Sin él, quien entre no ve nada. Después hay que reabrir Reflex Desk.", "Without it, others can't see anything. Reopen Reflex Desk afterwards."), |ui| {
                    if Button::new(tr("Abrir Ajustes", "Open Settings"), Variant::Quiet).show(ui, p).clicked() {
                        crate::platform::ask_share_again();
                    }
                });
            }
            if control {
                setting_row(ui, p, panel_w, tr("Permiso para el ratón y el teclado", "Permission for mouse and keyboard"), tr("Sin él, quien entre solo puede mirar. Activa Reflex Desk en la lista que se abre.", "Without it, others can only watch. Turn on Reflex Desk in the list that opens."), |ui| {
                    if Button::new(tr("Abrir Ajustes", "Open Settings"), Variant::Quiet).show(ui, p).clicked() {
                        crate::platform::ask_shortcuts_permission();
                    }
                });
            }
            if crate::platform::clipboard_asks() {
                setting_row(ui, p, panel_w, tr("Permiso para el portapapeles", "Permission for the clipboard"), tr("Para que lo que copies pase al otro PC sin que macOS pregunte cada vez, elige «Permitir» en Reflex Desk.", "To share what you copy without macOS asking every time, choose “Allow” for Reflex Desk."), |ui| {
                    if Button::new(tr("Abrir Ajustes", "Open Settings"), Variant::Quiet).show(ui, p).clicked() {
                        crate::platform::ask_clipboard_permission();
                    }
                });
            }
        });

        section(ui, p, tr("Conexiones rápidas", "Quick connections"), tr("Los equipos que aparecen en el inicio.", "The PCs on your home screen."), two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, tr("Guardar la última imagen de cada pantalla", "Save a preview of each PC"), tr("Se queda solo en este PC. Si lo desactivas, las tarjetas van sin imagen.", "Stays on this PC. If you turn this off, cards won't show a preview."), |ui| {
                if ui::switch(ui, p, &mut s.save_screens, false, true).changed() {
                    screens_off = !s.save_screens;
                    changed = true;
                }
            });
        });

        section(ui, p, tr("Imagen", "Display"), tr("Cómo ves el PC de los demás.", "How other PCs look on your screen."), two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, tr("Usar la tarjeta gráfica para la imagen", "Use hardware acceleration"), tr("Desactívalo si la imagen se ve con fallos o rayas.", "Turn this off if you see glitches or lines."), |ui| {
                if ui::switch(ui, p, &mut s.use_gpu, false, true).changed() {
                    changed = true;
                }
            });
            if cfg!(target_os = "linux") {
                setting_row(ui, p, panel_w, tr("Enviar tu pantalla con la tarjeta gráfica (en pruebas)", "Share your screen using the graphics card (experimental)"), tr("Puede bajar el retardo. Desactívalo si los demás ven mal tu pantalla. Se aplica en la siguiente conexión.", "Can reduce the delay. Turn it off if others see your screen with glitches. Applies from the next connection."), |ui| {
                    if ui::switch(ui, p, &mut s.linux_card_encode, false, true).changed() {
                        changed = true;
                    }
                });
            }
            if !packages.is_empty() && s.linux_card_encode {
                setting_row(ui, p, panel_w, tr("Falta un paso para usarla", "One more step to use it"), tr("Copia el comando, pégalo en la Terminal y vuelve a abrir Reflex Desk.", "Copy the command, paste it into Terminal and reopen Reflex Desk."), |ui| {
                    if Button::new(tr("Copiar comando", "Copy command"), Variant::Quiet).show(ui, p).clicked() {
                        ui.ctx().copy_text(format!("sudo apt install {}", packages.join(" ")));
                        command_copied = true;
                    }
                });
            }
        });

        section(ui, p, tr("Portapapeles", "Clipboard"), tr("Lo que viene marcado al aceptar a alguien. Lo puedes cambiar en cada conexión.", "The default when you accept someone. You can change it for each connection."), two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, tr("Dejar usar mi portapapeles", "Share my clipboard"), tr("Solo texto, en los dos sentidos.", "Text only, in both directions."), |ui| {
                if ui::switch(ui, p, &mut s.clipboard_default, false, true).changed() {
                    changed = true;
                }
            });
        });

        let version = crate::app_id::get().version;
        section(ui, p, tr("Acerca de", "About"), "", two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, &format!("Reflex Desk {version}"), tr("Libre, open source y sin límite de tiempo.", "Free, open source, no time limits."), |ui| {
                if ui::link(ui, p, tr("Ver el código", "View source code"), Some(Icon::ArrowUpRight)).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab("https://github.com/anxo0/reflex"));
                }
            });
            setting_row(ui, p, panel_w, tr("Diagnóstico", "Diagnostics"), tr("Datos técnicos para enviar si algo falla. No incluye nada de tu pantalla.", "Technical details to send if something goes wrong. Nothing on your screen is included."), |ui| {
                if Button::new(tr("Copiar diagnóstico", "Copy diagnostics"), Variant::Quiet).show(ui, p).clicked() {
                    ui.ctx().copy_text(diagnostics(version));
                    copied = true;
                }
            });
        });
        if changed {
            self.store.save_settings();
        }
        if screens_off {
            crate::store::forget_screens();
            self.thumbs.clear();
        }
        if go_new_code {
            self.confirm_new_code = true;
            self.view = View::Home;
        }
        if command_copied {
            self.notice(tr("Comando copiado.", "Command copied."), ToastKind::Ok, Icon::Check);
        }
        if copied {
            self.notice(tr("Diagnóstico copiado.", "Diagnostics copied."), ToastKind::Ok, Icon::Check);
        }
    }
}

/// Sección de Ajustes: encabezado a la izquierda (280) y panel a la derecha, o uno
/// encima de otro en ventanas estrechas.
fn section(ui: &mut Ui, p: &Palette, title: &str, help: &str, two_cols: bool, panel_w: f32, padded: bool, add: impl FnOnce(&mut Ui)) {
    gap(ui, 26.0);
    let start = ui.cursor().min;
    let head_w = if two_cols { 280.0 } else { panel_w };
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(start, vec2(head_w, 400.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing.y = 0.0;
    c.label(ui::job(&[Run(title, font(20.0, Weight::Semibold), p.on_peer)], head_w));
    if !help.is_empty() {
        gap(&mut c, 6.0);
        c.label(ui::job(&[Run(help, font(14.0, Weight::Regular), p.on_peer)], head_w));
    }
    let head_h = c.min_rect().height();
    let (panel_x, panel_top) = if two_cols { (start.x + 280.0 + 48.0, start.y) } else { (start.x, start.y + head_h + 16.0) };
    let bg = ui.painter().add(egui::Shape::Noop);
    let pad = if padded { vec2(28.0, 24.0) } else { vec2(28.0, 8.0) };
    let inner = Rect::from_min_size(pos2(panel_x + pad.x, panel_top + pad.y), vec2(panel_w - pad.x * 2.0, 2000.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing.y = 0.0;
    add(&mut c);
    let panel = Rect::from_min_max(pos2(panel_x, panel_top), pos2(panel_x + panel_w, c.min_rect().bottom() + pad.y));
    ui.painter().set(bg, egui::Shape::rect_filled(panel, CornerRadius::same(28), p.band));
    let bottom = panel.bottom().max(start.y + head_h);
    ui.allocate_rect(Rect::from_min_max(start, pos2(start.x + 1.0, bottom)), Sense::hover());
}

/// Fila de ajuste libre (alto mínimo 68, relleno vertical 12).
fn row(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui)) {
    let top = ui.cursor().min;
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(top.x, top.y + 12.0), vec2(w - 56.0, 400.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing.y = 0.0;
    add(&mut c);
    let h = (c.min_rect().height() + 24.0).max(68.0);
    ui.allocate_exact_size(vec2(w - 56.0, h), Sense::hover());
}

/// Lo que macOS va a pedir al aceptar, si falta algún permiso.
fn missing_permissions_note(control: bool) -> Option<&'static str> {
    match crate::platform::missing_permissions() {
        (true, no_control) if no_control && control => Some(tr("Este Mac aún no tiene permiso para enseñar la pantalla ni para que otro lo use. Al aceptar te diremos dónde darlo.", "This Mac doesn't have permission yet to share its screen or let others use it. After you accept, we'll show you where to allow it.")),
        (true, _) => Some(tr("Este Mac aún no tiene permiso para enseñar la pantalla. Al aceptar te diremos dónde darlo.", "This Mac doesn't have permission yet to share its screen. After you accept, we'll show you where to allow it.")),
        (false, true) if control => Some(tr("Para usar el ratón y el teclado falta un permiso de macOS. Al aceptar te diremos dónde darlo.", "Mouse and keyboard control needs a macOS permission. After you accept, we'll show you where to allow it.")),
        _ => None,
    }
}

/// Fila de ajuste con título y nota a la izquierda y el control a la derecha.
fn setting_row(ui: &mut Ui, p: &Palette, w: f32, title: &str, note: &str, control: impl FnOnce(&mut Ui)) {
    let inner_w = w - 56.0;
    let top = ui.cursor().min;
    let text_w = (inner_w - 320.0).max(180.0);
    // Se mide el texto antes para centrarlo en vertical con el control.
    let title_job = ui::job(&[Run(title, font(15.0, Weight::Medium), p.on_peer)], text_w);
    let note_job = ui::job(&[Run(note, font(14.0, Weight::Regular), p.sub)], text_w);
    let (title_h, note_h) = ui.fonts_mut(|f| (f.layout_job(title_job.clone()).size().y, f.layout_job(note_job.clone()).size().y));
    let text_h = title_h + if note.is_empty() { 0.0 } else { 2.0 + note_h };
    let h = (text_h + 24.0).max(68.0);
    let mut t = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(top.x, top.y + (h - text_h) / 2.0), vec2(text_w, 400.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    t.spacing_mut().item_spacing.y = 0.0;
    t.label(title_job);
    if !note.is_empty() {
        gap(&mut t, 2.0);
        t.label(note_job);
    }
    let ctl = Rect::from_min_max(pos2(top.x + text_w + 24.0, top.y), pos2(top.x + inner_w, top.y + h));
    let mut c = ui.new_child(UiBuilder::new().max_rect(ctl).layout(egui::Layout::right_to_left(egui::Align::Center)));
    control(&mut c);
    ui.allocate_exact_size(vec2(inner_w, h), Sense::hover());
}

// ---------------------------------------------------------------------------
// Avisos y textos.

/// Alto del pie de la ventana.
const FOOTER_H: f32 = 44.0;

/// Lo que enseña el pie sobre la actualización.
enum UpdateLine {
    Downloading { version: String, progress: f32 },
    /// `installs`: se instala desde aquí; si no, solo se abre la página.
    Available { version: String, installs: bool },
    Failed { error: String },
}

impl DeskApp {
    /// Actualizaciones. El exe suelto y el portable se actualizan solos, pero nunca con
    /// una llamada en marcha; el instalado pregunta en el pie, porque Windows pide permiso.
    fn run_update(&mut self, ctx: &egui::Context) {
        use crate::update::Stage;
        match self.updater.stage() {
            Stage::Available(rel) if self.call.is_idle() && rel.installs_silently() => self.updater.install(ctx),
            Stage::Restarting => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
    }

    /// Lo que cuenta el pie de la actualización, o `None` si no hay nada que contar.
    fn update_line(&self) -> Option<UpdateLine> {
        use crate::update::Stage;
        // Solo en depuración: `REFLEX_DESK_ACTUALIZAR=bajando|hay|fallo` finge cada estado.
        if cfg!(debug_assertions) {
            if let Ok(v) = std::env::var("REFLEX_DESK_ACTUALIZAR") {
                let version = "9.9.9".to_string();
                return match v.as_str() {
                    "bajando" => Some(UpdateLine::Downloading { version, progress: (self.started.elapsed().as_secs_f32() / 20.0) % 1.0 }),
                    "hay" => Some(UpdateLine::Available { version, installs: true }),
                    "fallo" => Some(UpdateLine::Failed { error: tr("Sin conexión con GitHub", "Can't reach GitHub").into() }),
                    _ => None,
                };
            }
        }
        match self.updater.stage() {
            Stage::Available(rel) if self.call.is_idle() && !rel.installs_silently() => Some(UpdateLine::Available { version: rel.version.clone(), installs: rel.can_install() }),
            Stage::Downloading { version, progress } => Some(UpdateLine::Downloading { version, progress }),
            Stage::Failed { error, .. } => Some(UpdateLine::Failed { error }),
            _ => None,
        }
    }

    /// Pie de la ventana: la versión a la izquierda y la actualización a la derecha.
    fn footer(&mut self, ui: &mut Ui, p: &Palette) {
        egui::Panel::bottom("pie").exact_size(FOOTER_H).show_separator_line(false).frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            let r = ui.max_rect();
            let cy = r.center().y;
            let now = Instant::now();
            self.notices.retain(|n| n.until > now);
            let narrow = r.width() < 720.0;
            // En una ventana estrecha el aviso ocupa también el sitio de la versión.
            if self.notices.is_empty() || !narrow {
                ui.painter().text(pos2(r.left() + 16.0, cy), Align2::LEFT_CENTER, tf!("Versión {}", "Version {}", crate::app_id::get().version), font(12.0, Weight::Regular), p.sub);
            }
            if let Some(n) = self.notices.last() {
                ui.ctx().request_repaint_after(n.until - now);
                let x = Rect::from_center_size(pos2(r.right() - 16.0 - 14.0, cy), vec2(28.0, 28.0));
                let close = ui.interact(x, ui.scope_id().with("cerrar-aviso"), Sense::click()).on_hover_text(tr("Cerrar", "Close"));
                let left = r.left() + if narrow { 16.0 } else { 120.0 };
                let galley = egui::WidgetText::from(egui::RichText::new(&n.text).font(font(15.0, Weight::Regular)).color(p.on_peer)).into_galley(ui, Some(egui::TextWrapMode::Truncate), x.left() - 8.0 - 26.0 - left, egui::FontSelection::Default);
                let at = pos2(x.left() - 8.0 - galley.size().x, cy - galley.size().y / 2.0);
                let color = match n.kind {
                    ToastKind::Warn => p.warn,
                    _ => p.brand,
                };
                ui::icon(ui.painter(), n.icon, Rect::from_center_size(pos2(at.x - 17.0, cy), vec2(17.0, 17.0)), color);
                let whole = Rect::from_min_size(at, galley.size());
                let cut = galley.elided;
                ui.painter().galley(at, galley, p.on_peer);
                if cut {
                    ui.interact(whole, ui.scope_id().with("aviso"), Sense::hover()).on_hover_text(&n.text);
                }
                ui::paint_icon_button(ui, p, Icon::X, x, &close, 13.0, p.on_peer, 14.0);
                if close.clicked() {
                    self.notices.pop();
                }
                return;
            }
            let Some(line) = self.update_line() else { return };
            let area = Rect::from_min_max(pos2(r.left() + 120.0, r.top()), pos2(r.right() - 16.0, r.bottom()));
            let mut c = ui.new_child(UiBuilder::new().max_rect(area).layout(egui::Layout::right_to_left(egui::Align::Center)));
            c.spacing_mut().item_spacing = vec2(8.0, 0.0);
            match line {
                UpdateLine::Downloading { version, progress } => {
                    // El porcentaje ocupa siempre lo mismo, para que el texto no baile.
                    let (num, _) = c.allocate_exact_size(vec2(42.0, 24.0), Sense::hover());
                    c.painter().text(num.right_center(), Align2::RIGHT_CENTER, tf!("{:.0} %", "{:.0}%", progress * 100.0), font(15.0, Weight::Semibold), p.on_peer);
                    text(&mut c, &tf!("Actualizando a la {version}", "Updating to {version}"), 15.0, Weight::Regular, p.sub);
                    let (ring, _) = c.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    ui::progress_ring(c.painter(), ring, progress, p.brand, p.track_off);
                    let hover = Rect::from_min_max(pos2(ring.left(), r.top()), area.max);
                    c.interact(hover, c.scope_id().with("bajando"), Sense::hover()).on_hover_text(tr("Al terminar, Reflex Desk se vuelve a abrir sola.", "Reflex Desk will restart when it's done."));
                    c.ctx().request_repaint_after(Duration::from_millis(100));
                }
                UpdateLine::Available { version, installs } => {
                    if ui::small_link(&mut c, p, if installs { tr("Actualizar", "Update") } else { tr("Descargar", "Download") }).clicked() {
                        if installs {
                            self.updater.install(c.ctx());
                        } else if let Some(rel) = self.updater.stage().release() {
                            c.ctx().open_url(egui::OpenUrl::new_tab(&rel.page));
                            self.updater.dismiss();
                        }
                    }
                    text(&mut c, &tf!("Versión {version} disponible", "Version {version} available"), 15.0, Weight::Regular, p.sub);
                }
                UpdateLine::Failed { error } => {
                    if ui::small_link(&mut c, p, tr("Cerrar", "Close")).clicked() {
                        self.updater.dismiss();
                    }
                    if ui::small_link(&mut c, p, tr("Reintentar", "Try again")).clicked() {
                        self.updater.install(c.ctx());
                    }
                    c.label(egui::RichText::new(tr("No se pudo actualizar", "Update failed")).font(font(15.0, Weight::Regular)).color(p.danger)).on_hover_text(error);
                }
            }
        });
    }
}

/// En Mac, si se ha abierto desde el `.dmg`.
fn move_me() -> Notice {
    let text = tr("Arrastra Reflex Desk a Aplicaciones y ábrelo ahí.", "Drag Reflex Desk to Applications and open it there.");
    Notice { text: text.into(), kind: ToastKind::Warn, icon: Icon::TriangleAlert, until: Instant::now() + Duration::from_secs(600) }
}

pub fn duration_text(seconds: u64) -> String {
    let m = seconds / 60;
    if m == 0 {
        format!("{seconds} s")
    } else if m < 60 {
        format!("{m} min")
    } else {
        format!("{} h {} min", m / 60, m % 60)
    }
}

/// «Hoy, 10:47», «Ayer, 21:14», «Sábado, 12:30» o «12 dic, 09:05».
pub fn when_text(ts: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let days = (Local::now().date_naive() - t.date_naive()).num_days();
    let hm = t.format("%H:%M");
    match days {
        0 => tf!("Hoy, {hm}", "Today, {hm}"),
        1 => tf!("Ayer, {hm}", "Yesterday, {hm}"),
        2..=6 => {
            let d = weekday(t.weekday());
            let (first, rest) = d.split_at(1);
            format!("{}{rest}, {hm}", first.to_uppercase())
        }
        _ => {
            let m = month(t.month0());
            format!("{} {m}, {hm}", t.day())
        }
    }
}

fn last_seen_text(ts: Option<i64>) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = ts.and_then(|ts| Local.timestamp_opt(ts, 0).single()) else { return tr("Apagado", "Offline").into() };
    let days = (Local::now().date_naive() - t.date_naive()).num_days();
    match days {
        0 => tr("Apagado desde hoy", "Last online today").into(),
        1 => tr("Apagado desde ayer", "Last online yesterday").into(),
        2..=6 => {
            let d = weekday(t.weekday());
            tf!("Apagado desde el {d}", "Last online {d}")
        }
        _ => tr("Apagado", "Offline").into(),
    }
}

pub fn outcome_text(o: &Outcome) -> String {
    match o {
        Outcome::Offline => tr("Ese PC no tiene Reflex Desk abierto.", "Reflex Desk isn't open on that PC.").into(),
        Outcome::Rejected => tr("No te ha dejado entrar.", "Your request was declined.").into(),
        Outcome::NoAnswer => tr("Nadie ha contestado.", "Nobody answered.").into(),
        Outcome::Busy => tr("Ese PC ya está en otra conexión.", "That PC is already in another session.").into(),
        Outcome::RateLimited => tr("Has hecho demasiados intentos seguidos. Espera un minuto y vuelve a probar.", "Too many attempts in a row. Wait a minute and try again.").into(),
        Outcome::Blocked => tr("Ese PC ha rechazado varias veces seguidas. Prueba más tarde.", "That PC has declined several times in a row. Try again later.").into(),
        Outcome::Cancelled => tr("Conexión cancelada.", "Connection canceled.").into(),
        Outcome::NoRoute => tr("No se ha podido conectar directamente con ese PC. Puede que su red lo impida.", "Couldn't connect directly to that PC. Its network may be blocking the connection.").into(),
        Outcome::Tampered => tr("La identidad de ese PC no cuadra. Se ha cortado por seguridad.", "That PC's identity check failed. The connection was blocked for your safety.").into(),
        Outcome::KeyChanged { .. } => tr("La identidad de ese PC ha cambiado desde la última vez. Puede que alguien se haya quedado con su código. No se ha entrado.", "That PC's identity has changed since last time. Someone else could be using their code, so you weren't connected.").into(),
        Outcome::Ended { by_me, seconds } => {
            let who = if *by_me { tr("Has cortado", "You disconnected") } else { tr("El otro PC ha cortado", "The other PC disconnected") };
            tf!("{who} la conexión ({}).", "{who} ({}).", duration_text(*seconds))
        }
        Outcome::Lost { seconds } => tf!("Se ha perdido la conexión ({}).", "Connection lost ({}).", duration_text(*seconds)),
        Outcome::Error(e) => tf!("Algo ha fallado: {e}", "Something went wrong: {e}"),
    }
}

fn diagnostics(version: &str) -> String {
    let os = crate::platform::os_version();
    let monitors = crate::capture::monitors().iter().map(|m| format!("{}x{}", m.width, m.height)).collect::<Vec<_>>().join(", ");
    tf!("Reflex Desk {version}\n{os}\nServidor: {}\nPantallas: {monitors}\n", "Reflex Desk {version}\n{os}\nServer: {}\nScreens: {monitors}\n", crate::config::server_url())
}

/// Claro, oscuro, grafito o el del sistema. Devuelve si ha cambiado.
fn theme_picker(ui: &mut Ui, p: &Palette, theme: &mut crate::store::Theme, system: &str, width: Option<f32>) -> bool {
    use crate::store::Theme as T;
    let all = [T::Light, T::Dark, T::Graphite, T::System];
    let cur = all.iter().position(|t| t == theme).unwrap_or(0);
    match ui::segmented(ui, p, cur, &[tr("Claro", "Light"), tr("Oscuro", "Dark"), tr("Grafito", "Graphite"), system], 42.0, width) {
        Some(i) => {
            *theme = all[i];
            true
        }
        None => false,
    }
}

/// Menú de los tres puntos de las conexiones rápidas.
const MENU_W: f32 = 232.0;
const MENU_H: f32 = 8.0 + 44.0 * 3.0 + 8.0;

#[cfg(test)]
mod share_tests {
    use super::*;

    fn mon(left: i32, top: i32, width: u32, height: u32) -> crate::capture::Monitor {
        crate::capture::Monitor { name: format!("{left},{top}"), left, top, width, height, primary: left == 0 && top == 0 }
    }

    #[test]
    fn el_otro_pc_solo_vuelve_a_poner_lo_que_quito_el() {
        let mut off = false;
        assert!(!by_other(true, false, false, &mut off)); // lo quita quien está delante
        assert!(!by_other(false, true, true, &mut off)); // el otro no puede ponerlo
        assert!(by_other(false, true, false, &mut off));
        assert!(!by_other(true, false, true, &mut off)); // lo quita el otro
        assert!(by_other(false, true, true, &mut off)); // y lo vuelve a poner
        assert!(!off);
    }

    #[test]
    fn hasta_tres_pantallas_van_como_en_windows() {
        // La de la izquierda, un poco más alta; la de la derecha, en vertical.
        let r = desk_rects(&[mon(0, 0, 1920, 1080), mon(-1920, -169, 1920, 1080), mon(1920, -400, 1080, 1920)], 480.0, 58.0);
        assert!(r[1].right() < r[0].left() && r[0].right() < r[2].left());
        assert!(r[1].top() < r[0].top() && r[2].top() < r[1].top());
        assert!((r[2].height() - 58.0).abs() < 0.1 && r[2].width() < r[2].height());
        // Una encima de otra, y todo dentro del ancho aunque sean muy anchas.
        let r = desk_rects(&[mon(0, 0, 1920, 1080), mon(0, -1080, 1920, 1080)], 480.0, 58.0);
        assert!(r[1].bottom() < r[0].top());
        let r = desk_rects(&[mon(0, 0, 5120, 1440), mon(5120, 0, 5120, 1440), mon(-5120, 0, 5120, 1440)], 360.0, 58.0);
        assert!(r.iter().all(|r| r.left() >= 0.0 && r.right() <= 360.5));
    }

    #[test]
    fn la_frase_dice_que_pantallas_se_ven() {
        assert_eq!(share_text(&[1, 2, 3], 3), "Puede ver todas tus pantallas");
        assert_eq!(share_text(&[1, 3], 3), "Puede ver las pantallas 1 y 3");
        assert_eq!(share_text(&[2], 6), "Solo puede ver la pantalla 2");
        assert_eq!(share_text(&[1, 2, 5], 5), "Puede ver 3 de tus 5 pantallas");
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    /// Un ciclo de egui sin ventana: devuelve cuántos repintados seguidos ha pedido.
    fn passes(ask: impl Fn(&egui::Context)) -> usize {
        let ctx = egui::Context::default();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = asked.clone();
        for _ in 0..5 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        ctx.set_request_repaint_callback(move |i| {
            assert!(i.delay < Duration::from_millis(1));
            a.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        ask(&ctx);
        let mut done = 0;
        while asked.swap(0, std::sync::atomic::Ordering::Relaxed) > 0 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            done += 1;
        }
        done
    }

    /// De esto depende `wake_picture`: si egui lo cambia, aquí se ve.
    #[test]
    fn a_new_picture_paints_once() {
        assert_eq!(passes(|c| c.request_repaint()), 2);
        assert_eq!(passes(|c| c.request_repaint_after(Duration::from_nanos(1))), 1);
    }

    #[test]
    fn picture_memory_is_reused_only_when_free() {
        let mut last = Arc::default();
        let first = picture_for_egui(&mut last, [2, 1], &[1, 2, 3, 255, 4, 5, 6, 255]);
        // Mientras egui la tenga no se toca.
        let second = picture_for_egui(&mut last, [2, 1], &[9; 8]);
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(first.as_raw(), &[1, 2, 3, 255, 4, 5, 6, 255]);
        let at = Arc::as_ptr(&second);
        drop(second);
        let third = picture_for_egui(&mut last, [2, 1], &[7; 8]);
        assert_eq!((Arc::as_ptr(&third), third.as_raw()), (at, &[7u8; 8][..]));
        drop(third);
        // Otro tamaño: otra imagen.
        assert_eq!(picture_for_egui(&mut last, [1, 1], &[3; 4]).size, [1, 1]);
    }

    /// egui suelta la imagen al acabar de pintar: en la siguiente ya se puede reutilizar.
    #[test]
    fn egui_lets_go_of_the_picture() {
        let ctx = egui::Context::default();
        let (mut last, mut tex): (_, Option<egui::TextureHandle>) = (Arc::default(), None);
        let mut seen = Vec::new();
        for i in 0..4u8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {
                let img = picture_for_egui(&mut last, [2, 2], &[i; 16]);
                seen.push(Arc::as_ptr(&img));
                match &mut tex {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => tex = Some(ctx.load_texture("prueba", img, egui::TextureOptions::LINEAR)),
                }
            });
            assert!(!out.textures_delta.set.is_empty());
            out.textures_delta.clear();
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]));
    }

    /// `cargo test --bin ReflexDesk copy_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn copy_cost() {
        for (w, h) in [(1920usize, 1080usize), (2560, 1440)] {
            let px = vec![200u8; w * h * 4];
            let time = |f: &mut dyn FnMut()| {
                let mut t: Vec<f64> = (0..200).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() * 1e3 }).collect();
                t.sort_by(f64::total_cmp);
                (t[100], t[190])
            };
            let before = time(&mut || { std::hint::black_box(egui::ColorImage::from_rgba_premultiplied([w, h], &px)); });
            let mut last = Arc::default();
            let after = time(&mut || { std::hint::black_box(picture_for_egui(&mut last, [w, h], &px)); });
            println!("{w}x{h}: antes {:.2}/{:.2} ms, después {:.2}/{:.2} ms (mediana/95 %)", before.0, before.1, after.0, after.1);
        }
    }
}
