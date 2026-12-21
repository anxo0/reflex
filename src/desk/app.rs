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
use crate::identity::{Identity, format_code, parse_code};
use crate::signal::{Command, Event, SignalClient};
use crate::store::{Direction, HistoryEntry, Store};
use crate::theme::{self, Palette, Person, Weight, font};
use crate::ui::{self, Button, Icon, LineKind, Run, ToastKind, Variant};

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

/// Aviso pasajero (toast) abajo en el centro.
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
    /// «¿Quieres un código nuevo?» a la vista.
    confirm_new_code: bool,
    /// Formulario «Añadir» de tus equipos.
    adding: Option<(String, String)>,
    notices: Vec<Notice>,
    remote_tex: Option<(egui::TextureHandle, u64)>,
    presence_at: Option<Instant>,
    remote_input: RemoteInput,
    /// Mientras alguien está en este PC, la ventana es el panel flotante.
    panel: Option<SavedWindow>,
    /// Monitor que se envía (para el marco).
    sent_monitor: Option<crate::capture::Monitor>,
    /// Viendo otro PC a pantalla completa.
    fullscreen: bool,
    /// Último aviso de ventana de administrador sin cerrar (sesión).
    session_warning: Option<String>,
    /// Altos medidos en el fotograma anterior de la columna azul y de la tarjeta
    /// «Conectar a otro PC», para centrarlas en el bloque azul.
    left_h: f32,
    card_h: f32,
    /// Tamaño máximo del código y del campo de código según el ancho.
    code_max: f32,
    field_max: f32,
}

/// Captura de ratón y teclado del PC que ve a otro.
#[derive(Default)]
struct RemoteInput {
    keyboard: Option<crate::input_capture::KeyboardCapture>,
    pointer: crate::input_capture::PointerTranslator,
}

