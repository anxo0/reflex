//! Ventana de Reflex Desk. Provisional hasta la fase 10, que trae la interfaz del
//! diseño. Aun así ya tiene lo mínimo de seguridad: aceptar o rechazar, un aviso
//! visible mientras hay alguien dentro, «Cortar» y los permisos.

use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::call::{Call, Context, Outcome, Permissions, Role, State, Trust};
use crate::identity::{Identity, format_code, parse_code};
use crate::signal::{Event, SignalClient};
use crate::store::{Direction, HistoryEntry, Store};

enum Link {
    Connecting,
    Ready,
    Offline,
}

pub struct DeskApp {
    identity: Arc<Mutex<Identity>>,
    store: Store,
    signal: SignalClient,
    link: Link,
    call: Call,
    code_input: String,
    perms: Permissions,
    /// Imagen del otro PC y el número de la última subida.
    remote_tex: Option<(egui::TextureHandle, u64)>,
    /// Última vez que se pidió el estado de tus equipos.
    presence_at: Option<std::time::Instant>,
    /// Ratón y teclado hacia el otro PC (solo viendo otro PC).
    remote_input: RemoteInput,
    /// Avisos de la sesión que se están enseñando, con cuándo llegaron.
    notices: Vec<(String, std::time::Instant)>,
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
        cc.egui_ctx.set_theme(egui::Theme::Light);
        let identity = Arc::new(Mutex::new(Identity::load_or_create().expect("no se pudo crear la identidad de este PC")));
        let ctx = cc.egui_ctx.clone();
        let signal = SignalClient::start(identity.clone(), move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let call = Call::new(Arc::new(move || ctx.request_repaint()));
        let store = Store::load();
        let perms = Permissions { control: true, clipboard: store.settings.clipboard_default };
        Self { identity, store, signal, link: Link::Connecting, call, code_input: String::new(), perms, remote_tex: None, presence_at: None, remote_input: RemoteInput::default(), notices: Vec::new() }
    }
}

