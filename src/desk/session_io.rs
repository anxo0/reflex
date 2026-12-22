//! Lo que viaja por los canales de datos durante una sesión y se atiende en el hilo
//! de red (ver [`DataHook`]), para que siga funcionando con la ventana minimizada:
//!
//! - En el PC ayudado: aplicar ratón y teclado (si el permiso lo deja), escribir el
//!   portapapeles que llega y avisar al otro lado de los permisos que da.
//! - En el PC que ayuda: recibir los permisos y los avisos («ventana de administrador»).
//! - En los dos: mandar lo que se copia aquí, si el portapapeles está permitido.
//!
//! Mensajes de `ctl`: JSON con `t` (`perm`, `clip`) o con `in` (entrada y avisos de
//! entrada, ver `input.rs`). Los permisos solo los decide el ayudado: el ayudado
//! ignora cualquier `perm` que le llegue.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::call::{Permissions, Role};
use crate::capture::Monitor;
use crate::clipboard::{self, ClipboardEvent, ClipboardSync, Reassembler};
use crate::input::{InputEvent, InputNotice};
use crate::input_inject::Injector;
use crate::rtc::{Channel, DataHook};

/// Estado compartido entre la interfaz y el hilo de la sesión.
#[derive(Default)]
pub struct Shared {
    /// Permisos que da este PC (solo cuentan en el ayudado).
    control: AtomicBool,
    clipboard: AtomicBool,
    /// Lo que el otro PC nos deja hacer (solo en el que ayuda).
    remote: Mutex<Option<Permissions>>,
    /// Avisos para la interfaz.
    notices: Mutex<Vec<String>>,
    /// Ayudado: el monitor que se envía (el ratón que llega se aplica sobre él).
    monitor: Mutex<Option<Monitor>>,
    /// Ayudado: pantalla que ha pedido el otro PC y aún no se ha cambiado.
    switch_to: Mutex<Option<usize>>,
    /// Que ayuda: las pantallas del otro PC y cuál se ve.
    screens: Mutex<Option<Screens>>,
}

/// Pantallas del PC ayudado, para elegir cuál se ve.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Screens {
    pub list: Vec<ScreenInfo>,
    pub current: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScreenInfo {
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ScreensMessage {
    t: String,
    screens: Screens,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ChooseMessage {
    t: String,
    i: usize,
}

const SCREENS_TAG: &str = "screens";
const CHOOSE_TAG: &str = "screen";

/// Lista de pantallas de este PC, en el orden de `capture::monitors()`.
pub fn local_screens(current: &Monitor) -> Screens {
    let mons = crate::capture::monitors();
    let current = mons.iter().position(|m| m == current).unwrap_or(0);
    Screens { list: mons.iter().map(|m| ScreenInfo { width: m.width, height: m.height, primary: m.primary }).collect(), current }
}

pub fn encode_choose(i: usize) -> Vec<u8> {
    serde_json::to_vec(&ChooseMessage { t: CHOOSE_TAG.into(), i }).unwrap_or_default()
}

fn decode_choose(bytes: &[u8]) -> Option<usize> {
    let m: ChooseMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == CHOOSE_TAG).then_some(m.i)
}

fn encode_screens(s: &Screens) -> Vec<u8> {
    serde_json::to_vec(&ScreensMessage { t: SCREENS_TAG.into(), screens: s.clone() }).unwrap_or_default()
}

fn decode_screens(bytes: &[u8]) -> Option<Screens> {
    let m: ScreensMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == SCREENS_TAG && m.screens.current < m.screens.list.len().max(1)).then_some(m.screens)
}

impl Shared {
    pub fn new(perms: Permissions) -> Arc<Self> {
        let s = Self::default();
        s.control.store(perms.control, Ordering::Relaxed);
        s.clipboard.store(perms.clipboard, Ordering::Relaxed);
        Arc::new(s)
    }

    pub fn set_perms(&self, p: Permissions) {
        self.control.store(p.control, Ordering::Relaxed);
        self.clipboard.store(p.clipboard, Ordering::Relaxed);
    }

