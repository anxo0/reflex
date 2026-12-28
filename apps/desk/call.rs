//! Estado de una llamada entre dos PC, sin nada de interfaz: quién llama, quién
//! acepta, la sesión WebRTC y cómo acaba. La interfaz lo pinta y le pasa los clics.
//!
//! Reglas de seguridad que se cumplen aquí y no en la interfaz:
//! - En este PC solo se entra si la persona que está delante pulsa «Dejar entrar»
//!   (`accept`); si no contesta en 30 s, se rechaza sola.
//! - Con «No aceptar conexiones» en Ajustes, toda petición se rechaza sin preguntar.
//! - Si ya hay una sesión, cualquier otra petición recibe «ocupado».
//! - Los permisos (ratón y teclado, portapapeles) los decide y los guarda el ayudado;
//!   nunca se fía de lo que diga el otro lado.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::i18n::t as tr;
use crate::identity::Identity;
use crate::protocol::{ErrorCode, SignalKind};
use crate::rtc::{AnswerData, Channel, CloseReason, OfferData, PendingCall, Peers, RtcEvent, RtcSession};
use crate::signal::{Command, Event, SignalClient};

/// Quién es quién en la sesión.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Este PC entra en el otro.
    Helper,
    /// El otro PC entra en este.
    Helped,
}

/// El otro PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub code: String,
    /// Nombre que dice tener (lo pone él: siempre se muestra con el código).
    pub name: String,
    /// Clave pública comprobada por el servidor.
    pub pubkey: String,
}

/// Qué sabemos del otro PC por «Tus equipos».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Está guardado y su clave es la misma que la primera vez.
    Known,
    /// Está guardado, pero llega con otra clave: puede ser otra persona que se ha
    /// quedado con el código (tras un «Código nuevo») o el mismo PC reinstalado.
    KeyChanged,
    /// No está en tus equipos.
    Unknown,
}

/// Lo que el ayudado deja hacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub control: bool,
    pub clipboard: bool,
    /// Puede oír lo que suena en este PC.
    pub audio: bool,
    /// Los atajos del sistema (Windows, Alt+Tab, Ctrl+Esc) actúan en este PC y no en el
    /// de quien controla.
    pub keys: bool,
}

/// Cómo acabó una llamada, para el aviso de la interfaz.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// El otro PC no tiene Reflex Desk abierto.
    Offline,
    Rejected,
    /// Nadie contestó en 30 s.
    NoAnswer,
    Busy,
    /// Demasiados intentos seguidos.
    RateLimited,
    /// Ese PC ha rechazado varias veces seguidas: hay que esperar.
    Blocked,
    /// Se canceló antes de que contestaran (el que llamaba, o este PC).
    Cancelled,
    /// No se encontró camino directo entre los dos PC.
    NoRoute,
    /// La identidad del otro PC no cuadra: se corta por seguridad.
    Tampered,
    /// El equipo guardado contesta con otra clave: no se entra hasta que lo confirmes.
    KeyChanged { code: String, pubkey: String },
    /// Sesión terminada con normalidad; `by_me` si se cortó desde aquí.
    Ended { by_me: bool, seconds: u64 },
    /// Se perdió la conexión a mitad de sesión.
    Lost { seconds: u64 },
    Error(String),
}

pub enum State {
    Idle,
    /// Este PC llama y espera respuesta.
    Calling { to: String, pending: Box<PendingCall>, since: Instant },
    /// Alguien quiere entrar en este PC.
    Incoming { remote: Remote, offer: OfferData, since: Instant, trust: Trust },
    /// Aceptada: buscando camino entre los dos PC.
    Connecting { remote: Remote, role: Role, session: RtcSession },
    /// Sesión en marcha.
    Live { remote: Remote, role: Role, session: RtcSession, since: Instant, media: Media },
}

/// La imagen: el ayudado la envía, el que ayuda la ve.
pub enum Media {
    Sending(crate::stream::Sender),
    Viewing(crate::stream::Viewer),
}

/// Sesión terminada, para el historial.
pub struct Finished {
    pub remote: Remote,
    pub role: Role,
    pub started: Instant,
    pub seconds: u64,
}