impl RemoteInput {
    /// Suelta todo lo pulsado y deja de capturar.
    fn stop(&mut self, send: Option<&dyn Fn(crate::input::InputEvent)>) {
        if let Some(k) = &self.keyboard {
            k.set_active(false);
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
        theme::install_fonts(&cc.egui_ctx);
        let identity = Arc::new(Mutex::new(Identity::load_or_create().expect("no se pudo crear la identidad de este PC")));
        let ctx = cc.egui_ctx.clone();
        let signal = SignalClient::start(identity.clone(), move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let call = Call::new(Arc::new(move || ctx.request_repaint()));
        let store = Store::load();
        let perms = Permissions { control: true, clipboard: store.settings.clipboard_default };
        // Solo en depuración: `REFLEX_DESK_VISTA=ajustes` abre en Ajustes.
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
            confirm_new_code: false,
            adding: None,
            notices: Vec::new(),
            remote_tex: None,
            presence_at: None,
            remote_input: RemoteInput::default(),
            panel: None,
            sent_monitor: None,
            fullscreen: false,
            session_warning: None,
            left_h: 0.0,
            card_h: 0.0,
            code_max: 104.0,
            field_max: 46.0,
        }
    }

    fn palette(&self, ctx: &egui::Context) -> Palette {
        use crate::store::Theme as T;
        // Solo en depuración: `REFLEX_DESK_TEMA=oscuro` fuerza el tema oscuro.
        if cfg!(debug_assertions) && std::env::var("REFLEX_DESK_TEMA").is_ok_and(|v| v == "oscuro") {
            return theme::DARK;
        }
        match self.store.settings.theme {
            T::Light => theme::LIGHT,
            T::Dark => theme::DARK,
            T::System => match ctx.system_theme() {
                Some(egui::Theme::Dark) => theme::DARK,
                _ => theme::LIGHT,
            },
        }
    }

    fn notice(&mut self, text: impl Into<String>, kind: ToastKind, icon: Icon) {
        self.notices.push(Notice { text: text.into(), kind, icon, until: Instant::now() + Duration::from_secs(7) });
    }

    /// Color de un código según «Tus equipos».
    fn person_of(&self, code: &str) -> Person {
        self.store.device(code).map(|d| theme::person(d.swatch)).unwrap_or_else(theme::stranger)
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
    Accept(Permissions),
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

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = self.palette(&ctx);
        theme::apply(&ctx, &p);
        if crate::instance::take_show_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        self.pump(&ctx);

        let mut acts: Vec<Act> = Vec::new();
        let helped_live = matches!(self.call.state, State::Live { role: Role::Helped, .. });
        let viewing = matches!(self.call.state, State::Live { role: Role::Helper, .. });
        self.set_panel_mode(&ctx, helped_live);

        if helped_live {
            self.panel_view(ui, &p, &mut acts);
            self.control_frame(&ctx);
        } else if viewing {
            self.session_view(ui, &p, &mut acts);
        } else {
            self.remote_tex = None;
            self.remote_input.stop(None);
            if self.fullscreen {
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            match self.view {
                View::Home => self.home_view(ui, &p, &mut acts),
                View::Settings => self.settings_view(ui, &p),
            }
        }
        if !helped_live {
            ui::resize_edges(ui);
        }
        self.paint_notices(ui, &p);
        self.apply(acts);
        self.record_finished();
    }
}

// ---------------------------------------------------------------------------
// Bucle: servidor, sesión, presencia.

impl DeskApp {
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
                // Alguien quiere entrar: la ventana se pone delante.
                self.view = View::Home;
                self.perms = Permissions { control: true, clipboard: self.store.settings.clipboard_default };
                if let State::Incoming { trust: Trust::KeyChanged, .. } = self.call.state {
                    self.perms = Permissions { control: false, clipboard: false };
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
            }
        }
        let was_live = matches!(self.call.state, State::Live { .. });
        let _ = self.call.poll_session();
        if !was_live {
            if let State::Live { role: Role::Helped, .. } = self.call.state {
                self.sent_monitor = crate::capture::monitors().into_iter().next();
            }
        }
        self.call.tick(&cx);
        drop(cx);
        drop(id);
        self.debug_helpers();

        if let Some(io) = &self.call.io {
            for n in io.take_notices() {
                if n.contains("administrador") {
                    self.session_warning = Some(n);
                } else {
                    self.notice(n, ToastKind::Warn, Icon::TriangleAlert);
                }
            }
        }
        // Los finales normales se cuentan con un aviso; los fallos, en la pantalla.
        if let Some(o) = &self.call.outcome {
            let text = match o {
                Outcome::Ended { by_me, seconds } => Some(if *by_me { format!("Has cortado la conexión. Ha durado {}.", duration_text(*seconds)) } else { format!("Se ha terminado la conexión. Ha durado {}.", duration_text(*seconds)) }),
                Outcome::Lost { seconds } => Some(format!("Se ha perdido la conexión. Ha durado {}.", duration_text(*seconds))),
                Outcome::Cancelled => Some("Petición cancelada.".to_string()),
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
        if !cfg!(debug_assertions) {
            return;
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
                    let perms = self.perms;
                    self.apply(vec![Act::Accept(perms)]);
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
                self.notice("Tienes un código nuevo. El anterior ya no sirve.", ToastKind::Ok, Icon::Check);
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
                Act::Accept(perms) => self.call.accept(&cx, perms),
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

/// «Monitor pequeño» (2.25): pantalla 16:10 con borde de 6, cuello y pie. `None` es
/// el equipo apagado. `screen` es el rectángulo de la pantalla con su borde.
fn small_monitor(ui: &Ui, p: &Palette, screen: Rect, person: Option<Person>, hover: bool) {
    let painter = ui.painter();
    let w = screen.width();
    painter.rect_filled(screen, CornerRadius::same(10), if hover { p.brand } else { p.bezel });
    let inner = screen.shrink(6.0);
    match person {
        Some(person) => {
            painter.rect_filled(inner, CornerRadius::same(5), person.fill);
            let bar = Rect::from_min_max(pos2(inner.left(), inner.bottom() - inner.height() * 0.13), inner.max);
            painter.rect_filled(bar, CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 }, person.bar);
        }
        None => {
            painter.rect_filled(inner, CornerRadius::same(5), p.screen_off);
        }
    }
    let neck = Rect::from_min_size(pos2(screen.center().x - w * 0.11, screen.bottom()), vec2(w * 0.22, 12.0));
    painter.rect_filled(neck, 0.0, p.bezel);
    let foot = Rect::from_min_size(pos2(screen.center().x - w * 0.23, neck.bottom()), vec2(w * 0.46, 6.0));
    painter.rect_filled(foot, CornerRadius { nw: 4, ne: 4, sw: 2, se: 2 }, p.bezel);
}

/// Tarjeta de la derecha mientras alguien quiere entrar: su monitor pequeño, su
/// nombre y su código. Devuelve el alto del contenido.
fn caller_card(ui: &mut Ui, p: &Palette, card: Rect, person: Person, name: &str, code: &str) -> f32 {
    let mw = 150.0f32.min(card.width());
    let screen = Rect::from_min_size(pos2(card.center().x - mw / 2.0, card.top()), vec2(mw, mw * 10.0 / 16.0));
    small_monitor(ui, p, screen, Some(person), false);
    ui.painter().text(screen.center() - vec2(0.0, 4.0), Align2::CENTER_CENTER, initial_of(name).to_string(), font(28.0, Weight::Bold), person.ink);
    let y = screen.bottom() + 18.0 + 14.0;
    ui.painter().text(pos2(card.center().x, y + 12.0), Align2::CENTER_CENTER, name, font(18.0, Weight::Semibold), p.ink);
    ui.painter().text(pos2(card.center().x, y + 36.0), Align2::CENTER_CENTER, format!("Código {}", format_code(code)), font(14.0, Weight::Regular), p.sub);
    y + 48.0 - card.top()
}

fn initial_of(name: &str) -> char {
    name.chars().find(|c| c.is_alphanumeric()).and_then(|c| c.to_uppercase().next()).unwrap_or('?')
}

// ---------------------------------------------------------------------------
// Inicio.

impl DeskApp {
    fn title_bar(&mut self, ui: &mut Ui, p: &Palette, top: f32) {
        let width = ui.ctx().content_rect().width();
        let bar = Rect::from_min_size(pos2(0.0, top), vec2(width, 44.0));
        ui::drag_area(ui, Rect::from_min_max(bar.min, pos2(bar.right() - 138.0 - 98.0, bar.bottom())));
        ui::logo(ui.painter(), Rect::from_min_size(pos2(16.0, top + 13.0), vec2(18.0, 18.0)));
        ui.painter().text(pos2(44.0, top + 22.0), Align2::LEFT_CENTER, "Reflex Desk", font(14.0, Weight::Semibold), p.ink);
        if self.view == View::Home {
            let r = Rect::from_min_size(pos2(width - 138.0 - 98.0, top), vec2(98.0, 44.0));
            let resp = ui.interact(r, ui.scope_id().with("ajustes"), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, p.hover);
            }
            ui::icon(ui.painter(), Icon::Sliders, Rect::from_center_size(pos2(r.left() + 14.0 + 8.0, r.center().y), vec2(16.0, 16.0)), p.sub);
            ui.painter().text(pos2(r.left() + 14.0 + 16.0 + 8.0, r.center().y), Align2::LEFT_CENTER, "Ajustes", font(13.0, Weight::Medium), p.sub);
            if resp.clicked() {
                self.view = View::Settings;
            }
        }
        if let Some(a) = ui::window_buttons(ui, p, width, top) {
            ui::apply_window_action(ui.ctx(), a);
        }
    }

    /// Inicio A: el bloque azul a todo lo ancho (tu código a la izquierda, la tarjeta
    /// «Conectar a otro PC» a la derecha) y debajo la banda con tus equipos y las
    /// últimas conexiones.
    fn home_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            let full = ui.max_rect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let origin = ui.min_rect().top();
                let width = full.width();
                self.title_bar(ui, p, origin);
                let wide = width >= 1000.0;
                let margin = if width < 640.0 { 20.0 } else if wide { 56.0 } else { 40.0 };
                // Por debajo de 1200 px el código baja de 104 a 72 (propuesta de la
                // especificación para que no se corte).
                (self.code_max, self.field_max) = if width >= 1200.0 { (104.0, 46.0) } else { (72.0, 36.0) };
                let inner_w = width - margin * 2.0;
                let block_top = origin + 44.0;
                let (pad_top, pad_bottom) = (48.0, 56.0);
                let bg = ui.painter().add(egui::Shape::Noop);
                let card_bg = ui.painter().add(egui::Shape::Noop);
                let off = self.call.is_idle() && matches!(self.call.outcome, Some(Outcome::Offline));
                let (left, card, block_bottom) = if wide {
                    // Columnas 1,3 : 1 con hueco 64, centradas en vertical.
                    let lw = (inner_w - 64.0) * 1.3 / 2.3;
                    let cw = inner_w - 64.0 - lw;
                    let h = self.left_h.max(self.card_h + 52.0).max(220.0);
                    let top = block_top + pad_top;
                    let left = Rect::from_min_size(pos2(margin, top), vec2(lw, h));
                    let card_h = self.card_h.max(120.0);
                    let card_top = top + ((h - card_h - 52.0) / 2.0).max(0.0);
                    let card = Rect::from_min_size(pos2(margin + lw + 64.0, card_top), vec2(cw, card_h + 52.0));
                    (left, card, top + h + pad_bottom)
                } else {
                    let top = block_top + 36.0;
                    let lh = self.left_h.max(180.0);
                    let left = Rect::from_min_size(pos2(margin, top), vec2(inner_w, lh));
                    let card = Rect::from_min_size(pos2(margin, top + lh + 32.0), vec2(inner_w, self.card_h.max(120.0) + 52.0));
                    (left, card, card.bottom() + 40.0)
                };
                ui.painter().set(bg, egui::Shape::rect_filled(Rect::from_min_max(pos2(0.0, block_top), pos2(width, block_bottom)), 0.0, p.brand_screen));
                ui.painter().set(card_bg, egui::Shape::rect_filled(card, CornerRadius::same(18), if off { p.screen_off } else { p.screen }));
                let card_inner = Rect::from_min_max(card.min + vec2(28.0, 28.0), card.max - vec2(28.0, 24.0));
                self.monitors(ui, p, left, card_inner, acts);
                ui.allocate_rect(Rect::from_min_max(pos2(0.0, block_top), pos2(width, block_bottom)), Sense::hover());
                self.band(ui, p, block_bottom, width, margin, wide, acts);
            });
        });
    }

    /// Contenido del bloque azul (columna `left`) y de la tarjeta (`card`) según el
    /// estado. Devuelve el texto de estado de la conexión (de la antigua línea central).
    fn monitors(&mut self, ui: &mut Ui, p: &Palette, left: Rect, card: Rect, acts: &mut Vec<Act>) -> (LineKind, &'static str) {
        let my_code = self.identity.lock().unwrap().code.clone();
        let code_max = self.code_max;
        let offline = matches!(self.link, Link::Offline { .. });
        let mut line = (LineKind::Normal, "Directo y cifrado");

        // --- Petición entrante o conectando como ayudado: ocupan los dos monitores.
        match &self.call.state {
            State::Incoming { remote, trust, .. } => {
                let remote = remote.clone();
                let trust = *trust;
                let secs = self.call.seconds_left().unwrap_or(0);
                let name = self.name_of(&remote.code, &remote.name);
                let mut perms = self.perms;
                self.left_h = centered(ui, left, "peticion", |ui| {
                    let w = ui.available_width();
                    ui.label(ui::job(&[Run("Se rechaza sola en ", font(15.0, Weight::Regular), p.ice), Run(&format!("{secs} s"), font(15.0, Weight::Semibold), p.on_brand)], w));
                    gap(ui, 6.0);
                    // El título en una línea: con nombres largos baja de tamaño.
                    let title = format!("{name} quiere entrar");
                    let size = fit_size(ui, &title, Weight::Bold, if w < 440.0 { 36.0 } else { 46.0 }, w);
                    ui.label(ui::job(&[Run(&title, font(size, Weight::Bold), p.on_brand)], w));
                    gap(ui, 10.0);
                    let (ic, color, msg) = match trust {
                        Trust::Known => (Icon::ShieldCheck, p.switch_on, "Equipo guardado, clave comprobada"),
                        Trust::Unknown => (Icon::UserPlus, p.warn_on_brand, "Es la primera vez: no está en tus equipos"),
                        Trust::KeyChanged => (Icon::ShieldAlert, p.danger_on_brand, "Su clave ha cambiado. Si no esperabas la llamada, recházala."),
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 22.0), Sense::hover());
                        ui::icon(ui.painter(), ic, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), color);
                        let (tc, tw) = if trust == Trust::KeyChanged { (p.on_brand, Weight::Medium) } else { (p.on_brand_soft, Weight::Regular) };
                        ui.label(ui::job(&[Run(msg, font(15.0, tw), tc)], w - 26.0));
                    });
                    gap(ui, 14.0);
                    ui::switch_row(ui, p, &mut perms.control, "Puede usar tu ratón y teclado", true, w);
                    gap(ui, 4.0);
                    ui::switch_row(ui, p, &mut perms.clipboard, "Puede usar tu portapapeles", true, w);
                    gap(ui, 16.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if trust == Trust::KeyChanged {
                            if Button::new("Rechazar", Variant::OnBrand).show(ui, p).clicked() {
                                acts.push(Act::Reject);
                            }
                            if Button::new("Dejarle entrar igualmente", Variant::Ghost).show(ui, p).clicked() {
                                acts.push(Act::Accept(perms));
                            }
                        } else {
                            if Button::new("Dejarle entrar", Variant::OnBrand).show(ui, p).clicked() {
                                acts.push(Act::Accept(perms));
                            }
                            if Button::new("Rechazar", Variant::Ghost).show(ui, p).clicked() {
                                acts.push(Act::Reject);
                            }
                        }
                    });
                });
                self.perms = perms;
                // Pantalla derecha: el escritorio de quien llama.
                let person = if trust == Trust::Unknown { theme::stranger() } else { self.person_of(&remote.code) };
                self.card_h = caller_card(ui, p, card, person, &name, &remote.code);
                return (LineKind::Calling, "Llamando");
            }
            State::Connecting { remote, role: Role::Helped, .. } => {
                let name = self.name_of(&remote.code, &remote.name);
                self.left_h = centered(ui, left, "conectando-ayudado", |ui| {
                    status(ui, None, "Conectando los dos PC", p.ice);
                    gap(ui, 6.0);
                    text(ui, &format!("{name} va a entrar"), 36.0, Weight::Bold, p.on_brand);
                    gap(ui, 12.0);
                    text(ui, "En unos segundos verás el aviso de que está dentro. Puedes cortar cuando quieras.", 15.0, Weight::Regular, p.on_brand_soft);
                    gap(ui, 22.0);
                    if Button::new("Cortar", Variant::Ghost).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                });
                let person = self.person_of(&remote.code);
                self.card_h = caller_card(ui, p, card, person, &name, &remote.code);
                return (LineKind::Calling, "Conectando");
            }
            _ => {}
        }

        // --- Pantalla izquierda: este PC.
        if offline {
            line = (LineKind::Broken, "Sin conexión");
            let retry = match self.link {
                Link::Offline { retry_at } => retry_at.saturating_duration_since(Instant::now()).as_secs(),
                _ => 0,
            };
            self.left_h = centered(ui, left, "sin-servidor", |ui| {
                let w = ui.available_width();
                status(ui, Some(Icon::WifiOff), "Sin conexión con el servidor", p.danger_on_brand);
                gap(ui, 6.0);
                let size = fit_size(ui, "000 000 000", Weight::Bold, code_max, w);
                text(ui, &format_code(&my_code), size, Weight::Bold, p.on_brand.gamma_multiply(0.3));
                gap(ui, 12.0);
                text(ui, "Tu código no funciona hasta que vuelva la conexión. Comprueba el wifi o el cable: lo intentamos de nuevo solos.", 15.0, Weight::Regular, p.on_brand_soft);
                if retry > 0 {
                    gap(ui, 22.0);
                    status(ui, None, &format!("Otro intento en {retry} s"), p.ice);
                }
            });
        } else if self.confirm_new_code {
            self.left_h = centered(ui, left, "codigo-nuevo", |ui| {
                text(ui, "Cambiar tu código", 16.0, Weight::Regular, p.ice);
                gap(ui, 6.0);
                text(ui, "¿Quieres un código nuevo?", 36.0, Weight::Bold, p.on_brand);
                gap(ui, 12.0);
                text(ui, &format!("El {} dejará de servir. Quien te tenga guardado en sus equipos tendrá que pedirte el nuevo.", format_code(&my_code)), 15.0, Weight::Regular, p.on_brand_soft);
                gap(ui, 22.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if Button::new("Cambiar el código", Variant::OnBrand).show(ui, p).clicked() {
                        acts.push(Act::NewCode);
                    }
                    if Button::new("Dejarlo como está", Variant::Ghost).show(ui, p).clicked() {
                        self.confirm_new_code = false;
                    }
                });
            });
        } else {
            let connecting = self.link == Link::Connecting;
            let never = self.store.settings.accept == crate::store::AcceptMode::Never;
            let mut copied = false;
            self.left_h = centered(ui, left, "tu-codigo", |ui| {
                let w = ui.available_width();
                text(ui, "Tu código", 16.0, Weight::Regular, p.ice);
                gap(ui, 6.0);
                let size = fit_size(ui, "000 000 000", Weight::Bold, code_max, w);
                text(ui, &format_code(&my_code), size, Weight::Bold, if connecting { p.on_brand.gamma_multiply(0.5) } else { p.on_brand });
                gap(ui, 12.0);
                let note = if never { "Ahora no aceptas conexiones. Puedes cambiarlo en Ajustes." } else { "Díctaselo a quien vaya a conectarse a tu PC. Nadie entra sin que lo aceptes." };
                text(ui, note, 15.0, Weight::Regular, p.on_brand_soft);
                gap(ui, 22.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if Button::new("Copiar el código", Variant::OnBrand).show(ui, p).clicked() {
                        ui.ctx().copy_text(format_code(&my_code));
                        copied = true;
                    }
                    if Button::new("Código nuevo", Variant::Ghost).show(ui, p).clicked() {
                        self.confirm_new_code = true;
                    }
                    if connecting {
                        status(ui, None, "Conectando", p.ice);
                    }
                });
            });
            if copied {
                self.notice("Código copiado.", ToastKind::Ok, Icon::Check);
            }
        }

        // --- Pantalla derecha: el otro PC.
        match &self.call.state {
            State::Calling { to, .. } => {
                let to = to.clone();
                let name = self.name_of(&to, "");
                line = (LineKind::Calling, "Llamando");
                let secs = self.call.seconds_left().unwrap_or(0);
                self.card_h = centered(ui, card, "llamando", |ui| {
                    status(ui, None, &format!("Esperando respuesta, quedan {secs} s"), p.ink);
                    gap(ui, 6.0);
                    { let t = format!("Llamando a {name}"); let w = ui.available_width(); let size = fit_size(ui, &t, Weight::Bold, 36.0, w).max(26.0); text(ui, &t, size, Weight::Bold, p.ink); }
                    gap(ui, 12.0);
                    text(ui, "Le aparece tu petición en su Reflex Desk. Si no contesta en 30 segundos, se cancela sola.", 15.0, Weight::Regular, p.sub);
                    gap(ui, 22.0);
                    if Button::new("Cancelar", Variant::Quiet).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                });
            }
            State::Connecting { remote, role: Role::Helper, .. } => {
                let name = self.name_of(&remote.code, &remote.name);
                line = (LineKind::Calling, "Conectando");
                self.card_h = centered(ui, card, "conectando", |ui| {
                    status(ui, None, "Ha aceptado", p.live);
                    gap(ui, 6.0);
                    { let t = format!("Conectando con {name}"); let w = ui.available_width(); let size = fit_size(ui, &t, Weight::Bold, 36.0, w).max(26.0); text(ui, &t, size, Weight::Bold, p.ink); }
                    gap(ui, 12.0);
                    text(ui, "Buscando el camino directo entre los dos PC. Tarda unos segundos.", 15.0, Weight::Regular, p.sub);
                    gap(ui, 22.0);
                    if Button::new("Cancelar", Variant::Quiet).show(ui, p).clicked() {
                        acts.push(Act::HangUp);
                    }
                });
            }
            _ => {
                if let Some(o) = self.call.outcome.clone() {
                    line = self.outcome_screen(ui, p, card, &o, acts);
                } else {
                    self.connect_screen(ui, p, card, offline, acts);
                }
            }
        }
        line
    }

    fn connect_screen(&mut self, ui: &mut Ui, p: &Palette, card: Rect, offline: bool, acts: &mut Vec<Act>) {
        let mut input = std::mem::take(&mut self.code_input);
        let field_max = self.field_max;
        let ready = self.link == Link::Ready;
        self.card_h = centered(ui, card, "conectar", |ui| {
            let w = ui.available_width();
            text(ui, "Conectar a otro PC", 16.0, Weight::Regular, p.sub);
            gap(ui, 10.0);
            let size = fit_size(ui, "000 000 000", Weight::Bold, field_max, w - 40.0);
            let resp = ui::field(ui, p, &mut input, vec2(w, 80.0), font(size, Weight::Bold), "000 000 000", !offline, false, 14.0);
            if resp.changed() {
                // Solo cifras, agrupadas de tres en tres, como mucho nueve.
                let digits: String = input.chars().filter(|c| c.is_ascii_digit()).take(9).collect();
                input = digits.as_bytes().chunks(3).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ");
            }
            let target = parse_code(&input);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            gap(ui, 22.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let go = Button::new("Conectar", Variant::Primary).enabled(target.is_some() && ready).show(ui, p);
                if (go.clicked() || enter) && ready {
                    if let Some(t) = &target {
                        acts.push(Act::Call(t.clone()));
                    }
                }
                let help = if offline { "Para llamar hace falta conexión." } else { "La otra persona lo ve en su Reflex Desk." };
                ui.label(ui::job(&[Run(help, font(14.0, Weight::Regular), p.sub)], (w - 140.0).max(120.0)));
            });
        });
        self.code_input = input;
    }

    fn outcome_screen(&mut self, ui: &mut Ui, p: &Palette, card: Rect, o: &Outcome, acts: &mut Vec<Act>) -> (LineKind, &'static str) {
        let code = self.last_called.clone().unwrap_or_default();
        let name = self.name_of(&code, "");
        let off = matches!(o, Outcome::Offline);
        let (line, label, ic, state_color, state, title, note): (LineKind, &'static str, Icon, Color32, String, String, String) = match o {
            Outcome::Rejected => (LineKind::Failed, "Rechazada", Icon::CircleX, p.danger, "No ha aceptado la conexión".into(), format!("{name} ha dicho que no"), "Lo ha rechazado desde su PC. Habla con esa persona antes de volver a intentarlo.".into()),
            Outcome::NoAnswer => (LineKind::Broken, "Sin respuesta", Icon::Clock, p.warn, "Pasaron 30 segundos".into(), format!("{name} no ha contestado"), "Puede que no esté delante del PC. La petición se ha cancelado sola.".into()),
            Outcome::Offline => (LineKind::Broken, "No disponible", Icon::Info, p.on_screen_off, String::new(), "Este PC está apagado".into(), "O no tiene Reflex Desk abierto. Solo se puede entrar si la app está abierta y alguien acepta delante.".into()),
            Outcome::Busy => (LineKind::Broken, "Ocupado", Icon::Clock, p.warn, "Ya está en otra conexión".into(), format!("{name} está ocupado"), "Ese PC tiene ahora otra conexión. Prueba cuando termine.".into()),
            Outcome::KeyChanged { .. } => (LineKind::Failed, "Sin entrar", Icon::ShieldAlert, p.danger, "Su identidad ha cambiado".into(), "No es el PC de siempre".into(), "Contesta con otra clave. Puede que haya reinstalado Reflex Desk o que alguien se haya quedado con su código. Confírmalo con esa persona antes de entrar.".into()),
            Outcome::Tampered => (LineKind::Failed, "Cortada", Icon::ShieldAlert, p.danger, "La identidad no cuadra".into(), "Se ha cortado por seguridad".into(), "Lo que ha llegado no coincide con la clave de ese PC. Vuelve a intentarlo; si se repite, no entres.".into()),
            Outcome::NoRoute => (LineKind::Broken, "Sin camino", Icon::WifiOff, p.warn, "No hay camino directo".into(), "No se ha podido conectar".into(), "Alguna de las dos redes no deja la conexión directa entre PC. Prueba desde otra red o con los dos PC en la misma.".into()),
            Outcome::RateLimited | Outcome::Blocked => (LineKind::Broken, "En pausa", Icon::Clock, p.warn, "Demasiados intentos".into(), "Espera un poco".into(), outcome_text(o)),
            _ => (LineKind::Failed, "Error", Icon::TriangleAlert, p.danger, "Algo ha fallado".into(), "No se ha podido conectar".into(), outcome_text(o)),
        };
        let retry = !matches!(o, Outcome::Offline | Outcome::KeyChanged { .. } | Outcome::RateLimited | Outcome::Blocked);
        let key_changed = if let Outcome::KeyChanged { code, pubkey } = o { Some((code.clone(), pubkey.clone())) } else { None };
        self.card_h = centered(ui, card, "resultado", |ui| {
            if off {
                text(ui, &name, 16.0, Weight::Regular, p.on_screen_off);
            } else {
                status(ui, Some(ic), &state, state_color);
            }
            gap(ui, 6.0);
            let size = fit_size(ui, &title, Weight::Bold, 36.0, ui.available_width()).max(26.0);
            text(ui, &title, size, Weight::Bold, if off { p.on_screen_off_strong } else { p.ink });
            gap(ui, 12.0);
            text(ui, &note, 15.0, Weight::Regular, if off { p.on_screen_off } else { p.sub });
            gap(ui, 22.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if let Some((c, k)) = &key_changed {
                    if Button::new("Es el mismo PC: entrar", Variant::Primary).show(ui, p).clicked() {
                        acts.push(Act::TrustAgain(c.clone(), k.clone()));
                    }
                } else if retry && !code.is_empty() && Button::new("Volver a llamar", Variant::Primary).show(ui, p).clicked() {
                    acts.push(Act::Call(code.clone()));
                }
                if Button::new("Cerrar", if off { Variant::Ghost } else { Variant::Quiet }).show(ui, p).clicked() {
                    acts.push(Act::DismissOutcome);
                }
            });
        });
        (line, label)
    }

    /// Banda inferior: tus equipos (monitores pequeños) y últimas conexiones.
    fn band(&mut self, ui: &mut Ui, p: &Palette, top: f32, width: f32, margin: f32, wide: bool, acts: &mut Vec<Act>) {
        let inner_w = width - margin * 2.0;
        let (lw, rw) = if wide { let lw = (inner_w - 56.0) * 1.4 / 2.4; (lw, inner_w - 56.0 - lw) } else { (inner_w, inner_w) };
        let bg = ui.painter().add(egui::Shape::Noop);
        let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(margin, top + 40.0), vec2(lw, 10_000.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        child.spacing_mut().item_spacing = vec2(8.0, 0.0);
        self.devices_column(&mut child, p, lw, acts);
        let left_bottom = child.min_rect().bottom();
        let right = if wide { Rect::from_min_size(pos2(margin + lw + 56.0, top + 40.0), vec2(rw, 10_000.0)) } else { Rect::from_min_size(pos2(margin, left_bottom + 40.0), vec2(rw, 10_000.0)) };
        let mut child = ui.new_child(UiBuilder::new().max_rect(right).layout(egui::Layout::top_down(egui::Align::Min)));
        child.spacing_mut().item_spacing = vec2(8.0, 0.0);
        self.history_column(&mut child, p, rw);
        let bottom = child.min_rect().bottom().max(left_bottom) + 40.0;
        // La banda llega hasta abajo de la ventana aunque haya poco contenido.
        let band_bottom = bottom.max(ui.clip_rect().bottom());
        ui.painter().set(bg, egui::Shape::rect_filled(Rect::from_min_max(pos2(0.0, top), pos2(width, band_bottom)), 0.0, p.band));
        ui.allocate_rect(Rect::from_min_max(pos2(0.0, top), pos2(width, bottom)), Sense::hover());
    }

    fn devices_column(&mut self, ui: &mut Ui, p: &Palette, w: f32, acts: &mut Vec<Act>) {
        let on = self.store.devices.iter().filter(|d| self.store.online.contains(&d.code)).count();
        let total = self.store.devices.len();
        let ready = self.link == Link::Ready;
        let mut open_add = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(ui::job(&[Run("Tus equipos", font(20.0, Weight::Semibold), p.ink)], f32::INFINITY));
            if total > 0 {
                let s = if ready { format!("{on} encendidos de {total}") } else { format!("{total} guardados") };
                ui.label(ui::job(&[Run(&s, font(14.0, Weight::Regular), p.sub)], f32::INFINITY));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.adding.is_none() && ui::link(ui, p, "Añadir", None).clicked() {
                    open_add = true;
                }
            });
        });
        if open_add {
            self.adding = Some((String::new(), String::new()));
        }
        gap(ui, 12.0);
        if let Some((code, name)) = &mut self.adding {
            let mut save = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui::field(ui, p, code, vec2(150.0, 44.0), font(15.0, Weight::Medium), "Código", true, false, 12.0);
                ui::field(ui, p, name, vec2((w - 150.0 - 24.0 - 200.0).max(120.0), 44.0), font(15.0, Weight::Medium), "Nombre (Mamá, Trabajo...)", true, false, 12.0);
                let valid = parse_code(code).is_some() && !name.trim().is_empty();
                save = Button::new("Guardar", Variant::Primary).enabled(valid).show(ui, p).clicked();
                cancel = Button::new("Cancelar", Variant::Quiet).show(ui, p).clicked();
            });
            gap(ui, 12.0);
            if save {
                if let Some(c) = parse_code(code) {
                    let n: String = name.trim().chars().take(40).collect();
                    self.store.add_device(&c, &n);
                    self.presence_at = None;
                }
                self.adding = None;
            } else if cancel {
                self.adding = None;
            }
        }
        if total == 0 && self.adding.is_none() {
            text(ui, "Aún no hay ninguno. Los PC en los que entras se guardan aquí solos, y también puedes añadirlos con su código.", 15.0, Weight::Regular, p.sub);
            return;
        }
        let mut remove = None;
        // Rejilla de 4 columnas con hueco 28: un «Monitor pequeño» por equipo.
        let cols = 4usize;
        let cell = (w - 28.0 * (cols as f32 - 1.0)) / cols as f32;
        let screen_h = cell * 10.0 / 16.0;
        let item_h = screen_h + 12.0 + 6.0 + 10.0 + 24.0 + 22.0;
        let devices = self.store.devices.clone();
        let start = ui.cursor().min;
        for (i, d) in devices.iter().enumerate() {
            let (col, row) = (i % cols, i / cols);
            let origin = pos2(start.x + col as f32 * (cell + 28.0), start.y + row as f32 * (item_h + 28.0));
            let rect = Rect::from_min_size(origin, vec2(cell, item_h));
            let resp = ui.interact(rect, ui.scope_id().with(("equipo", &d.code)), Sense::click());
            let online = self.store.online.contains(&d.code);
            let asleep = ready && !online;
            let person = theme::person(d.swatch);
            let screen = Rect::from_min_size(origin, vec2(cell, screen_h));
            small_monitor(ui, p, screen, if asleep { None } else { Some(person) }, resp.hovered());
            ui::focus_ring(ui, p, &resp, screen, 10.0);
            let name_y = screen.bottom() + 12.0 + 6.0 + 10.0;
            let name_size = fit_size(ui, &d.name, Weight::Semibold, 16.0, cell).max(12.0);
            ui.painter().text(pos2(screen.center().x, name_y + 12.0), Align2::CENTER_CENTER, &d.name, font(name_size, Weight::Semibold), if asleep { p.sub } else { p.ink });
            if ready {
                let s = if online { "Encendido".to_string() } else { "Apagado".to_string() };
                let tw = ui::text_size(ui, &s, &font(14.0, Weight::Regular)).x;
                let cy = name_y + 24.0 + 11.0;
                let x0 = screen.center().x - (tw + 13.0) / 2.0;
                ui.painter().circle_filled(pos2(x0 + 3.5, cy), 3.5, if online { p.live } else { p.off });
                ui.painter().text(pos2(x0 + 13.0, cy), Align2::LEFT_CENTER, &s, font(14.0, Weight::Regular), p.sub);
            }
            // Quitar: icono en la esquina de la pantalla al pasar por encima.
            let del = Rect::from_min_size(pos2(screen.right() - 6.0 - 30.0, screen.top() + 6.0 + 2.0), vec2(28.0, 28.0));
            let del_resp = ui.interact(del, ui.scope_id().with(("borrar", &d.code)), Sense::click());
            if resp.hovered() || del_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                ui.painter().rect_filled(del, CornerRadius::same(8), p.bg.gamma_multiply(if del_resp.hovered() { 1.0 } else { 0.85 }));
                ui::icon(ui.painter(), Icon::Trash, Rect::from_center_size(del.center(), vec2(15.0, 15.0)), p.ink);
            }
            if del_resp.clicked() {
                remove = Some(d.code.clone());
            } else if resp.clicked() && self.call.is_idle() && ready {
                acts.push(Act::Call(d.code.clone()));
            }
        }
        let rows = devices.len().div_ceil(cols);
        ui.allocate_exact_size(vec2(w, rows as f32 * item_h + (rows.saturating_sub(1)) as f32 * 28.0), Sense::hover());
        if let Some(c) = remove {
            self.store.remove_device(&c);
            self.notice("Equipo quitado de tus equipos.", ToastKind::Normal, Icon::Info);
        }
    }

    fn history_column(&mut self, ui: &mut Ui, p: &Palette, w: f32) {
        ui.label(ui::job(&[Run("Últimas conexiones", font(20.0, Weight::Semibold), p.ink)], f32::INFINITY));
        gap(ui, 12.0);
        if self.store.history.is_empty() {
            text(ui, "Aún no hay ninguna. Aquí verás quién ha entrado en este PC y en qué PC has entrado tú.", 15.0, Weight::Regular, p.sub);
            return;
        }
        for h in self.store.history.iter().rev().take(6) {
            let top = ui.cursor().min;
            let rect = Rect::from_min_size(top, vec2(w, 60.0));
            let person = self.person_of(&h.code);
            ui.painter().rect_filled(Rect::from_center_size(pos2(rect.left() + 5.0, rect.top() + 21.0), vec2(10.0, 10.0)), CornerRadius::same(3), person.fill);
            let who = self.name_of(&h.code, &h.name);
            let runs: Vec<Run> = match h.direction {
                Direction::Outgoing => vec![Run("Tú", font(15.0, Weight::Semibold), p.ink), Run(" entraste en ", font(15.0, Weight::Regular), p.sub), Run(&who, font(15.0, Weight::Semibold), p.ink)],
                Direction::Incoming => vec![Run(&who, font(15.0, Weight::Semibold), p.ink), Run(" entró en ", font(15.0, Weight::Regular), p.sub), Run("este PC", font(15.0, Weight::Semibold), p.ink)],
            };
            // El texto puede saltar de línea en ventanas estrechas: la fila crece.
            let size = ui::paint_runs(ui, pos2(rect.left() + 24.0, rect.top() + 10.0), &runs, w - 24.0 - 100.0);
            let date_y = rect.top() + 10.0 + size.y + 1.0;
            ui.painter().text(pos2(rect.left() + 24.0, date_y), Align2::LEFT_TOP, when_text(h.started), font(13.0, Weight::Regular), p.sub);
            ui.painter().text(pos2(rect.right(), rect.top() + 21.0), Align2::RIGHT_CENTER, duration_text(h.seconds), font(15.0, Weight::Regular), p.ink);
            let row_h = (date_y + 18.0 + 10.0 - rect.top()).max(60.0);
            ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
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
            if let Some(f) = &shown.frame {
                if self.remote_tex.as_ref().map(|(_, s)| *s) != Some(shown.seq) {
                    let img = egui::ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.pixels);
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
        let person = self.person_of(&remote.code);
        let remote_perms = self.call.io.as_ref().and_then(|io| io.remote_perms());
        let control = remote_perms.is_some_and(|r| r.control);
        let mut ctrl_alt_del = false;
        let mut cut = false;
        let mut toggle_full = false;
        let full = self.fullscreen;

        if !full {
            egui::Panel::top("barra-sesion").exact_size(60.0).frame(egui::Frame::new().fill(p.band)).show(ui, |ui| {
                let r = ui.max_rect();
                // Pareja: este PC, tiempo, el otro PC.
                let cy = r.center().y;
                let mut x = r.left() + 16.0;
                ui::small_screen(ui, p, Rect::from_min_size(pos2(x, cy - 11.0), vec2(32.0, 22.0)), p.brand_screen);
                x += 42.0;
                let f = font(14.0, Weight::Semibold);
                ui.painter().text(pos2(x, cy), Align2::LEFT_CENTER, "Este PC", f.clone(), p.ink);
                x += ui::text_size(ui, "Este PC", &f).x + 10.0;
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, cy - 1.5), vec2(22.0, 3.0)), CornerRadius::same(2), p.ice);
                x += 30.0;
                let t = since.elapsed().as_secs();
                let time = format!("{}:{:02}", t / 60, t % 60);
                let tf = font(13.0, Weight::Medium);
                ui.painter().text(pos2(x, cy), Align2::LEFT_CENTER, &time, tf.clone(), p.live);
                x += ui::text_size(ui, &time, &tf).x + 8.0;
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, cy - 1.5), vec2(22.0, 3.0)), CornerRadius::same(2), p.ice);
                x += 32.0;
                ui::small_screen(ui, p, Rect::from_min_size(pos2(x, cy - 11.0), vec2(32.0, 22.0)), person.fill);
                x += 42.0;
                ui.painter().text(pos2(x, cy), Align2::LEFT_CENTER, &name, f.clone(), p.ink);
                x += ui::text_size(ui, &name, &f).x + 16.0;

                // Controles a la derecha.
                let mut right = r.right() - 138.0 - 16.0;
                let cut_b = Button::new("Cortar", Variant::Danger).icon(Icon::Unplug).height(40.0);
                right -= cut_b.size(ui).x;
                if cut_b.show_at(ui, p, pos2(right, cy - 20.0)).clicked() {
                    cut = true;
                }
                right -= 8.0 + 40.0;
                let fr = Rect::from_min_size(pos2(right, cy - 20.0), vec2(40.0, 40.0));
                let fresp = ui.interact(fr, ui.scope_id().with("completa"), Sense::click());
                ui::paint_icon_button(ui, p, Icon::Maximize, fr, &fresp, 18.0, p.ink, 10.0);
                if fresp.clicked() {
                    toggle_full = true;
                }
                let cad = Button::new("Ctrl+Alt+Supr", Variant::Quiet).height(40.0).enabled(control);
                right -= 8.0 + cad.size(ui).x;
                if cad.show_at(ui, p, pos2(right, cy - 20.0)).clicked() {
                    ctrl_alt_del = true;
                }
                ui::drag_area(ui, Rect::from_min_max(pos2(x, r.top()), pos2(right - 8.0, r.bottom())));
                if let Some(a) = ui::window_buttons(ui, p, r.right(), r.top() + 8.0) {
                    ui::apply_window_action(ui.ctx(), a);
                }
            });
        }

        let mut image_rect = None;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(Color32::from_rgb(0x05, 0x06, 0x0C))).show(ui, |ui| {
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
                    ui::spinner(ui, area.center() - vec2(0.0, 16.0), 24.0, Color32::from_rgb(0xA9, 0xBF, 0xFF));
                    ui.painter().text(area.center() + vec2(0.0, 12.0), Align2::CENTER_TOP, format!("Esperando la imagen de {name}"), font(15.0, Weight::Medium), Color32::from_rgb(0xD5, 0xDA, 0xE8));
                }
            }
            // Avisos sobre la imagen.
            if let Some(w) = self.session_warning.clone() {
                if ui::toast(ui, p, area.center().x, area.top() + 20.0, ToastKind::Warn, Icon::TriangleAlert, &w, Some("Entendido")) {
                    self.session_warning = None;
                }
            }
            if remote_perms.is_some() && !control {
                let msg = format!("Solo puedes ver. {name} no te ha dejado usar su ratón y su teclado.");
                ui::toast(ui, p, area.center().x, area.bottom() - 72.0 - 45.0, ToastKind::Normal, Icon::Eye, &msg, None);
            }
            if full {
                // En pantalla completa: arriba, al acercar el ratón, salir y cortar.
                let hover = ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| h.y < area.top() + 60.0);
                if hover {
                    let r = Rect::from_center_size(pos2(area.center().x, area.top() + 26.0), vec2(260.0, 40.0));
                    ui::card(ui, p, r, 20.0);
                    let exit = Rect::from_min_size(r.min + vec2(6.0, 4.0), vec2(32.0, 32.0));
                    let eresp = ui.interact(exit, ui.scope_id().with("salir-completa"), Sense::click());
                    ui::paint_icon_button(ui, p, Icon::Minimize, exit, &eresp, 16.0, p.ink, 8.0);
                    if eresp.clicked() {
                        toggle_full = true;
                    }
                    ui.painter().text(pos2(exit.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &name, font(13.0, Weight::Semibold), p.ink);
                    let cut_r = Button::new("Cortar", Variant::Danger).icon(Icon::Unplug).height(32.0);
                    let cw = cut_r.size(ui).x;
                    if cut_r.show_at(ui, p, pos2(r.right() - 4.0 - cw, r.top() + 4.0)).clicked() {
                        cut = true;
                    }
                }
            }
        });
        drive_remote_input(&mut self.remote_input, &self.call, &ctx, image_rect, ctrl_alt_del);
        if toggle_full {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if cut {
            acts.push(Act::HangUp);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// Manda ratón y teclado al otro PC si nos deja controlarlo. El teclado solo se
/// captura con la ventana enfocada y el puntero sobre la imagen.
fn drive_remote_input(input: &mut RemoteInput, call: &Call, ctx: &egui::Context, image: Option<Rect>, ctrl_alt_del: bool) {
    let Some(sink) = call.input_sink() else { return };
    let send = move |ev: crate::input::InputEvent| sink(ev.channel(), ev.encode());
    let control = call.io.as_ref().and_then(|io| io.remote_perms()).is_some_and(|p| p.control);
    let Some(image) = image.filter(|_| control) else {
        if input.keyboard.is_some() {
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
    let (focused, hover) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.pointer.hover_pos()));
    let over = hover.is_some_and(|p| image.contains(p));
    if let Some(k) = &input.keyboard {
        k.set_active(focused && over);
    }
    let events = ctx.input(|i| input.pointer.translate_events(&i.events, i.pointer.hover_pos(), image));
    for ev in events {
        send(ev);
    }
    if !focused {
        for ev in input.pointer.release() {
            send(ev);
        }
    }
    if ctrl_alt_del {
        send(crate::input::InputEvent::CtrlAltDel);
    }
}

// ---------------------------------------------------------------------------
// Tu PC en una conexión: panel flotante y marco.

const PANEL_SIZE: egui::Vec2 = egui::Vec2::new(372.0, 296.0);

impl DeskApp {
    /// Pasa la ventana a panel flotante (siempre encima, abajo a la derecha) mientras
    /// alguien está en este PC, y la devuelve a su sitio al terminar.
    fn set_panel_mode(&mut self, ctx: &egui::Context, on: bool) {
        use egui::ViewportCommand as C;
        match (on, self.panel.is_some()) {
            (true, false) => {
                let info = ctx.input(|i| i.viewport().clone());
                let size = info.inner_rect.map(|r| r.size()).unwrap_or(vec2(1280.0, 860.0));
                self.panel = Some(SavedWindow { size, pos: info.outer_rect.map(|r| r.min), maximized: info.maximized.unwrap_or(false) });
                let monitor = info.monitor_size.unwrap_or(vec2(1920.0, 1080.0));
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
                ctx.send_viewport_cmd(C::WindowLevel(egui::WindowLevel::Normal));
                ctx.send_viewport_cmd(C::MinInnerSize(vec2(480.0, 600.0)));
                ctx.send_viewport_cmd(C::InnerSize(saved.size));
                if let Some(pos) = saved.pos {
                    ctx.send_viewport_cmd(C::OuterPosition(pos));
                }
                if saved.maximized {
                    ctx.send_viewport_cmd(C::Maximized(true));
                }
                ctx.send_viewport_cmd(C::Focus);
                self.sent_monitor = None;
            }
            _ => {}
        }
    }

    fn panel_view(&mut self, ui: &mut Ui, p: &Palette, acts: &mut Vec<Act>) {
        let State::Live { remote, since, .. } = &self.call.state else { return };
        let remote = remote.clone();
        let since = *since;
        let name = self.name_of(&remote.code, &remote.name);
        let person = self.person_of(&remote.code);
        let mut perms = self.call.perms;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.band)).show(ui, |ui| {
            let r = ui.max_rect();
            ui::drag_area(ui, Rect::from_min_size(r.min, vec2(r.width() - 56.0, 48.0)));
            let x = r.left() + 20.0;
            let w = r.width() - 40.0;
            // Cabecera.
            ui::logo(ui.painter(), Rect::from_min_size(pos2(x, r.top() + 17.0), vec2(18.0, 18.0)));
            ui.painter().text(pos2(x + 26.0, r.top() + 26.0), Align2::LEFT_CENTER, "Reflex Desk", font(13.0, Weight::Semibold), p.ink);
            let small = Rect::from_min_size(pos2(r.right() - 20.0 - 32.0, r.top() + 10.0), vec2(32.0, 32.0));
            let sresp = ui.interact(small, ui.scope_id().with("encoger"), Sense::click());
            ui::paint_icon_button(ui, p, Icon::Shrink, small, &sresp, 16.0, p.sub, 8.0);
            if sresp.clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            // Quién.
            let who_top = r.top() + 56.0;
            let scr = Rect::from_min_size(pos2(x, who_top), vec2(64.0, 42.0));
            ui.painter().rect_filled(scr, CornerRadius::same(7), p.bezel);
            ui.painter().rect_filled(scr.shrink(3.0), CornerRadius::same(4), person.fill);
            ui.painter().text(scr.center(), Align2::CENTER_CENTER, initial_of(&name).to_string(), font(20.0, Weight::Bold), person.ink);
            let title = if perms.control { format!("{name} está controlando tu PC") } else { format!("{name} está viendo tu pantalla") };
            let size = ui::paint_runs(ui, pos2(scr.right() + 14.0, who_top - 2.0), &[Run(&title, font(16.0, Weight::Semibold), p.ink)], w - 78.0);
            let elapsed = since.elapsed().as_secs();
            let started = chrono::Local::now() - chrono::Duration::seconds(elapsed as i64);
            let ago = if elapsed < 60 { "hace un momento".to_string() } else { format!("hace {}", duration_text(elapsed)) };
            ui.painter().text(pos2(scr.right() + 14.0, who_top + size.y + 2.0), Align2::LEFT_TOP, format!("Desde las {}, {ago}", started.format("%H:%M")), font(14.0, Weight::Regular), p.sub);
            // Interruptores.
            let sw_top = who_top + 42.0f32.max(size.y + 22.0) + 14.0;
            let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, sw_top), vec2(w, 100.0))).layout(egui::Layout::top_down(egui::Align::Min)));
            child.spacing_mut().item_spacing.y = 4.0;
            ui::switch_row(&mut child, p, &mut perms.control, "Puede usar tu ratón y teclado", false, w);
            ui::switch_row(&mut child, p, &mut perms.clipboard, "Puede usar tu portapapeles", false, w);
            // Cortar.
            let cut = Button::new("Cortar", Variant::Danger).icon(Icon::Unplug).wide(w);
            if cut.show_at(ui, p, pos2(x, r.bottom() - 20.0 - 50.0)).clicked() {
                acts.push(Act::HangUp);
            }
        });
        if perms != self.call.perms {
            self.call.set_perms(perms);
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    /// Marco de color alrededor de la pantalla que se ve, con una pestaña arriba. No
    /// coge clics y está siempre encima.
    fn control_frame(&mut self, ctx: &egui::Context) {
        let State::Live { remote, .. } = &self.call.state else { return };
        let name = self.name_of(&remote.code, &remote.name);
        let person = self.person_of(&remote.code);
        let control = self.call.perms.control;
        let ppp = ctx.pixels_per_point();
        let (pos, size) = match &self.sent_monitor {
            Some(m) => (pos2(m.left as f32 / ppp, m.top as f32 / ppp), vec2(m.width as f32 / ppp, m.height as f32 / ppp)),
            None => (pos2(0.0, 0.0), ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0))),
        };
        let builder = egui::ViewportBuilder::default()
            .with_title("Reflex Desk: marco")
            .with_decorations(false)
            .with_transparent(true)
            .with_mouse_passthrough(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false)
            .with_position(pos)
            .with_inner_size(size);
        let tab = if control { format!("{name} está en tu PC") } else { format!("{name} está viendo tu pantalla") };
        // Diferido y no inmediato: eframe no siempre puede crear una ventana inmediata
        // (si el fotograma no sale del bucle de eventos), y entonces egui se cae con
        // «the user callback was never called».
        let font_tab = font(14.0, Weight::Semibold);
        ctx.show_viewport_deferred(egui::ViewportId::from_hash_of("reflex-desk-marco"), builder, move |ui, _| {
            egui::CentralPanel::no_frame().frame(egui::Frame::NONE).show(ui, |ui| {
                let r = ui.ctx().content_rect();
                let painter = ui.painter();
                painter.rect_stroke(r, 0.0, egui::Stroke::new(8.0, person.fill), egui::StrokeKind::Inside);
                let f = font_tab.clone();
                let tw = ui::text_size(ui, &tab, &f).x;
                let t = Rect::from_min_size(pos2(r.center().x - (tw + 32.0) / 2.0, r.top()), vec2(tw + 32.0, 31.0));
                painter.rect_filled(t, CornerRadius { nw: 0, ne: 0, sw: 12, se: 12 }, person.fill);
                painter.text(t.center() + vec2(0.0, 1.0), Align2::CENTER_CENTER, &tab, f, person.ink);
            });
        });
    }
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
            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            ui.painter().circle_filled(r.center(), 20.0, if resp.hovered() { p.hover } else { p.band });
            ui::focus_ring(ui, p, &resp, r, 20.0);
            ui::icon(ui.painter(), Icon::ArrowLeft, Rect::from_center_size(r.center(), vec2(18.0, 18.0)), p.ink);
            if resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.view = View::Home;
            }
            ui.label(ui::job(&[Run("Ajustes", font(34.0, Weight::Bold), p.ink)], f32::INFINITY));
        });
        gap(ui, 24.0);
        let panel_w = if two_cols { w - 280.0 - 48.0 } else { w };
        let code = self.identity.lock().unwrap().code.clone();
        let mut changed = false;
        let mut go_new_code = false;
        let mut copied = false;
        let s = &mut self.store.settings;

        section(ui, p, "Este PC", "Así te ven los demás cuando les pides entrar o te tienen guardado.", two_cols, panel_w, false, |ui| {
            row(ui, panel_w, |ui| {
                text(ui, "Nombre", 14.0, Weight::Medium, p.sub);
                gap(ui, 6.0);
                let mut name = if s.pc_name.is_empty() { crate::store::windows_pc_name() } else { s.pc_name.clone() };
                let resp = ui::field(ui, p, &mut name, vec2(420.0f32.min(panel_w - 48.0), 44.0), font(15.0, Weight::Medium), "", true, false, 12.0);
                if resp.changed() {
                    s.pc_name = name.chars().take(40).collect();
                }
                if resp.lost_focus() {
                    changed = true;
                }
                gap(ui, 6.0);
                text(ui, "Lo ve quien te llama y quien te tiene guardado.", 13.0, Weight::Regular, p.sub);
            });
            setting_row(ui, p, panel_w, "Tu código", &format_code(&code), |ui| {
                if Button::new("Código nuevo", Variant::Quiet).show(ui, p).clicked() {
                    go_new_code = true;
                }
            });
        });

        section(ui, p, "Cuando alguien quiera entrar", "Nunca entra nadie sin que lo aceptes en ese momento.", two_cols, panel_w, true, |ui| {
            use crate::store::AcceptMode as A;
            if ui::radio(ui, p, s.accept == A::AskAlways, "Preguntarme siempre", "Ves quién es y decides. Si no contestas en 30 segundos, se rechaza sola.", panel_w - 48.0).clicked() {
                s.accept = A::AskAlways;
                changed = true;
            }
            gap(ui, 8.0);
            if ui::radio(ui, p, s.accept == A::Never, "No aceptar conexiones", "Nadie puede pedirte entrar hasta que lo vuelvas a cambiar.", panel_w - 48.0).clicked() {
                s.accept = A::Never;
                changed = true;
            }
        });

        section(ui, p, "Imagen", "Cómo se ve el PC de los demás.", two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, "Usar la tarjeta gráfica para la imagen", "Desactívalo si la imagen se ve con fallos o rayas.", |ui| {
                if ui::switch(ui, p, &mut s.use_gpu, false, true).changed() {
                    changed = true;
                }
            });
        });

        section(ui, p, "Portapapeles", "Lo que viene marcado al aceptar a alguien. Lo puedes cambiar en cada conexión.", two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, "Dejar usar mi portapapeles", "Solo texto, en los dos sentidos.", |ui| {
                if ui::switch(ui, p, &mut s.clipboard_default, false, true).changed() {
                    changed = true;
                }
            });
        });

        section(ui, p, "General", "", two_cols, panel_w, false, |ui| {
            use crate::store::Theme as T;
            setting_row(ui, p, panel_w, "Tema", "", |ui| {
                let cur = match s.theme {
                    T::Light => 0,
                    T::Dark => 1,
                    T::System => 2,
                };
                if let Some(i) = ui::segmented(ui, p, cur, &["Claro", "Oscuro", "El del sistema"], 42.0) {
                    s.theme = [T::Light, T::Dark, T::System][i];
                    changed = true;
                }
            });
            setting_row(ui, p, panel_w, "Abrir Reflex Desk al iniciar Windows", "Así tu código funciona desde que enciendes el PC.", |ui| {
                if ui::switch(ui, p, &mut s.autostart, false, true).changed() {
                    set_autostart(s.autostart);
                    changed = true;
                }
            });
        });

        let version = env!("CARGO_PKG_VERSION");
        section(ui, p, "Acerca de", "", two_cols, panel_w, false, |ui| {
            setting_row(ui, p, panel_w, &format!("Reflex Desk {version}"), "Libre, open source y sin límite de tiempo.", |ui| {
                if ui::link(ui, p, "Ver el código", Some(Icon::ArrowUpRight)).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab("https://github.com/anxo0/reflex"));
                }
            });
            setting_row(ui, p, panel_w, "Diagnóstico", "Datos técnicos para enviar si algo falla. No incluye nada de tu pantalla.", |ui| {
                if Button::new("Copiar diagnóstico", Variant::Quiet).show(ui, p).clicked() {
                    ui.ctx().copy_text(diagnostics(version));
                    copied = true;
                }
            });
        });
        if changed {
            self.store.save_settings();
        }
        if go_new_code {
            self.confirm_new_code = true;
            self.view = View::Home;
        }
        if copied {
            self.notice("Diagnóstico copiado.", ToastKind::Ok, Icon::Check);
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
    c.label(ui::job(&[Run(title, font(20.0, Weight::Semibold), p.ink)], head_w));
    if !help.is_empty() {
        gap(&mut c, 6.0);
        c.label(ui::job(&[Run(help, font(14.0, Weight::Regular), p.sub)], head_w));
    }
    let head_h = c.min_rect().height();
    let (panel_x, panel_top) = if two_cols { (start.x + 280.0 + 48.0, start.y) } else { (start.x, start.y + head_h + 16.0) };
    let bg = ui.painter().add(egui::Shape::Noop);
    let pad = if padded { vec2(24.0, 24.0) } else { vec2(24.0, 8.0) };
    let inner = Rect::from_min_size(pos2(panel_x + pad.x, panel_top + pad.y), vec2(panel_w - pad.x * 2.0, 2000.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing.y = 0.0;
    add(&mut c);
    let panel = Rect::from_min_max(pos2(panel_x, panel_top), pos2(panel_x + panel_w, c.min_rect().bottom() + pad.y));
    ui.painter().set(bg, egui::Shape::rect_filled(panel, CornerRadius::same(18), p.band));
    let bottom = panel.bottom().max(start.y + head_h);
    ui.allocate_rect(Rect::from_min_max(start, pos2(start.x + 1.0, bottom)), Sense::hover());
}

/// Fila de ajuste libre (alto mínimo 68, relleno vertical 12).
fn row(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui)) {
    let top = ui.cursor().min;
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(top.x, top.y + 12.0), vec2(w - 48.0, 400.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing.y = 0.0;
    add(&mut c);
    let h = (c.min_rect().height() + 24.0).max(68.0);
    ui.allocate_exact_size(vec2(w - 48.0, h), Sense::hover());
}

/// Fila de ajuste con título y nota a la izquierda y el control a la derecha.
fn setting_row(ui: &mut Ui, p: &Palette, w: f32, title: &str, note: &str, control: impl FnOnce(&mut Ui)) {
    let inner_w = w - 48.0;
    let top = ui.cursor().min;
    let text_w = (inner_w - 320.0).max(180.0);
    // Se mide el texto antes para centrarlo en vertical con el control.
    let title_job = ui::job(&[Run(title, font(15.0, Weight::Medium), p.ink)], text_w);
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

impl DeskApp {
    fn paint_notices(&mut self, ui: &mut Ui, p: &Palette) {
        let now = Instant::now();
        self.notices.retain(|n| n.until > now);
        if self.panel.is_some() {
            return;
        }
        let r = ui.ctx().content_rect();
        let mut y = r.bottom() - 32.0 - 45.0;
        let mut close = None;
        for (i, n) in self.notices.iter().enumerate().rev() {
            if ui::toast(ui, p, r.center().x, y, n.kind, n.icon, &n.text, Some("Cerrar")) {
                close = Some(i);
            }
            y -= 57.0;
        }
        if let Some(i) = close {
            self.notices.remove(i);
        }
    }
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
        0 => format!("Hoy, {hm}"),
        1 => format!("Ayer, {hm}"),
        2..=6 => {
            let d = ["Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado", "Domingo"][t.weekday().num_days_from_monday() as usize];
            format!("{d}, {hm}")
        }
        _ => {
            let m = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"][t.month0() as usize];
            format!("{} {m}, {hm}", t.day())
        }
    }
}

fn last_seen_text(ts: Option<i64>) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(t) = ts.and_then(|ts| Local.timestamp_opt(ts, 0).single()) else { return "Apagado".into() };
    let days = (Local::now().date_naive() - t.date_naive()).num_days();
    match days {
        0 => "Apagado desde hoy".into(),
        1 => "Apagado desde ayer".into(),
        2..=6 => {
            let d = ["el lunes", "el martes", "el miércoles", "el jueves", "el viernes", "el sábado", "el domingo"][t.weekday().num_days_from_monday() as usize];
            format!("Apagado desde {d}")
        }
        _ => "Apagado".into(),
    }
}

pub fn outcome_text(o: &Outcome) -> String {
    match o {
        Outcome::Offline => "Ese PC no tiene Reflex Desk abierto.".into(),
        Outcome::Rejected => "No te ha dejado entrar.".into(),
        Outcome::NoAnswer => "Nadie ha contestado.".into(),
        Outcome::Busy => "Ese PC ya está en otra conexión.".into(),
        Outcome::RateLimited => "Has hecho demasiados intentos seguidos. Espera un minuto y vuelve a probar.".into(),
        Outcome::Blocked => "Ese PC ha rechazado varias veces seguidas. Prueba más tarde.".into(),
        Outcome::Cancelled => "Conexión cancelada.".into(),
        Outcome::NoRoute => "No se ha podido conectar directamente con ese PC. Puede que su red lo impida.".into(),
        Outcome::Tampered => "La identidad de ese PC no cuadra. Se ha cortado por seguridad.".into(),
        Outcome::KeyChanged { .. } => "La identidad de ese PC ha cambiado desde la última vez. Puede que alguien se haya quedado con su código. No se ha entrado.".into(),
        Outcome::Ended { by_me, seconds } => {
            let who = if *by_me { "Has cortado" } else { "El otro PC ha cortado" };
            format!("{who} la conexión ({}).", duration_text(*seconds))
        }
        Outcome::Lost { seconds } => format!("Se ha perdido la conexión ({}).", duration_text(*seconds)),
        Outcome::Error(e) => format!("Algo ha fallado: {e}"),
    }
}

fn diagnostics(version: &str) -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let os = std::process::Command::new("cmd").args(["/C", "ver"]).creation_flags(CREATE_NO_WINDOW).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let monitors = crate::capture::monitors().iter().map(|m| format!("{}x{}", m.width, m.height)).collect::<Vec<_>>().join(", ");
    format!("Reflex Desk {version}\n{os}\nServidor: {}\nPantallas: {monitors}\n", crate::config::server_url())
}

/// «Abrir Reflex Desk al iniciar Windows»: valor «Reflex Desk» en Run del usuario
/// (el mismo nombre que usa el instalador).
fn set_autostart(on: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let result = if on {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        std::process::Command::new("reg").args(["add", key, "/v", "Reflex Desk", "/t", "REG_SZ", "/d", &format!("\"{exe}\""), "/f"]).creation_flags(CREATE_NO_WINDOW).status()
    } else {
        std::process::Command::new("reg").args(["delete", key, "/v", "Reflex Desk", "/f"]).creation_flags(CREATE_NO_WINDOW).status()
    };
    if let Err(e) = result {
        crate::logs::log(format!("Arranque con Windows: {e}"));
    }
}