    pub fn remote_perms(&self) -> Option<Permissions> {
        *self.remote.lock().unwrap()
    }

    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.lock().unwrap())
    }

    pub fn monitor(&self) -> Option<Monitor> {
        self.monitor.lock().unwrap().clone()
    }

    pub fn set_monitor(&self, m: Option<Monitor>) {
        *self.monitor.lock().unwrap() = m;
    }

    /// Ayudado: la pantalla que ha pedido el otro PC, si hay una pendiente.
    pub fn take_switch(&self) -> Option<usize> {
        self.switch_to.lock().unwrap().take()
    }

    /// Que ayuda: las pantallas del otro PC, si ya las ha mandado.
    pub fn screens(&self) -> Option<Screens> {
        self.screens.lock().unwrap().clone()
    }

    fn notice(&self, text: impl Into<String>) {
        self.notices.lock().unwrap().push(text.into());
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PermMessage {
    t: String,
    control: bool,
    clipboard: bool,
}

const PERM_TAG: &str = "perm";

pub fn encode_perms(p: Permissions) -> Vec<u8> {
    serde_json::to_vec(&PermMessage { t: PERM_TAG.into(), control: p.control, clipboard: p.clipboard }).unwrap_or_default()
}

pub fn decode_perms(bytes: &[u8]) -> Option<Permissions> {
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let m: PermMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == PERM_TAG).then_some(Permissions { control: m.control, clipboard: m.clipboard })
}

pub struct SessionIo {
    role: Role,
    shared: Arc<Shared>,
    injector: Option<Injector>,
    clip: Option<Arc<ClipboardSync>>,
    reasm: Reassembler,
    /// Permisos que se anunciaron por última vez (ayudado).
    announced: Option<Permissions>,
    /// Cuándo se anunciaron por última vez: se repiten cada 2 s porque el primer
    /// aviso puede salir antes de que el canal de datos esté abierto y perderse.
    announced_at: Instant,
    last_injector_tick: Instant,
}

impl SessionIo {
    /// `monitor`: el que se está enviando (solo en el ayudado). `send` manda por la
    /// sesión desde cualquier hilo.
    pub fn new(role: Role, shared: Arc<Shared>, send: impl Fn(Channel, Vec<u8>) + Send + Sync + Clone + 'static) -> Self {
        let next_id = Arc::new(AtomicU32::new(0));
        let notices = shared.clone();
        let enabled = role == Role::Helped && shared.clipboard.load(Ordering::Relaxed);
        let clip = match ClipboardSync::start(enabled, move |ev| match ev {
            ClipboardEvent::Text(t) => {
                let id = next_id.fetch_add(1, Ordering::Relaxed);
                for m in clipboard::encode(id, &t) {
                    send(Channel::Ctl, m);
                }
            }
            ClipboardEvent::TooBig { .. } => notices.notice("Lo que has copiado es demasiado grande para pasarlo al otro PC (más de 1 MB)."),
        }) {
            Ok(c) => Some(Arc::new(c)),
            Err(e) => {
                crate::logs::log(format!("Portapapeles: no se pudo arrancar ({e})"));
                None
            }
        };
        let injector = (role == Role::Helped).then(|| {
            let mut i = Injector::new();
            i.set_enabled(shared.control.load(Ordering::Relaxed));
            i
        });
        Self { role, shared, injector, clip, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now() }
    }

    fn perms(&self) -> Permissions {
        Permissions { control: self.shared.control.load(Ordering::Relaxed), clipboard: self.shared.clipboard.load(Ordering::Relaxed) }
    }
}