pub struct Call {
    pub state: State,
    /// Último resultado, hasta que la interfaz lo enseña y lo quita.
    pub outcome: Option<Outcome>,
    /// Permisos que da este PC cuando le ayudan (se pueden cambiar en plena sesión).
    pub perms: Permissions,
    /// Pantallas de este PC que se dejan ver (`None`: todas).
    screens: Option<Vec<String>>,
    /// Sesiones que han terminado y aún no se han apuntado en el historial.
    pub finished: Vec<Finished>,
    /// Ratón, teclado, portapapeles y avisos de la sesión en marcha.
    pub io: Option<Arc<crate::session_io::Shared>>,
    /// Ajuste «usar la tarjeta gráfica».
    pub use_gpu: bool,
    /// Lo mismo, para enseñar esta pantalla (ver `Settings::sends_with_card`).
    pub send_gpu: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Para lo que llega sin parar (imagen y puntero): basta con pintar una vez.
    pub wake_picture: Arc<dyn Fn() + Send + Sync>,
}

/// Lo que la llamada necesita saber del resto de la app.
pub struct Context<'a> {
    pub identity: &'a Identity,
    pub signal: &'a SignalClient,
    pub my_name: &'a str,
    /// «No aceptar conexiones».
    pub refuse_all: bool,
    /// Qué dice «Tus equipos» de un código con esta clave.
    pub trust: &'a dyn Fn(&str, &str) -> Trust,
}