impl eframe::App for DeskApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if crate::instance::take_show_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        let id = self.identity.lock().unwrap();
        let my_name = self.store.settings.display_name();
        let devices = self.store.devices.clone();
        let trust = move |code: &str, key: &str| crate::store::trust_in(&devices, code, key);
        let cx = Context {
            identity: &id,
            signal: &self.signal,
            my_name: &my_name,
            refuse_all: self.store.settings.accept == crate::store::AcceptMode::Never,
            trust: &trust,
        };

        while let Ok(ev) = self.signal.events.try_recv() {
            match &ev {
                Event::Ready { .. } => {
                    self.link = Link::Ready;
                    self.presence_at = None; // pedir el estado de tus equipos ya
                }
                Event::Offline { .. } => {
                    self.link = Link::Offline;
                    self.store.online.clear();
                }
                Event::Presence { online } => self.store.set_online(online.clone()),
                _ => {}
            }
            let was_idle = self.call.is_idle();
            self.call.on_signal(&cx, &ev);
            if was_idle && matches!(self.call.state, State::Incoming { .. }) {
                // Alguien quiere entrar: la ventana se pone delante.
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
            }
        }
        let _ = self.call.poll_session();
        // Estado de tus equipos: al conectar y cada 2 minutos mientras la ventana se ve.
        let visible = !ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if matches!(self.link, Link::Ready) && visible && !self.store.devices.is_empty() && self.presence_at.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(120)) {
            self.signal.send(crate::signal::Command::Presence(self.store.device_codes()));
            self.presence_at = Some(std::time::Instant::now());
        }
        self.call.tick(&cx);
        if self.call.seconds_left().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        // Viendo otro PC: la imagen ocupa la ventana, con una barra arriba.
        if let State::Live { remote, role: Role::Helper, since, media: crate::call::Media::Viewing(viewer), .. } = &self.call.state {
            let mut cut = false;
            let mut ctrl_alt_del = false;
            let mut image_rect = None;
            egui::Panel::top("barra-sesion").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let t = since.elapsed().as_secs();
                    ui.label(format!("{} ({}) · {}:{:02}", remote.name, format_code(&remote.code), t / 60, t % 60));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        cut = ui.button("Cortar").clicked();
                        let control = self.call.io.as_ref().and_then(|io| io.remote_perms()).is_some_and(|p| p.control);
                        if ui.add_enabled(control, egui::Button::new("Ctrl+Alt+Supr")).clicked() {
                            ctrl_alt_del = true;
                        }
                    });
                });
            });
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
            egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(egui::Color32::BLACK)).show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                match &self.remote_tex {
                    Some((tex, _)) => {
                        let size = tex.size_vec2();
                        let scale = (area.width() / size.x).min(area.height() / size.y);
                        let rect = egui::Rect::from_center_size(area.center(), size * scale);
                        ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        image_rect = Some(rect);
                    }
                    None => {
                        ui.centered_and_justified(|ui| ui.label(egui::RichText::new("Esperando la imagen...").color(egui::Color32::WHITE)));
                    }
                }
            });
            drive_remote_input(&mut self.remote_input, &self.call, &ctx, image_rect, ctrl_alt_del);
            if cut {
                if let Some(sink) = self.call.input_sink() {
                    self.remote_input.stop(Some(&|ev: crate::input::InputEvent| sink(ev.channel(), ev.encode())));
                }
                self.call.hang_up(&cx);
                self.remote_tex = None;
            }
            drop(cx);
            drop(id);
            return;
        }
        self.remote_tex = None;
        self.remote_input.stop(None);

        let code = id.code.clone();
        let mut action: Option<Box<dyn FnOnce(&mut Call, &Context<'_>)>> = None;
        let mut trust_again: Option<(String, String)> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.heading("Reflex Desk");
                ui.label(egui::RichText::new(format_code(&code)).size(40.0));
                ui.label(match self.link {
                    Link::Connecting => "Conectando...",
                    Link::Ready => "Listo para recibir",
                    Link::Offline => "Sin conexión, reintentando",
                });
                ui.add_space(30.0);

                match &self.call.state {
                    State::Idle => {
                        ui.label("Código del otro PC");
                        ui.add(egui::TextEdit::singleline(&mut self.code_input).desired_width(200.0));
                        let target = parse_code(&self.code_input);
                        if ui.add_enabled(target.is_some() && matches!(self.link, Link::Ready), egui::Button::new("Conectar")).clicked() {
                            let t = target.unwrap();
                            action = Some(Box::new(move |c, cx| c.call(cx, &t)));
                        }
                    }
                    State::Calling { to, .. } => {
                        ui.label(format!("Llamando a {}... ({} s)", format_code(to), self.call.seconds_left().unwrap_or(0)));
                        if ui.button("Cancelar").clicked() {
                            action = Some(Box::new(|c, cx| c.hang_up(cx)));
                        }
                    }
                    State::Incoming { remote, trust, .. } => {
                        ui.label(egui::RichText::new(format!("{} quiere entrar", remote.name)).size(24.0));
                        ui.label(match trust {
                            Trust::Known => format!("Código {}, de tus equipos", format_code(&remote.code)),
                            Trust::KeyChanged => format!("Código {}: está en tus equipos, pero su identidad ha cambiado. Asegúrate de que es quien dice.", format_code(&remote.code)),
                            Trust::Unknown => format!("Alguien con el código {}, no está en tus equipos", format_code(&remote.code)),
                        });
                        ui.checkbox(&mut self.perms.control, "Puede usar tu ratón y teclado");
                        ui.checkbox(&mut self.perms.clipboard, "Puede usar tu portapapeles");
                        ui.label(format!("{} s para contestar", self.call.seconds_left().unwrap_or(0)));
                        ui.horizontal(|ui| {
                            let perms = self.perms;
                            if ui.button("Dejarle entrar").clicked() {
                                action = Some(Box::new(move |c, cx| c.accept(cx, perms)));
                            }
                            if ui.button("Rechazar").clicked() {
                                action = Some(Box::new(|c, cx| c.reject(cx)));
                            }
                        });
                    }
                    State::Connecting { remote, .. } => {
                        ui.label(format!("Conectando con {}...", format_code(&remote.code)));
                        if ui.button("Cortar").clicked() {
                            action = Some(Box::new(|c, cx| c.hang_up(cx)));
                        }
                    }
                    State::Live { remote, role, since, .. } => {
                        let t = since.elapsed().as_secs();
                        let text = match role {
                            Role::Helped => format!("{} ({}) está conectado a tu PC", remote.name, format_code(&remote.code)),
                            Role::Helper => format!("Conectado a {} ({})", remote.name, format_code(&remote.code)),
                        };
                        ui.label(egui::RichText::new(text).size(24.0).color(egui::Color32::from_rgb(0x00, 0x14, 0x89)));
                        ui.label(format!("{}:{:02}", t / 60, t % 60));
                        if *role == Role::Helped {
                            ui.checkbox(&mut self.call.perms.control, "Puede usar tu ratón y teclado");
                            ui.checkbox(&mut self.call.perms.clipboard, "Puede usar tu portapapeles");
                        }
                        if ui.button("Cortar").clicked() {
                            action = Some(Box::new(|c, cx| c.hang_up(cx)));
                        }
                        ctx.request_repaint_after(std::time::Duration::from_secs(1));
                    }
                }

                if let Some(o) = &self.call.outcome {
                    ui.add_space(20.0);
                    ui.label(outcome_text(o));
                    if let Outcome::KeyChanged { code, pubkey } = o {
                        if ui.button("Es el mismo PC: conectar").clicked() {
                            trust_again = Some((code.clone(), pubkey.clone()));
                        }
                    }
                }
            });
        });
        if let Some(a) = action {
            a(&mut self.call, &cx);
        }
        drop(cx);
        if let Some((code, key)) = trust_again {
            // Se acepta la clave nueva y se vuelve a llamar.
            self.store.trust_new_key(&code, &key);
            let devices = self.store.devices.clone();
            let trust = move |c: &str, k: &str| crate::store::trust_in(&devices, c, k);
            let cx = Context { identity: &id, signal: &self.signal, my_name: &my_name, refuse_all: false, trust: &trust };
            self.call.call(&cx, &code);
        }
        drop(id);

        // Historial.
        for f in std::mem::take(&mut self.call.finished) {
            // Los PC en los que entras se guardan en «Tus equipos» con su clave.
            self.store.remember(&f.remote.code, &f.remote.name, &f.remote.pubkey, f.role == Role::Helper);
            let started = chrono_now() - f.seconds as i64;
            self.store.push_history(HistoryEntry {
                direction: if f.role == Role::Helper { Direction::Outgoing } else { Direction::Incoming },
                code: f.remote.code,
                name: f.remote.name,
                started,
                seconds: f.seconds,
            });
        }
    }
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn outcome_text(o: &Outcome) -> String {
    match o {
        Outcome::Offline => "Ese PC no tiene Reflex Desk abierto.".into(),
        Outcome::Rejected => "No te ha dejado entrar.".into(),
        Outcome::NoAnswer => "Nadie ha contestado.".into(),
        Outcome::Busy => "Ese PC ya está en otra conexión.".into(),
        Outcome::RateLimited => "Demasiados intentos seguidos. Espera un minuto.".into(),
        Outcome::Blocked => "Ese PC ha rechazado varias veces seguidas. Prueba más tarde.".into(),
        Outcome::Cancelled => "Conexión cancelada.".into(),
        Outcome::NoRoute => "No se ha podido conectar directamente con ese PC. Puede que su red lo impida.".into(),
        Outcome::Tampered => "La identidad de ese PC no cuadra. Se ha cortado por seguridad.".into(),
        Outcome::KeyChanged { .. } => "La identidad de ese PC ha cambiado desde la última vez. Puede que alguien se haya quedado con su código. No se ha entrado.".into(),
        Outcome::Ended { by_me, seconds } => {
            let who = if *by_me { "Has cortado" } else { "El otro PC ha cortado" };
            format!("{who} la conexión ({}:{:02}).", seconds / 60, seconds % 60)
        }
        Outcome::Lost { seconds } => format!("Se ha perdido la conexión ({}:{:02}).", seconds / 60, seconds % 60),
        Outcome::Error(e) => format!("Algo ha fallado: {e}"),
    }
}

/// Manda ratón y teclado al otro PC si nos deja controlarlo. El teclado solo se
    /// captura con la ventana enfocada y el puntero sobre la imagen.
fn drive_remote_input(input: &mut RemoteInput, call: &Call, ctx: &egui::Context, image: Option<egui::Rect>, ctrl_alt_del: bool) {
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