impl DataHook for SessionIo {
    fn on_data(&mut self, ch: Channel, data: &[u8], reply: &mut Vec<(Channel, Vec<u8>)>) -> bool {
        if let Some(chunk) = clipboard::decode(data) {
            if let (Some(text), Some(sync)) = (self.reasm.push(chunk), &self.clip) {
                // Escribir puede tardar unos 150 ms si el portapapeles está ocupado.
                let sync = sync.clone();
                std::thread::spawn(move || {
                    if let Err(e) = sync.write_remote(&text) {
                        crate::logs::log(format!("Portapapeles: no se pudo escribir ({e})"));
                    }
                });
            }
            return true;
        }
        match self.role {
            Role::Helped => {
                if let Some(ev) = InputEvent::decode(data) {
                    if let (Some(inj), Some(m)) = (&mut self.injector, self.shared.monitor()) {
                        if let Some(notice) = inj.apply(&ev, &m) {
                            reply.push((notice.channel(), notice.encode()));
                        }
                    }
                    return true;
                }
                if let Some(i) = decode_choose(data) {
                    *self.shared.switch_to.lock().unwrap() = Some(i);
                    return true;
                }
                // Un ayudado no acepta permisos del otro lado.
                decode_perms(data).is_some()
            }
            Role::Helper => {
                if ch != Channel::Ctl {
                    return false;
                }
                if let Some(p) = decode_perms(data) {
                    *self.shared.remote.lock().unwrap() = Some(p);
                    if let Some(c) = &self.clip {
                        c.set_enabled(p.clipboard);
                    }
                    return true;
                }
                if let Some(s) = decode_screens(data) {
                    *self.shared.screens.lock().unwrap() = Some(s);
                    return true;
                }
                if let Some(n) = InputNotice::decode(data) {
                    self.shared.notice(n.message());
                    return true;
                }
                false
            }
        }
    }

    fn tick(&mut self, reply: &mut Vec<(Channel, Vec<u8>)>) {
        if self.role != Role::Helped {
            return;
        }
        let p = self.perms();
        if self.announced != Some(p) {
            self.announced = Some(p);
            if let Some(i) = &mut self.injector {
                i.set_enabled(p.control);
            }
            if let Some(c) = &self.clip {
                c.set_enabled(p.clipboard);
            }
            self.announced_at = Instant::now();
            reply.push((Channel::Ctl, encode_perms(p)));
        } else if self.announced_at.elapsed() >= Duration::from_secs(2) {
            self.announced_at = Instant::now();
            reply.push((Channel::Ctl, encode_perms(p)));
            // Las pantallas van con los permisos: si se conecta o quita una, llega sola.
            if let Some(m) = self.shared.monitor() {
                reply.push((Channel::Ctl, encode_screens(&local_screens(&m))));
            }
        }
        if self.last_injector_tick.elapsed() >= Duration::from_secs(1) {
            self.last_injector_tick = Instant::now();
            if let Some(i) = &mut self.injector {
                i.tick();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permisos_ida_y_vuelta() {
        let p = Permissions { control: false, clipboard: true };
        assert_eq!(decode_perms(&encode_perms(p)), Some(p));
        assert_eq!(decode_perms(br#"{"t":"clip","control":true,"clipboard":true}"#), None);
        assert_eq!(decode_perms(b"\x01\x02"), None);
    }

    #[test]
    fn el_ayudado_ignora_permisos_ajenos() {
        let shared = Shared::new(Permissions { control: false, clipboard: false });
        let mut io = SessionIo { role: Role::Helped, shared: shared.clone(), injector: None, clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now() };
        let mut reply = Vec::new();
        assert!(io.on_data(Channel::Ctl, &encode_perms(Permissions { control: true, clipboard: true }), &mut reply));
        assert_eq!(io.perms(), Permissions { control: false, clipboard: false });
        // Y anuncia los suyos en el primer tick.
        io.tick(&mut reply);
        assert_eq!(reply.len(), 1);
        assert_eq!(decode_perms(&reply[0].1), Some(Permissions { control: false, clipboard: false }));
    }

    #[test]
    fn el_que_ayuda_apunta_los_permisos() {
        let shared = Shared::new(Permissions { control: true, clipboard: true });
        let mut io = SessionIo { role: Role::Helper, shared: shared.clone(), injector: None, clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now() };
        let mut reply = Vec::new();
        assert!(io.on_data(Channel::Ctl, &encode_perms(Permissions { control: false, clipboard: true }), &mut reply));
        assert_eq!(shared.remote_perms(), Some(Permissions { control: false, clipboard: true }));
        assert!(!io.on_data(Channel::Ctl, b"hola", &mut reply));
    }
}
