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
    /// Sesiones que han terminado y aún no se han apuntado en el historial.
    pub finished: Vec<Finished>,
    /// Lo que el ayudado nos deja hacer (solo en el que ayuda, cuando llega su aviso).
    pub remote_perms: Option<Permissions>,
    /// Avisos sueltos para la interfaz («el texto copiado es demasiado grande»).
    pub notices: Vec<String>,
    clip: Option<ClipLink>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Portapapeles compartido de la sesión en marcha.
struct ClipLink {
    sync: Arc<crate::clipboard::ClipboardSync>,
    rx: std::sync::mpsc::Receiver<crate::clipboard::ClipboardEvent>,
    reasm: crate::clipboard::Reassembler,
    next_id: u32,
}

/// Mensaje de control del ayudado: qué permisos da. Va por `ctl` en JSON con `t`.
#[derive(serde::Serialize, serde::Deserialize)]
struct PermMessage {
    t: String,
    control: bool,
    clipboard: bool,
}

const PERM_TAG: &str = "perm";

fn encode_perms(p: Permissions) -> Vec<u8> {
    serde_json::to_vec(&PermMessage { t: PERM_TAG.into(), control: p.control, clipboard: p.clipboard }).unwrap_or_default()
}

fn decode_perms(bytes: &[u8]) -> Option<Permissions> {
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let m: PermMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == PERM_TAG).then_some(Permissions { control: m.control, clipboard: m.clipboard })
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
        Self { state: State::Idle, outcome: None, perms: Permissions { control: true, clipboard: true }, finished: Vec::new(), remote_perms: None, notices: Vec::new(), clip: None, wake }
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

    /// Este PC deja entrar al que llama.
    pub fn accept(&mut self, cx: &Context<'_>, perms: Permissions) {
        let State::Incoming { remote, offer, .. } = std::mem::replace(&mut self.state, State::Idle) else { return };
        self.perms = perms;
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
        self.perms = perms;
        if let State::Live { role: Role::Helped, session, .. } = &self.state {
            if let Some(c) = &self.clip {
                c.sync.set_enabled(perms.clipboard);
            }
            session.send(Channel::Ctl, encode_perms(perms));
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
                    self.outcome = Some(Outcome::Error("se perdió la conexión con el servidor".into()));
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
                let media = match &self.state {
                    State::Live { media, .. } => Some(media),
                    _ => None,
                };
                while let Ok(ev) = session.events.try_recv() {
                    match ev {
                        RtcEvent::Connected => connected = true,
                        RtcEvent::Data(ch, d) => {
                            if ch == Channel::Ctl {
                                if let Some(chunk) = crate::clipboard::decode(&d) {
                                    if let Some(c) = &mut self.clip {
                                        if let Some(text) = c.reasm.push(chunk) {
                                            // Escribir puede tardar unos 150 ms si está ocupado.
                                            let sync = c.sync.clone();
                                            std::thread::spawn(move || {
                                                if let Err(e) = sync.write_remote(&text) {
                                                    crate::logs::log(format!("Portapapeles: no se pudo escribir ({e})"));
                                                }
                                            });
                                        }
                                    }
                                    continue;
                                }
                                if let Some(p) = decode_perms(&d) {
                                    // Solo cuenta lo que dice el ayudado; el ayudado ignora esto.
                                    if matches!(self.state, State::Live { role: Role::Helper, .. }) {
                                        self.remote_perms = Some(p);
                                        if let Some(c) = &self.clip {
                                            c.sync.set_enabled(p.clipboard);
                                        }
                                    }
                                    continue;
                                }
                            }
                            data.push((ch, d));
                        }
                        RtcEvent::Video(v) => {
                            if let Some(Media::Viewing(viewer)) = media {
                                viewer.push(v);
                            }
                        }
                        RtcEvent::KeyframeRequested => {
                            if let Some(Media::Sending(sender)) = media {
                                sender.request_keyframe();
                            }
                        }
                        RtcEvent::Bitrate(bps) => {
                            if let Some(Media::Sending(sender)) = media {
                                sender.set_estimate(bps);
                            }
                        }
                        RtcEvent::Closed(r) => {
                            closed = Some(r);
                            break;
                        }
                    }
                }
                if let Some(Media::Viewing(viewer)) = media {
                    if viewer.take_keyframe_request() {
                        session.request_keyframe();
                    }
                }
            }
            _ => {
                self.clip = None;
                self.remote_perms = None;
                return data;
            }
        }
        if connected {
            if let State::Connecting { remote, role, session } = std::mem::replace(&mut self.state, State::Idle) {
                crate::logs::log(format!("Sesión en marcha con {} ({role:?})", remote.code));
                let media = match role {
                    Role::Helped => {
                        let monitor = crate::capture::monitors().into_iter().next();
                        match monitor {
                            Some(m) => Media::Sending(crate::stream::Sender::start(m, true, session.video_sink())),
                            None => {
                                crate::logs::log("Vídeo: no hay monitores");
                                let w = self.wake.clone();
                                Media::Viewing(crate::stream::Viewer::start(move || w()))
                            }
                        }
                    }
                    Role::Helper => {
                        let w = self.wake.clone();
                        Media::Viewing(crate::stream::Viewer::start(move || w()))
                    }
                };
                // Portapapeles: el ayudado lo enciende según su permiso; el que ayuda,
                // cuando llegue el aviso de permisos del otro lado.
                let enabled = role == Role::Helped && self.perms.clipboard;
                let (tx, rx) = std::sync::mpsc::channel();
                let w = self.wake.clone();
                match crate::clipboard::ClipboardSync::start(enabled, move |ev| {
                    let _ = tx.send(ev);
                    w();
                }) {
                    Ok(sync) => self.clip = Some(ClipLink { sync: Arc::new(sync), rx, reasm: Default::default(), next_id: 0 }),
                    Err(e) => crate::logs::log(format!("Portapapeles: no se pudo arrancar ({e})")),
                }
                self.remote_perms = None;
                if role == Role::Helped {
                    session.send(Channel::Ctl, encode_perms(self.perms));
                }
                self.state = State::Live { remote, role, session, since: Instant::now(), media };
            }
        }
        // Lo copiado aquí se manda al otro PC.
        if let (Some(c), State::Live { session, .. }) = (&mut self.clip, &self.state) {
            while let Ok(ev) = c.rx.try_recv() {
                match ev {
                    crate::clipboard::ClipboardEvent::Text(t) => {
                        for m in crate::clipboard::encode(c.next_id, &t) {
                            session.send(Channel::Ctl, m);
                        }
                        c.next_id = c.next_id.wrapping_add(1);
                    }
                    crate::clipboard::ClipboardEvent::TooBig { .. } => self.notices.push("Lo que has copiado es demasiado grande para pasarlo al otro PC (más de 1 MB).".into()),
                }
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
            self.clip = None;
            self.remote_perms = None;
        }
        data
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
    /// `server/` y `REFLEX_DESK_SERVER=ws://127.0.0.1:8787`:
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
            b.accept(&Context { identity: &id, signal: &sb, my_name: "Mamá", refuse_all: false, trust: &never }, Permissions { control: true, clipboard: false });
        }
        wait(&mut a, &mut b, "sesión en marcha", &|a, b| matches!(a.state, State::Live { .. }) && matches!(b.state, State::Live { .. }));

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
}