impl Call {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { state: State::Idle, outcome: None, perms: Permissions { control: true, clipboard: true, audio: true, keys: true }, screens: None, finished: Vec::new(), io: None, use_gpu: true, send_gpu: !cfg!(target_os = "linux"), wake_picture: wake.clone(), wake }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    fn waker(&self) -> impl Fn() + Send + 'static {
        let w = self.wake.clone();
        move || w()
    }

    /// Llamar a otro PC.
    pub fn call(&mut self, cx: &Context<'_>, to: &str) {
        if !self.is_idle() || to == cx.identity.code {
            return;
        }
        self.outcome = None;
        match PendingCall::offer(Peers { identity: cx.identity, my_name: cx.my_name, remote_code: to }, true) {
            Ok((pending, data)) => {
                cx.signal.send(Command::Signal { to: to.into(), kind: SignalKind::Offer, data: serde_json::to_value(&data).ok() });
                self.state = State::Calling { to: to.into(), pending: Box::new(pending), since: Instant::now() };
            }
            Err(e) => self.outcome = Some(Outcome::Error(format!("{e:#}"))),
        }
    }

    /// Este PC deja entrar al que llama. `screens`: las pantallas que puede ver, por su
    /// nombre (`None`: todas).
    pub fn accept(&mut self, cx: &Context<'_>, perms: Permissions, screens: Option<Vec<String>>) {
        let State::Incoming { remote, offer, .. } = std::mem::replace(&mut self.state, State::Idle) else { return };
        self.perms = perms;
        self.screens = screens;
        let peers = Peers { identity: cx.identity, my_name: cx.my_name, remote_code: &remote.code };
        match crate::rtc::answer(peers, &offer, &remote.pubkey, true, self.waker()) {
            Ok((session, data)) => {
                cx.signal.send(Command::Signal { to: remote.code.clone(), kind: SignalKind::Accept, data: serde_json::to_value(&data).ok() });
                crate::logs::log(format!("Aceptada la entrada de {}", remote.code));
                self.state = State::Connecting { remote, role: Role::Helped, session };
            }
            Err(e) => {
                cx.signal.send(Command::Signal { to: remote.code.clone(), kind: SignalKind::Reject, data: None });
                self.outcome = Some(Outcome::Error(format!("{e:#}")));
            }
        }
    }

    pub fn reject(&mut self, cx: &Context<'_>) {
        if let State::Incoming { remote, .. } = std::mem::replace(&mut self.state, State::Idle) {
            cx.signal.send(Command::Signal { to: remote.code, kind: SignalKind::Reject, data: None });
        }
    }

    /// Cortar: sirve para cancelar una llamada que aún no contestan y para terminar la
    /// sesión, desde cualquiera de los dos lados.
    pub fn hang_up(&mut self, cx: &Context<'_>) {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Calling { to, .. } => {
                cx.signal.send(Command::Signal { to, kind: SignalKind::Cancel, data: None });
                self.outcome = Some(Outcome::Cancelled);
            }
            State::Incoming { remote, .. } => {
                cx.signal.send(Command::Signal { to: remote.code, kind: SignalKind::Reject, data: None });
            }
            State::Connecting { remote, session, .. } => {
                session.close();
                cx.signal.send(Command::Signal { to: remote.code, kind: SignalKind::Bye, data: None });
                self.outcome = Some(Outcome::Cancelled);
            }
            State::Live { remote, role, session, since, .. } => {
                session.close();
                cx.signal.send(Command::Signal { to: remote.code.clone(), kind: SignalKind::Bye, data: None });
                let seconds = since.elapsed().as_secs();
                self.finished.push(Finished { remote, role, started: since, seconds });
                self.outcome = Some(Outcome::Ended { by_me: true, seconds });
            }
            State::Idle => {}
        }
    }

    /// Manda datos al otro PC si hay sesión.
    /// El ayudado cambia los permisos en plena sesión: se aplican aquí al momento y
    /// se avisa al otro lado.
    pub fn set_perms(&mut self, perms: Permissions) {
        if perms != self.perms {
            let yn = |b: bool| if b { "sí" } else { "no" };
            crate::logs::log(format!(
                "Permisos cambiados en el panel: control {}, portapapeles {}, audio {}, teclas de Windows {}{}",
                yn(perms.control),
                yn(perms.clipboard),
                yn(perms.audio),
                yn(perms.keys),
                if crate::input_inject::remote_click_recent() { " (justo después de un clic del otro PC)" } else { "" }
            ));
        }
        self.perms = perms;
        if let (Some(io), State::Live { role: Role::Helped, .. }) = (&self.io, &self.state) {
            io.set_perms(perms);
        }
    }

    /// Para el que ayuda: manda ratón y teclado desde cualquier hilo.
    pub fn input_sink(&self) -> Option<impl Fn(Channel, Vec<u8>) + Send + Sync + Clone + 'static> {
        match &self.state {
            State::Live { role: Role::Helper, session, .. } => Some(session.data_sink()),
            _ => None,
        }
    }

    pub fn send(&self, ch: Channel, data: Vec<u8>) {
        if let State::Live { session, .. } = &self.state {
            session.send(ch, data);
        }
    }

    /// Mensajes del servidor que tocan a la llamada.
    pub fn on_signal(&mut self, cx: &Context<'_>, ev: &Event) {
        match ev {
            Event::Signal { from, pubkey, kind, data } => self.on_peer(cx, from, pubkey, *kind, data.as_ref()),
            Event::Error { code, to: Some(to) } => {
                let State::Calling { to: calling, .. } = &self.state else { return };
                if calling != to {
                    return;
                }
                let outcome = match code {
                    ErrorCode::Offline => Outcome::Offline,
                    ErrorCode::Blocked => Outcome::Blocked,
                    ErrorCode::RateLimited => Outcome::RateLimited,
                    other => Outcome::Error(format!("{other:?}")),
                };
                self.state = State::Idle;
                self.outcome = Some(outcome);
            }
            // Sin servidor no se puede seguir llamando; una sesión ya abierta sigue,
            // porque va directa entre los dos PC.
            Event::Offline { .. } => {
                if matches!(self.state, State::Calling { .. } | State::Incoming { .. }) {
                    self.state = State::Idle;
                    self.outcome = Some(Outcome::Error(tr("se perdió la conexión con el servidor", "lost connection to the server").into()));
                }
            }
            _ => {}
        }
    }

    fn on_peer(&mut self, cx: &Context<'_>, from: &str, pubkey: &str, kind: SignalKind, data: Option<&serde_json::Value>) {
        match kind {
            SignalKind::Offer => {
                let Some(offer) = data.and_then(|d| serde_json::from_value::<OfferData>(d.clone()).ok()) else { return };
                if cx.refuse_all {
                    cx.signal.send(Command::Signal { to: from.into(), kind: SignalKind::Reject, data: None });
                    return;
                }
                if !self.is_idle() {
                    // Mismo que ya está llamando (reintento): se ignora. Otro: ocupado.
                    if !self.remote_code().is_some_and(|c| c == from) {
                        cx.signal.send(Command::Signal { to: from.into(), kind: SignalKind::Busy, data: None });
                    }
                    return;
                }
                let name: String = offer.name.chars().filter(|c| !c.is_control()).take(40).collect();
                let remote = Remote { code: from.into(), name, pubkey: pubkey.into() };
                let trust = (cx.trust)(from, pubkey);
                crate::logs::log(format!("Petición de entrada de {from} ({trust:?})"));
                self.outcome = None;
                self.state = State::Incoming { remote, offer, since: Instant::now(), trust };
            }
            SignalKind::Accept => {
                let State::Calling { to, .. } = &self.state else { return };
                if to != from {
                    return;
                }
                let Some(answer) = data.and_then(|d| serde_json::from_value::<AnswerData>(d.clone()).ok()) else { return };
                if (cx.trust)(from, pubkey) == Trust::KeyChanged {
                    crate::logs::log(format!("{from} contesta con otra clave: no se conecta"));
                    cx.signal.send(Command::Signal { to: from.into(), kind: SignalKind::Bye, data: None });
                    self.state = State::Idle;
                    self.outcome = Some(Outcome::KeyChanged { code: from.into(), pubkey: pubkey.into() });
                    return;
                }
                let State::Calling { pending, .. } = std::mem::replace(&mut self.state, State::Idle) else { return };
                let remote = Remote { code: from.into(), name: answer.name.chars().filter(|c| !c.is_control()).take(40).collect(), pubkey: pubkey.into() };
                match pending.complete(&answer, pubkey, self.waker()) {
                    Ok(session) => self.state = State::Connecting { remote, role: Role::Helper, session },
                    Err(e) => {
                        crate::logs::log(format!("Respuesta no válida de {from}: {e:#}"));
                        cx.signal.send(Command::Signal { to: from.into(), kind: SignalKind::Bye, data: None });
                        self.outcome = Some(Outcome::Tampered);
                    }
                }
            }
            SignalKind::Reject | SignalKind::Busy => {
                if matches!(&self.state, State::Calling { to, .. } if to == from) {
                    self.state = State::Idle;
                    self.outcome = Some(if kind == SignalKind::Busy { Outcome::Busy } else { Outcome::Rejected });
                }
            }
            SignalKind::Cancel => {
                if matches!(&self.state, State::Incoming { remote, .. } if remote.code == from) {
                    self.state = State::Idle;
                    self.outcome = Some(Outcome::Cancelled);
                }
            }
            SignalKind::Bye => {
                if self.remote_code().is_some_and(|c| c == from) {
                    self.end_remote(Outcome::Ended { by_me: false, seconds: 0 });
                }
            }
        }
    }

    /// Eventos de la sesión WebRTC. Devuelve los datos recibidos para que los
    /// atiendan la entrada, el portapapeles, etc.
    pub fn poll_session(&mut self) -> Vec<(Channel, Vec<u8>)> {
        let mut data = Vec::new();
        let mut closed = None;
        let mut connected = false;
        match &self.state {
            State::Connecting { session, .. } | State::Live { session, .. } => {
                while let Ok(ev) = session.events.try_recv() {
                    match ev {
                        RtcEvent::Connected => connected = true,
                        RtcEvent::Data(ch, d) => data.push((ch, d)),
                        // El vídeo va por `set_media`, sin pasar por aquí. Lo que llegó antes
                        // de ponerlo se descarta: al ponerlo se pide la imagen entera.
                        RtcEvent::Video(_) | RtcEvent::KeyframeRequested | RtcEvent::Bitrate(_) | RtcEvent::MaxFps(_) => {}
                        RtcEvent::Closed(r) => {
                            closed = Some(r);
                            break;
                        }
                    }
                }
            }
            _ => {
                self.io = None;
                return data;
            }
        }
        if connected {
            if let State::Connecting { remote, role, session } = std::mem::replace(&mut self.state, State::Idle) {
                crate::logs::log(format!("Sesión en marcha con {} ({role:?})", remote.code));
                let mut sent_monitor = None;
                let shared = crate::session_io::Shared::new(self.perms);
                if role == Role::Helped {
                    shared.set_allowed(self.screens.clone());
                }
                let media = match role {
                    Role::Helped => {
                        let mons = crate::capture::monitors();
                        let list: Vec<String> = mons.iter().map(|m| format!("{} {}x{} en {},{}", m.name, m.width, m.height, m.left, m.top)).collect();
                        crate::logs::log(format!("Pantallas: {}{}: {}", mons.len(), crate::capture::backends_note(), list.join("; ")));
                        let mine: Vec<_> = shared.allowed_monitors().into_iter().map(|(_, m)| m).collect();
                        if mine.len() < mons.len() {
                            crate::logs::log(format!("Pantallas: se comparten {} de {}", mine.len(), mons.len()));
                        }
                        let monitor = mine.iter().find(|m| m.primary).or(mine.first()).cloned();
                        match monitor {
                            Some(m) => {
                                sent_monitor = Some(m.clone());
                                Media::Sending(crate::stream::Sender::start(m, self.send_gpu, shared.pointer_apart.clone(), session.video_sink(), {
                                    let say = session.data_sink();
                                    move |note: &str| say(crate::rtc::Channel::Ctl, crate::health::encode(note))
                                }))
                            }
                            None => {
                                crate::logs::log("Vídeo: no hay monitores");
                                let w = self.wake_picture.clone();
                                Media::Viewing(crate::stream::Viewer::start(self.use_gpu, session.keyframe_request(), session.max_fps_sink(), move || w()))
                            }
                        }
                    }
                    Role::Helper => {
                        let w = self.wake_picture.clone();
                        Media::Viewing(crate::stream::Viewer::start(self.use_gpu, session.keyframe_request(), session.max_fps_sink(), move || w()))
                    }
                };
                shared.set_monitor(sent_monitor);
                if let Media::Sending(s) = &media {
                    shared.set_video_switch(s.switch_handle());
                }
                shared.set_wake(self.wake_picture.clone());
                session.set_media(match &media {
                    Media::Sending(s) => s.sink(),
                    Media::Viewing(v) => v.sink(),
                });
                session.set_hook(Some(Box::new(crate::session_io::SessionIo::new(role, shared.clone(), session.data_sink()))));
                self.io = Some(shared);
                self.state = State::Live { remote, role, session, since: Instant::now(), media };
            }
        }
        if let Some(reason) = closed {
            let outcome = match reason {
                CloseReason::Local => Outcome::Ended { by_me: true, seconds: 0 },
                CloseReason::NoRoute => Outcome::NoRoute,
                CloseReason::Lost => Outcome::Lost { seconds: 0 },
                CloseReason::Tampered => Outcome::Tampered,
                CloseReason::Error(e) => Outcome::Error(e),
            };
            self.end_remote(outcome);
        }
        if !matches!(self.state, State::Live { .. }) {
            self.io = None;
        }
        data
    }

    /// Ayudado: si el otro PC ha pedido ver otra pantalla, se cambia la captura.
    /// Que ayuda: pide ver otra pantalla del otro PC.
    pub fn choose_screen(&self, i: usize) {
        self.send(Channel::Ctl, crate::session_io::encode_choose(i));
    }

    /// Termina por algo que no es un clic de aquí, rellenando la duración.
    fn end_remote(&mut self, outcome: Outcome) {
        let outcome = match std::mem::replace(&mut self.state, State::Idle) {
            State::Live { remote, role, since, .. } => {
                let seconds = since.elapsed().as_secs();
                self.finished.push(Finished { remote, role, started: since, seconds });
                match outcome {
                    Outcome::Ended { by_me, .. } => Outcome::Ended { by_me, seconds },
                    Outcome::Lost { .. } => Outcome::Lost { seconds },
                    o => o,
                }
            }
            State::Connecting { .. } => match outcome {
                Outcome::Ended { .. } => Outcome::Cancelled,
                o => o,
            },
            _ => outcome,
        };
        self.outcome = Some(outcome);
    }

    /// Tiempos de espera. Llamar en cada fotograma.
    pub fn tick(&mut self, cx: &Context<'_>) {
        let timeout = crate::config::REQUEST_TIMEOUT;
        match &self.state {
            State::Incoming { since, .. } if since.elapsed() > timeout => {
                self.reject(cx);
                self.outcome = Some(Outcome::NoAnswer);
            }
            State::Calling { since, .. } if since.elapsed() > timeout + Duration::from_secs(2) => {
                self.hang_up(cx);
                self.outcome = Some(Outcome::NoAnswer);
            }
            _ => {}
        }
    }

    pub fn remote_code(&self) -> Option<&str> {
        match &self.state {
            State::Idle => None,
            State::Calling { to, .. } => Some(to),
            State::Incoming { remote, .. } | State::Connecting { remote, .. } | State::Live { remote, .. } => Some(&remote.code),
        }
    }

    /// Segundos que quedan para contestar una petición.
    pub fn seconds_left(&self) -> Option<u64> {
        match &self.state {
            State::Incoming { since, .. } | State::Calling { since, .. } => Some(crate::config::REQUEST_TIMEOUT.saturating_sub(since.elapsed()).as_secs()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Llamada completa contra un servidor de verdad. Necesita `npx wrangler dev` en
    /// `apps/desk/server/` y `REFLEX_DESK_SERVER=ws://127.0.0.1:8787`:
    /// `cargo test --bin ReflexDesk -- --ignored llamada_completa`
    #[test]
    #[ignore]
    fn llamada_completa() {
        let make = |code: &str, seed: u8| {
            let id = Arc::new(Mutex::new(Identity::from_seed(code, [seed; 32])));
            let signal = SignalClient::start(id.clone(), || {});
            (id, signal, Call::new(Arc::new(|| {})))
        };
        let (ida, sa, mut a) = make("900000001", 1);
        let (idb, sb, mut b) = make("900000002", 2);
        let never = |_: &str, _: &str| Trust::Unknown;

        // Espera a que los dos estén listos.
        let mut ready = (false, false);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(ready.0 && ready.1) {
            assert!(Instant::now() < deadline, "no se conectaron al servidor");
            if let Ok(Event::Ready { .. }) = sa.events.try_recv() { ready.0 = true; }
            if let Ok(Event::Ready { .. }) = sb.events.try_recv() { ready.1 = true; }
            std::thread::sleep(Duration::from_millis(20));
        }

        let step = |a: &mut Call, b: &mut Call, ida: &Identity, idb: &Identity| -> Vec<(Channel, Vec<u8>)> {
            let cxa = Context { identity: ida, signal: &sa, my_name: "Alejandro", refuse_all: false, trust: &never };
            let cxb = Context { identity: idb, signal: &sb, my_name: "Mamá", refuse_all: false, trust: &never };
            while let Ok(e) = sa.events.try_recv() { a.on_signal(&cxa, &e); }
            while let Ok(e) = sb.events.try_recv() { b.on_signal(&cxb, &e); }
            a.poll_session();
            let got = b.poll_session();
            a.tick(&cxa);
            b.tick(&cxb);
            std::thread::sleep(Duration::from_millis(5));
            got
        };
        let wait = |a: &mut Call, b: &mut Call, what: &str, done: &dyn Fn(&Call, &Call) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done(a, b) {
                assert!(Instant::now() < deadline, "no se llegó a: {what} (a: {:?}, b: {:?})", a.outcome, b.outcome);
                step(a, b, &ida.lock().unwrap(), &idb.lock().unwrap());
            }
        };

        {
            let id = ida.lock().unwrap();
            a.call(&Context { identity: &id, signal: &sa, my_name: "Alejandro", refuse_all: false, trust: &never }, "900000002");
        }
        wait(&mut a, &mut b, "petición entrante", &|_, b| matches!(b.state, State::Incoming { .. }));
        if let State::Incoming { remote, .. } = &b.state {
            assert_eq!(remote.code, "900000001");
            assert_eq!(remote.name, "Alejandro");
        }
        {
            let id = idb.lock().unwrap();
            b.accept(&Context { identity: &id, signal: &sb, my_name: "Mamá", refuse_all: false, trust: &never }, Permissions { control: true, clipboard: false, audio: false, keys: true }, None);
        }
        wait(&mut a, &mut b, "sesión en marcha", &|a, b| matches!(a.state, State::Live { .. }) && matches!(b.state, State::Live { .. }));
        // Los permisos del ayudado (b) llegan al que ayuda por el gancho de la sesión.
        wait(&mut a, &mut b, "permisos del ayudado", &|a, _| a.io.as_ref().and_then(|io| io.remote_perms()) == Some(Permissions { control: true, clipboard: false, audio: false, keys: true }));
        // Y si los cambia a mitad, también.
        b.set_perms(Permissions { control: false, clipboard: false, audio: false, keys: false });
        wait(&mut a, &mut b, "permisos cambiados", &|a, _| a.io.as_ref().and_then(|io| io.remote_perms()) == Some(Permissions { control: false, clipboard: false, audio: false, keys: false }));

        // Llega imagen al que ayuda (b comparte su pantalla).
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < deadline, "no llegó imagen");
            step(&mut a, &mut b, &ida.lock().unwrap(), &idb.lock().unwrap());
            if let State::Live { media: Media::Viewing(v), .. } = &a.state {
                let shown = v.shown.lock().unwrap();
                if let Some(f) = &shown.frame {
                    assert!(f.width > 0 && f.pixels.len() == f.width * f.height * 4);
                    break;
                }
            }
        }

        a.send(Channel::Ctl, b"hola".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "no llegaron los datos");
            let got = step(&mut a, &mut b, &ida.lock().unwrap(), &idb.lock().unwrap());
            if got.contains(&(Channel::Ctl, b"hola".to_vec())) { break; }
        }

        {
            let id = ida.lock().unwrap();
            a.hang_up(&Context { identity: &id, signal: &sa, my_name: "Alejandro", refuse_all: false, trust: &never });
        }
        wait(&mut a, &mut b, "fin de la sesión", &|_, b| b.is_idle());
        assert!(matches!(b.outcome, Some(Outcome::Ended { by_me: false, .. })), "{:?}", b.outcome);
        assert_eq!(b.finished.len(), 1);
    }

    /// Un PC de mentira, sin ventana, para probar la app de verdad en otro PC. Sigue el
    /// guion del archivo `REFLEX_DESK_GUION`, una orden por línea:
    /// - `llama 123456789`: pide entrar y espera a tener el control (hasta 3 min).
    /// - `recibe`: espera una llamada y la acepta. No aplica el ratón ni el teclado que
    ///   le llegan: los apunta.
    /// - `mudo`: deja de tratar lo que llega (ni suena ni se copia aquí); `pico` dice cuánto
    ///   sonido ha llegado y `tono 3` manda 3 segundos de un pitido.
    /// - `aprieta 38` y `levanta 38`: una tecla mantenida.
    /// - `espera 1.5`, `mueve 0.5 0.5`, `clic`, `pulsa`, `suelta`, `rueda -120`, `tecla 27` (en hexadecimal;
    ///   `e53` si es extendida; varias juntas con `+`), `copia texto`, `foto x.png`.
    /// - `teclas no`: los atajos del sistema se quedan en el PC de quien controla; `teclas si`, en este.
    #[test]
    #[ignore]
    fn pc_de_mentira() {
        use crate::input::{InputEvent, MouseButton};
        let script = std::fs::read_to_string(std::env::var("REFLEX_DESK_GUION").unwrap()).unwrap();
        let calls = script.contains("llama");
        let code = if calls { "900000003" } else { "900000004" };
        let id = Arc::new(Mutex::new(Identity::from_seed(code, [code.as_bytes()[8]; 32])));
        let signal = SignalClient::start(id.clone(), || {});
        let mut c = Call::new(Arc::new(|| {}));
        let trust = |_: &str, _: &str| Trust::Unknown;
        let mut seen_perms = None;
        let meter = std::cell::RefCell::new(crate::sound::Meter::new());
        let mut step = |c: &mut Call, ready: &mut bool| {
            let id = id.lock().unwrap();
            let cx = Context { identity: &id, signal: &signal, my_name: "PC de mentira", refuse_all: false, trust: &trust };
            while let Ok(e) = signal.events.try_recv() {
                *ready |= matches!(e, Event::Ready { .. });
                c.on_signal(&cx, &e);
            }
            for (ch, d) in c.poll_session() {
                if ch == Channel::Pos && meter.borrow_mut().hear(&d) {
                    continue;
                }
                match InputEvent::decode(&d) {
                    Some(e) => println!("LLEGA {e:?}"),
                    None => println!("LLEGA {}", String::from_utf8_lossy(&d)),
                }
            }
            c.tick(&cx);
            let perms = c.io.as_ref().and_then(|io| io.remote_perms());
            if perms != seen_perms {
                println!("PERMISOS {perms:?}");
                seen_perms = perms;
            }
            std::thread::sleep(Duration::from_millis(4));
        };
        let mut ready = false;
        while !ready {
            step(&mut c, &mut ready);
        }
        let mut seq = 0;
        for line in script.lines() {
            let (cmd, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            println!("> {line}");
            let mut pause = 0.05;
            let send = |c: &Call, e: InputEvent| c.send(e.channel(), e.encode());
            match cmd {
                "llama" | "recibe" => {
                    let end = Instant::now() + Duration::from_secs(180);
                    if calls {
                        let id = id.lock().unwrap();
                        c.call(&Context { identity: &id, signal: &signal, my_name: "PC de mentira", refuse_all: false, trust: &trust }, rest);
                    }
                    let mut hooked = true;
                    loop {
                        assert!(Instant::now() < end, "sin conexión: {:?}", c.outcome);
                        step(&mut c, &mut ready);
                        let all = Permissions { control: true, clipboard: true, audio: true, keys: true };
                        if matches!(c.state, State::Incoming { .. }) {
                            let id = id.lock().unwrap();
                            c.accept(&Context { identity: &id, signal: &signal, my_name: "PC de mentira", refuse_all: false, trust: &trust }, all, None);
                        }
                        let live = matches!(c.state, State::Live { .. });
                        if live && !calls {
                            if let State::Live { session, .. } = &mut c.state {
                                if std::mem::take(&mut hooked) {
                                    session.set_hook(None);
                                    #[cfg(target_os = "linux")]
                                    std::mem::forget(crate::linux::portal::Share::start());
                                }
                            }
                            for _ in 0..100 {
                                step(&mut c, &mut ready);
                            }
                            c.send(Channel::Ctl, crate::session_io::encode_perms(all));
                            break;
                        }
                        if live && c.io.as_ref().and_then(|io| io.remote_perms()).is_some_and(|p| p.control) {
                            break;
                        }
                    }
                }
                "teclas" => {
                    let p = Permissions { control: true, clipboard: true, audio: true, keys: rest == "si" };
                    c.send(Channel::Ctl, crate::session_io::encode_perms(p));
                }
                "mudo" => {
                    if let State::Live { session, .. } = &c.state {
                        session.set_hook(None);
                    }
                }
                "pico" => {
                    let mut m = meter.borrow_mut();
                    println!("SONIDO {} bloques, pico {:.3}", m.blocks, m.peak);
                    (m.blocks, m.peak) = (0, 0.0);
                }
                "tono" => {
                    let start = Instant::now();
                    for i in 0..(rest.parse::<f32>().unwrap() * 50.0) as u32 {
                        while start.elapsed() < Duration::from_millis(20) * i {
                            step(&mut c, &mut ready);
                        }
                        let block = meter.borrow_mut().tone();
                        c.send(Channel::Pos, block);
                    }
                }
                "espera" => pause = rest.parse().unwrap(),
                "mueve" => {
                    let (x, y) = rest.split_once(' ').unwrap();
                    seq += 1;
                    send(&c, InputEvent::Move { x: x.parse().unwrap(), y: y.parse().unwrap(), seq });
                }
                "clic" => [true, false].into_iter().for_each(|down| send(&c, InputEvent::Button { button: MouseButton::Left, down })),
                b @ ("pulsa" | "suelta") => send(&c, InputEvent::Button { button: MouseButton::Left, down: b == "pulsa" }),
                "rueda" => send(&c, InputEvent::Wheel { dx: 0, dy: rest.parse().unwrap() }),
                "tecla" => {
                    let keys: Vec<(u16, bool)> = rest.split('+').map(|k| (u16::from_str_radix(k.trim_start_matches('e'), 16).unwrap(), k.starts_with('e'))).collect();
                    keys.iter().for_each(|&(sc, extended)| send(&c, InputEvent::Key { sc, extended, down: true }));
                    keys.iter().rev().for_each(|&(sc, extended)| send(&c, InputEvent::Key { sc, extended, down: false }));
                }
                b @ ("aprieta" | "levanta") => {
                    let (sc, extended) = (u16::from_str_radix(rest.trim_start_matches('e'), 16).unwrap(), rest.starts_with('e'));
                    send(&c, InputEvent::Key { sc, extended, down: b == "aprieta" });
                }
                "copia" => crate::clipboard::encode(7, rest).into_iter().for_each(|m| c.send(Channel::Ctl, m)),
                "foto" => {
                    let State::Live { media: Media::Viewing(v), .. } = &c.state else { panic!("sin imagen") };
                    let shown = v.shown.lock().unwrap();
                    let f = shown.frame.as_ref().expect("no ha llegado ninguna imagen");
                    image::save_buffer(rest, &f.pixels, f.width as u32, f.height as u32, image::ColorType::Rgba8).unwrap();
                    println!("FOTO {} de {}x{}", shown.seq, f.width, f.height);
                }
                "" => {}
                other => panic!("no conozco «{other}»"),
            }
            let end = Instant::now() + Duration::from_secs_f32(pause);
            while Instant::now() < end {
                step(&mut c, &mut ready);
            }
        }
        let id = id.lock().unwrap();
        c.hang_up(&Context { identity: &id, signal: &signal, my_name: "PC de mentira", refuse_all: false, trust: &trust });
        std::thread::sleep(Duration::from_millis(500));
    }
}
