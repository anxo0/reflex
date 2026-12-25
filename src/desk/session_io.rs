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
use crate::i18n::t as tr;
use crate::input::{InputEvent, InputNotice};
use crate::input_inject::Injector;
use crate::local_mouse::{self, Activity, MouseWatch, Turn};
use crate::health::INPUT;
use crate::rtc::{Channel, DataHook};

/// Estado compartido entre la interfaz y el hilo de la sesión.
#[derive(Default)]
pub struct Shared {
    /// Permisos que da este PC (solo cuentan en el ayudado).
    control: AtomicBool,
    clipboard: AtomicBool,
    audio: AtomicBool,
    /// Que ayuda: sonido del otro PC silenciado.
    mute: AtomicBool,
    /// Lo que el otro PC nos deja hacer (solo en el que ayuda).
    remote: Mutex<Option<Permissions>>,
    /// Avisos para la interfaz.
    notices: Mutex<Vec<String>>,
    /// Ayudado: el monitor que se envía (el ratón que llega se aplica sobre él).
    monitor: Mutex<Option<Monitor>>,
    /// Ayudado: por dónde se le pide otra pantalla al hilo de vídeo.
    video_switch: Mutex<Option<crate::stream::SwitchHandle>>,
    /// Ayudado: el otro PC pinta el puntero por su cuenta (ver `cursor.rs`).
    pub pointer_apart: Arc<AtomicBool>,
    /// Que ayuda: el puntero del otro PC, y cómo avisar a la ventana de que cambió.
    pub remote_pointer: Mutex<crate::cursor::Remote>,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Ayudado: nombres de las pantallas que ha dejado ver (`None`: todas, también las
    /// que se conecten después).
    allowed: Mutex<Option<Vec<String>>>,
    /// Ayudado: han cambiado las pantallas compartidas y hay que decírselo ya al otro PC.
    screens_changed: AtomicBool,
    /// Cambiar de pantalla y quitar el acceso no se pisan: si no, una pedida justo antes
    /// de quitarla podría llegar a verse.
    switching: Mutex<()>,
    /// Que ayuda: las pantallas del otro PC y cuál se ve.
    screens: Mutex<Option<Screens>>,
    /// Que ayuda: la pantalla que se veía y ya no se puede ver, y en la que está ahora.
    lost_screen: Mutex<Option<(usize, usize)>>,
    /// Ayudado: cuándo ha usado su ratón la persona de delante.
    pub person_mouse: Arc<Activity>,
    /// Que ayuda: la persona del otro PC está usando su ratón y el nuestro no hace nada.
    mouse_busy: AtomicBool,
    /// Juegos que atrapan el ratón (ver `game_mouse.rs`).
    pub game: crate::game_mouse::Game,
    /// Ayudado: la copia con permisos de administrador, si se han dado.
    admin: Mutex<Option<std::sync::Arc<crate::admin::AdminLink>>>,
    /// Ayudado: las apps a pantalla completa, que salen como una pantalla más.
    #[cfg(target_os = "macos")]
    spaces: Mutex<Spaces>,
}

/// Lo que se espera a que macOS llegue al escritorio pedido. Al volver de una app pasa de uno en
/// uno, y mientras tanto se marca el pedido y no los del camino.
#[cfg(target_os = "macos")]
const GOING: Duration = Duration::from_secs(8);

#[cfg(target_os = "macos")]
#[derive(Default)]
struct Spaces {
    numbers: crate::mac::spaces::Numbers,
    /// Los escritorios la última vez que se miró.
    seen: Vec<crate::mac::spaces::Space>,
    /// Las que se han mandado, detrás de las pantallas y en este orden.
    sent: Vec<crate::mac::spaces::Space>,
    /// Al que se está pasando: la lista ya sale con él marcado.
    going: Option<(u64, Instant)>,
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
    /// Su número en ese PC, desde 1: si solo se comparte la 2, sigue siendo la 2. Las
    /// versiones que no lo mandan (0) se numeran por orden.
    #[serde(default)]
    pub n: usize,
}

impl Screens {
    /// Número que se enseña de la pantalla que está en la posición `i`.
    pub fn number(&self, i: usize) -> usize {
        self.list.get(i).map(|s| s.n).filter(|n| *n > 0).unwrap_or(i + 1)
    }
}

/// De las pantallas de este PC, las que se pueden enseñar, con su número.
fn allowed_of(all: Vec<Monitor>, allowed: Option<&[String]>) -> Vec<(usize, Monitor)> {
    all.into_iter().enumerate().map(|(i, m)| (i + 1, m)).filter(|(_, m)| allowed.is_none_or(|a| a.contains(&m.name))).collect()
}

/// Lo compartido tras dar o quitar `name`. `None` si no se puede: no existe o es la última
/// que queda. Con todas compartidas vuelve a «todas», también las que se conecten después.
fn change_allowed(all: &[Monitor], allowed: Option<&[String]>, name: &str, on: bool) -> Option<Option<Vec<String>>> {
    if !all.iter().any(|m| m.name == name) {
        return None;
    }
    let names: Vec<String> = all.iter().map(|m| &m.name).filter(|n| if *n == name { on } else { allowed.is_none_or(|a| a.contains(n)) }).cloned().collect();
    match names.len() {
        0 => None,
        n if n == all.len() => Some(None),
        _ => Some(Some(names)),
    }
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

/// Lista para el otro PC: solo salen las pantallas que puede ver.
fn screens_of(list: &[(usize, Monitor)], current: &Monitor) -> Screens {
    Screens {
        list: list.iter().map(|(n, m)| ScreenInfo { width: m.width, height: m.height, primary: m.primary, n: *n }).collect(),
        current: list.iter().position(|(_, m)| m == current).unwrap_or(0),
    }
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
        s.audio.store(perms.audio, Ordering::Relaxed);
        Arc::new(s)
    }

    pub fn set_perms(&self, p: Permissions) {
        self.control.store(p.control, Ordering::Relaxed);
        self.clipboard.store(p.clipboard, Ordering::Relaxed);
        self.audio.store(p.audio, Ordering::Relaxed);
    }

    pub fn remote_perms(&self) -> Option<Permissions> {
        *self.remote.lock().unwrap()
    }

    /// Que ayuda: si el ratón lo tiene ahora la persona del otro PC.
    pub fn mouse_busy(&self) -> bool {
        self.mouse_busy.load(Ordering::Relaxed)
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
    /// Que ayuda: marca ya la pantalla pedida, sin esperar a que el otro PC lo confirme.
    pub fn mark_screen(&self, i: usize) {
        if let Some(s) = self.screens.lock().unwrap().as_mut() {
            if i < s.list.len() {
                s.current = i;
            }
        }
    }

    /// Ayudado: enlaza con el hilo de vídeo para cambiar de pantalla al momento.
    pub fn set_video_switch(&self, h: crate::stream::SwitchHandle) {
        *self.video_switch.lock().unwrap() = Some(h);
    }

    /// Ayudado: qué pantallas deja ver (`None`: todas).
    pub fn set_allowed(&self, names: Option<Vec<String>>) {
        *self.allowed.lock().unwrap() = names;
    }

    /// Ayudado: las pantallas de este PC, con su número y si el otro las puede ver.
    pub fn shared_screens(&self) -> Vec<(usize, Monitor, bool)> {
        let allowed = self.allowed.lock().unwrap().clone();
        crate::capture::monitors().into_iter().enumerate().map(|(i, m)| (i + 1, allowed.as_ref().is_none_or(|a| a.contains(&m.name)), m)).map(|(n, on, m)| (n, m, on)).collect()
    }

    /// Ayudado: da o quita el acceso a una pantalla en plena conexión. Si se quita la que
    /// está viendo el otro PC, pasa al momento a la principal (o a la primera que quede).
    /// La última no se puede quitar: devuelve si se ha hecho.
    pub fn share_screen(&self, name: &str, on: bool) -> bool {
        self.share_screen_in(crate::capture::monitors(), name, on)
    }

    fn share_screen_in(&self, all: Vec<Monitor>, name: &str, on: bool) -> bool {
        let _guard = self.switching.lock().unwrap();
        let Some(names) = change_allowed(&all, self.allowed.lock().unwrap().as_deref(), name, on) else { return false };
        // En Linux solo se ven las concedidas: «todas» no puede incluir una que se quitó antes.
        #[cfg(all(target_os = "linux", not(test)))]
        let names = names.or_else(|| crate::linux::portal::desktop_monitors().iter().any(|d| all.iter().all(|m| m.name != d.name)).then(|| all.iter().map(|m| m.name.clone()).collect()));
        *self.allowed.lock().unwrap() = names;
        crate::logs::log(format!("Pantallas: se {} una durante la conexión", if on { "comparte" } else { "deja de compartir" }));
        self.keep_allowed(&all);
        self.screens_changed.store(true, Ordering::Release);
        true
    }

    /// Ayudado: las pantallas que el otro PC puede ver ahora mismo.
    pub fn allowed_monitors(&self) -> Vec<(usize, Monitor)> {
        allowed_of(crate::capture::monitors(), self.allowed.lock().unwrap().as_deref())
    }

    /// Ayudado: el otro PC pide la pantalla `i` de las que puede ver. Se aplica desde el
    /// hilo de red, sin esperar a que la ventana se repinte (minimizada puede no hacerlo).
    fn switch_screen(&self, i: usize) {
        let _guard = self.switching.lock().unwrap();
        #[cfg(target_os = "macos")]
        let i = self.choose_space(i);
        let Some((n, m)) = self.allowed_monitors().get(i).cloned() else { return };
        if self.monitor().as_ref() != Some(&m) {
            self.show(n, m);
        }
    }

    /// Ayudado: la lista de pantallas para el otro PC, si ve `m`.
    fn screens_message(&self, m: &Monitor) -> Vec<u8> {
        let list = self.allowed_monitors();
        #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
        let mut screens = screens_of(&list, m);
        #[cfg(target_os = "macos")]
        self.add_spaces(&list, m, &mut screens);
        encode_screens(&screens)
    }

    /// Las apps a pantalla completa de las pantallas que se comparten. Pasar a una cambia lo
    /// que ve la persona de este Mac: solo salen si el otro puede usar el ratón y el teclado.
    #[cfg(target_os = "macos")]
    fn add_spaces(&self, list: &[(usize, Monitor)], m: &Monitor, screens: &mut Screens) {
        let mut s = self.spaces.lock().unwrap();
        s.sent.clear();
        if !self.control.load(Ordering::Relaxed) {
            return;
        }
        let all = crate::capture::monitors();
        let spaces = crate::mac::spaces::list(&all);
        let going = s.going.filter(|(id, since)| since.elapsed() < GOING && spaces.iter().any(|x| x.id == *id && !x.shown));
        s.going = going;
        let going = going.map(|g| g.0);
        for (n, space) in s.numbers.update(&spaces, all.len()) {
            let Some((_, on)) = list.iter().find(|(_, x)| crate::capture::display_id(x) == Some(space.display)) else { continue };
            if on == m && going.map_or(space.shown, |id| id == space.id) {
                screens.current = screens.list.len();
            }
            screens.list.push(ScreenInfo { width: on.width, height: on.height, primary: false, n });
            s.sent.push(space);
        }
        s.seen = spaces;
    }

    /// El otro PC pide la `i` de la lista que se le mandó. Si es una app a pantalla completa,
    /// se pasa a ella; si es una pantalla que está con una, a su escritorio. Devuelve la
    /// pantalla que hay que enseñar.
    #[cfg(target_os = "macos")]
    fn choose_space(&self, i: usize) -> usize {
        let list = self.allowed_monitors();
        let mut s = self.spaces.lock().unwrap();
        if !self.control.load(Ordering::Relaxed) {
            return i;
        }
        let spaces = crate::mac::spaces::list(&crate::capture::monitors());
        let (to, i) = match i.checked_sub(list.len()) {
            Some(full) => {
                let Some(space) = s.sent.get(full) else { return i };
                let Some(on) = list.iter().position(|(_, m)| crate::capture::display_id(m) == Some(space.display)) else { return i };
                (Some(space.id), on)
            }
            None => {
                let display = list.get(i).and_then(|(_, m)| crate::capture::display_id(m));
                let in_app = spaces.iter().any(|x| Some(x.display) == display && x.shown && x.app.is_some());
                (display.filter(|_| in_app).and_then(|d| crate::mac::spaces::desktop_of(&spaces, d)), i)
            }
        };
        if let Some(to) = to {
            crate::logs::log("Pantallas: se pasa a otra app a pantalla completa o al escritorio");
            s.going = Some((to, Instant::now()));
            crate::mac::spaces::go(to);
        }
        i
    }

    /// Si se ha abierto o cerrado una app a pantalla completa, o se ha pasado a otra.
    #[cfg(target_os = "macos")]
    fn check_spaces(&self) {
        if !self.control.load(Ordering::Relaxed) {
            return;
        }
        let mut s = self.spaces.lock().unwrap();
        // Si no ha llegado a donde iba, se dice dónde está de verdad.
        let late = s.going.take_if(|(_, since)| since.elapsed() >= GOING).is_some();
        if late || s.seen != crate::mac::spaces::list(&crate::capture::monitors()) {
            self.screens_changed.store(true, Ordering::Release);
        }
    }

    fn show(&self, n: usize, m: Monitor) {
        crate::logs::log(format!("Vídeo: se cambia a la pantalla {n} ({}x{})", m.width, m.height));
        self.set_monitor(Some(m.clone()));
        crate::overlay::place_frame(&m);
        self.switch_video(crate::stream::Switch::To(m));
    }

    fn switch_video(&self, s: crate::stream::Switch) {
        if let Some(h) = self.video_switch.lock().unwrap().as_ref() {
            *h.lock().unwrap() = Some(s);
        }
    }

    /// Ayudado: si la pantalla que se enseña se ha desconectado o se ha movido, se pasa a
    /// otra permitida. En su sitio puede haber quedado una que no se quería enseñar; si
    /// no queda ninguna permitida, no se manda imagen.
    fn check_screen(&self) {
        let _guard = self.switching.lock().unwrap();
        self.keep_allowed(&crate::capture::monitors());
    }

    fn keep_allowed(&self, all: &[Monitor]) {
        let list = allowed_of(all.to_vec(), self.allowed.lock().unwrap().as_deref());
        let now = self.monitor();
        if now.as_ref().is_some_and(|m| list.iter().any(|(_, x)| x == m)) {
            return;
        }
        let same = now.as_ref().and_then(|m| list.iter().find(|(_, x)| x.name == m.name));
        if let Some((n, m)) = same.or(list.iter().find(|(_, m)| m.primary)).or(list.first()).cloned() {
            self.show(n, m);
        } else if now.is_some() && self.allowed.lock().unwrap().is_some() {
            self.set_monitor(None);
            self.switch_video(crate::stream::Switch::Pause);
        }
    }

    /// Que ayuda: las pantallas del otro PC, si ya las ha mandado.
    pub fn screens(&self) -> Option<Screens> {
        // Solo en depuración: `REFLEX_DESK_PANTALLAS=3` finge que el otro PC tiene 3,
        // para ver el selector en un PC con un solo monitor.
        if cfg!(debug_assertions) {
            if let Some(n) = std::env::var("REFLEX_DESK_PANTALLAS").ok().and_then(|v| v.parse::<usize>().ok()) {
                let mut g = self.screens.lock().unwrap();
                let s = g.get_or_insert_with(|| Screens { list: Vec::new(), current: 0 });
                if s.list.len() != n {
                    s.list = (0..n).map(|i| ScreenInfo { width: 1920, height: 1080, primary: i == 0, n: i + 1 }).collect();
                }
                return Some(s.clone());
            }
        }
        self.screens.lock().unwrap().clone()
    }

    /// Que ayuda: apunta la lista que manda el otro PC. Si la que se veía ya no está, se
    /// deja dicho para avisar.
    fn update_screens(&self, new: Screens) {
        let mut g = self.screens.lock().unwrap();
        if let Some(old) = g.as_ref().filter(|o| o.current < o.list.len()) {
            let gone = old.number(old.current);
            if !new.list.is_empty() && (0..new.list.len()).all(|i| new.number(i) != gone) {
                *self.lost_screen.lock().unwrap() = Some((gone, new.number(new.current)));
            }
        }
        *g = Some(new);
    }

    pub fn take_lost_screen(&self) -> Option<(usize, usize)> {
        self.lost_screen.lock().unwrap().take()
    }

    /// Que ayuda: si se quiere oír el sonido del otro PC.
    pub fn listening(&self) -> bool {
        !self.mute.load(Ordering::Relaxed)
    }

    pub fn set_listening(&self, on: bool) {
        self.mute.store(!on, Ordering::Relaxed);
    }

    /// Ayudado: la copia con permisos de administrador.
    pub fn admin(&self) -> Option<std::sync::Arc<crate::admin::AdminLink>> {
        self.admin.lock().unwrap().clone()
    }

    /// Ayudado: pide los permisos de administrador (sale el aviso de Windows).
    pub fn request_admin(&self) {
        let mut a = self.admin.lock().unwrap();
        if a.as_ref().is_none_or(|l| matches!(l.state(), crate::admin::AdminState::Refused | crate::admin::AdminState::Closed)) {
            *a = Some(crate::admin::AdminLink::start());
        }
    }

    /// Ayudado: los permisos que ya se pidieron al aceptar la conexión.
    pub fn set_admin(&self, link: Arc<crate::admin::AdminLink>) {
        *self.admin.lock().unwrap() = Some(link);
    }

    /// Ayudado: quita los permisos de administrador.
    pub fn drop_admin(&self) {
        if let Some(a) = self.admin.lock().unwrap().take() {
            a.close();
        }
    }

    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self.wake.lock().unwrap() = Some(wake);
    }

    pub fn notice(&self, text: impl Into<String>) {
        self.notices.lock().unwrap().push(text.into());
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PermMessage {
    t: String,
    control: bool,
    clipboard: bool,
    /// Las versiones que no lo mandan no tienen sonido.
    #[serde(default)]
    audio: bool,
}

const PERM_TAG: &str = "perm";

pub fn encode_perms(p: Permissions) -> Vec<u8> {
    serde_json::to_vec(&PermMessage { t: PERM_TAG.into(), control: p.control, clipboard: p.clipboard, audio: p.audio }).unwrap_or_default()
}

pub fn decode_perms(bytes: &[u8]) -> Option<Permissions> {
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let m: PermMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == PERM_TAG).then_some(Permissions { control: m.control, clipboard: m.clipboard, audio: m.audio })
}

pub struct SessionIo {
    role: Role,
    shared: Arc<Shared>,
    injector: Option<Injector>,
    /// Ayudado: vigila el ratón de la persona, y de quién es el turno.
    _watch: Option<MouseWatch>,
    turn: Turn,
    clip: Option<Arc<ClipboardSync>>,
    reasm: Reassembler,
    /// Permisos que se anunciaron por última vez (ayudado).
    announced: Option<Permissions>,
    /// Cuándo se anunciaron por última vez: se repiten cada 2 s porque el primer
    /// aviso puede salir antes de que el canal de datos esté abierto y perderse.
    announced_at: Instant,
    last_injector_tick: Instant,
    last_screen_check: Instant,
    /// Ayudado: el sonido del PC, que se manda por `pos` si hay permiso.
    sound_out: Option<crate::sound::LoopbackCapture>,
    /// Que ayuda: lo que suena en el otro PC.
    sound_in: Option<crate::sound::SoundPlayer>,
    /// Que ayuda: si se está escuchando (lo último aplicado al reproductor).
    listening: Option<bool>,
    /// Que ayuda: última vez que se avisó de que el puntero puede ir aparte.
    said_can: Option<Instant>,
    #[cfg(any(windows, target_os = "macos"))]
    pointer: Option<crate::cursor::Watch>,
    #[cfg(windows)]
    blocked_told: Option<Instant>,
    /// Ayudado: el permiso del escritorio. Va el último: se cierra después de soltar lo
    /// que hubiera pulsado.
    #[cfg(target_os = "linux")]
    _share: Option<crate::linux::portal::Share>,
}

impl SessionIo {
    /// `monitor`: el que se está enviando (solo en el ayudado). `send` manda por la
    /// sesión desde cualquier hilo.
    pub fn new(role: Role, shared: Arc<Shared>, send: impl Fn(Channel, Vec<u8>) + Send + Sync + Clone + 'static) -> Self {
        let next_id = Arc::new(AtomicU32::new(0));
        let notices = shared.clone();
        let send_sound = send.clone();
        let enabled = role == Role::Helped && shared.clipboard.load(Ordering::Relaxed);
        let clip = match ClipboardSync::start(enabled, move |ev| match ev {
            ClipboardEvent::Text(t) => {
                let id = next_id.fetch_add(1, Ordering::Relaxed);
                for m in clipboard::encode(id, &t) {
                    send(Channel::Ctl, m);
                }
            }
            ClipboardEvent::TooBig { .. } => notices.notice(tr("Lo que has copiado es demasiado grande para pasarlo al otro PC (más de 1 MB).", "What you copied is too large to share with the other PC (over 1 MB).")),
            #[cfg(target_os = "macos")]
            ClipboardEvent::Refused => notices.notice(tr("macOS no deja pasar lo que copias al otro PC. Se permite en los Ajustes de Reflex Desk.", "macOS isn't letting you share what you copy with the other PC. You can allow it in Reflex Desk's Settings.")),
        }) {
            Ok(c) => Some(Arc::new(c)),
            Err(e) => {
                crate::logs::log(format!("Portapapeles: no se pudo arrancar ({e})"));
                None
            }
        };
        // Lo que se cortó en la conexión anterior no cuenta para esta.
        #[cfg(target_os = "macos")]
        if role == Role::Helped {
            crate::mac::access::set_stopped(false);
        }
        let injector = (role == Role::Helped).then(|| {
            let mut i = Injector::new();
            i.set_enabled(shared.control.load(Ordering::Relaxed));
            i
        });
        let watch = (role == Role::Helped)
            .then(|| MouseWatch::start(shared.person_mouse.clone()).inspect_err(|e| crate::logs::log(format!("Ratón: {e:#}"))).ok())
            .flatten();
        // Sonido: va por `pos` (no fiable y sin orden, como el ratón). Sus paquetes
        // empiezan por un byte de versión y no se confunden con el JSON del ratón.
        let sound_out = (role == Role::Helped)
            .then(|| match crate::sound::LoopbackCapture::start(move |pkt| send_sound(Channel::Pos, pkt)) {
                Ok(c) => {
                    c.set_enabled(shared.audio.load(Ordering::Relaxed));
                    Some(c)
                }
                Err(e) => {
                    crate::logs::log(format!("Sonido: no se pudo capturar ({e:#})"));
                    None
                }
            })
            .flatten();
        let sound_in = (role == Role::Helper)
            .then(|| match crate::sound::SoundPlayer::start() {
                Ok(p) => Some(p),
                Err(e) => {
                    crate::logs::log(format!("Sonido: no se puede reproducir ({e:#})"));
                    None
                }
            })
            .flatten();
        Self {
            role,
            shared,
            injector,
            _watch: watch,
            turn: Turn::default(),
            clip,
            reasm: Reassembler::default(),
            announced: None,
            announced_at: Instant::now(),
            last_injector_tick: Instant::now(),
            last_screen_check: Instant::now(),
            sound_out,
            sound_in,
            listening: None,
            said_can: None,
            #[cfg(any(windows, target_os = "macos"))]
            pointer: None,
            #[cfg(windows)]
            blocked_told: None,
            #[cfg(target_os = "linux")]
            _share: (role == Role::Helped && !cfg!(test)).then(crate::linux::portal::Share::start),
        }
    }

    /// Lo que se permite de verdad: sin el permiso del sistema no hay control que dar.
    fn perms(&self) -> Permissions {
        let system = cfg!(test) || crate::platform::share_state() == crate::platform::ShareState::Ready { control: true };
        Permissions { control: system && self.shared.control.load(Ordering::Relaxed), clipboard: self.shared.clipboard.load(Ordering::Relaxed), audio: self.shared.audio.load(Ordering::Relaxed) }
    }

    /// Ayudado: aplica en este PC un evento de ratón o teclado del otro.
    fn apply_input(&mut self, ev: &InputEvent, reply: &mut Vec<(Channel, Vec<u8>)>) {
        // Con permisos de administrador, lo aplica la copia elevada.
        let admin = self.shared.admin().filter(|a| a.state() == crate::admin::AdminState::Active);
        if let (Some(a), Some(m), true) = (&admin, self.shared.monitor(), self.perms().control) {
            crate::input_inject::note_move(ev, &m);
            // Con ellos también se puede tocar el panel de este PC.
            crate::input_inject::panel_guard(ev, true);
            if a.forward(ev, &m) {
                return;
            }
        }
        if let (Some(inj), Some(m)) = (&mut self.injector, self.shared.monitor()) {
            if let Some(notice) = inj.apply(ev, &m) {
                reply.push((notice.channel(), notice.encode()));
            }
        }
    }

    /// Ayudado: si la persona empieza a usar su ratón o lo deja quieto, cambia el turno y
    /// se lo dice al otro PC.
    fn update_turn(&mut self, reply: &mut Vec<(Channel, Vec<u8>)>) {
        // Sin permiso de control no hay turno: el otro no mueve nada.
        let last = self.perms().control.then(|| self.shared.person_mouse.last().max(self.shared.admin().and_then(|a| a.person_mouse()))).flatten();
        let Some(busy) = self.turn.update(last, Instant::now()) else { return };
        if busy {
            for ev in local_mouse::release_buttons() {
                self.apply_input(&ev, reply);
            }
        }
        if cfg!(debug_assertions) {
            crate::logs::log(if busy { "Ratón: lo usa la persona de este PC" } else { "Ratón: vuelve a ser del otro PC" });
        }
        reply.push((Channel::Ctl, local_mouse::encode_busy(busy)));
    }
}

impl Drop for SessionIo {
    fn drop(&mut self) {
        if self.role == Role::Helped {
            INPUT.done();
        }
    }
}

impl DataHook for SessionIo {
    fn replaces(&self, newer: &[u8], older: &[u8]) -> bool {
        self.role == Role::Helped && crate::game_mouse::Game::replaces(newer, older)
    }

    fn on_data(&mut self, ch: Channel, data: &[u8], reply: &mut Vec<(Channel, Vec<u8>)>) -> bool {
        if ch == Channel::Pos && crate::sound::decode_packet(data).is_some() {
            if let Some(p) = &self.sound_in {
                p.push(data);
            }
            return true;
        }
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
                if crate::cursor::decode_can(data) {
                    // Lo repite mientras no le llegue la forma: se manda todo otra vez.
                    #[cfg(any(windows, target_os = "macos"))]
                    {
                        self.pointer = None;
                    }
                    self.shared.pointer_apart.store(crate::cursor::SUPPORTED, Ordering::Relaxed);
                    return true;
                }
                if crate::sound::decode_short(data) {
                    if let Some(c) = &self.sound_out {
                        c.use_short();
                    }
                    return true;
                }
                if let Some(ev) = self.shared.game.decode(data) {
                    let Some(ev) = ev else { return true };
                    INPUT.at("aplicar el ratón o el teclado");
                    self.update_turn(reply);
                    for ev in self.turn.filter(ev) {
                        self.apply_input(&ev, reply);
                    }
                    return true;
                }
                if let Some(i) = decode_choose(data) {
                    self.shared.switch_screen(i);
                    // La lista de pantallas sale ya con la nueva marcada.
                    if let Some(m) = self.shared.monitor() {
                        reply.push((Channel::Ctl, self.shared.screens_message(&m)));
                    }
                    return true;
                }
                // Un ayudado no acepta permisos del otro lado.
                decode_perms(data).is_some()
            }
            Role::Helper => {
                if let Some(note) = crate::health::decode(data) {
                    crate::health::heard(&note);
                    return true;
                }
                if self.shared.remote_pointer.lock().unwrap().on_data(data) {
                    if let Some(w) = self.shared.wake.lock().unwrap().as_ref() {
                        w();
                    }
                    return true;
                }
                if ch != Channel::Ctl {
                    return false;
                }
                if let Some(p) = decode_perms(data) {
                    // Los permisos son lo primero que llega: el canal ya está abierto.
                    if self.shared.remote.lock().unwrap().replace(p).is_none() && self.sound_in.is_some() {
                        reply.push((Channel::Ctl, crate::sound::encode_short()));
                    }
                    if let Some(c) = &self.clip {
                        c.set_enabled(p.clipboard);
                    }
                    return true;
                }
                if let Some(busy) = local_mouse::decode_busy(data) {
                    self.shared.mouse_busy.store(busy, Ordering::Relaxed);
                    return true;
                }
                if self.shared.game.on_state(data) {
                    if let Some(w) = self.shared.wake.lock().unwrap().as_ref() {
                        w();
                    }
                    return true;
                }
                if let Some(s) = decode_screens(data) {
                    // Con las pantallas fingidas de depuración no se pisan.
                    if !(cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_PANTALLAS").is_some()) {
                        self.shared.update_screens(s);
                    }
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
        if let Some(p) = &self.sound_in {
            let on = self.shared.listening();
            if self.listening != Some(on) {
                self.listening = Some(on);
                p.set_muted(!on);
            }
        }
        if self.role != Role::Helped {
            // Se repite hasta que contesta: el primero puede llegar antes de tiempo.
            if crate::cursor::DRAWS && self.said_can.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                let answered = self.shared.remote_pointer.lock().unwrap().shape.is_some();
                self.said_can = Some(Instant::now() + if answered { Duration::from_secs(3600) } else { Duration::ZERO });
                if !answered {
                    reply.push((Channel::Ctl, crate::cursor::encode_can()));
                }
            }
            return;
        }
        #[cfg(any(windows, target_os = "macos"))]
        INPUT.at("mirar el puntero");
        #[cfg(any(windows, target_os = "macos"))]
        if self.shared.pointer_apart.load(Ordering::Relaxed) {
            if let Some(m) = self.shared.monitor() {
                self.pointer.get_or_insert_with(crate::cursor::Watch::new).tick(&m, reply);
            }
        }
        INPUT.at("mirar si hay un juego");
        self.shared.game.tick(self.perms().control, self.shared.admin().is_some_and(|a| a.state() == crate::admin::AdminState::Active), reply);
        self.update_turn(reply);
        if self.last_screen_check.elapsed() >= Duration::from_millis(250) {
            self.last_screen_check = Instant::now();
            INPUT.at("mirar las pantallas");
            self.shared.check_screen();
            #[cfg(target_os = "macos")]
            self.shared.check_spaces();
        }
        if self.shared.screens_changed.swap(false, Ordering::AcqRel) {
            if let Some(m) = self.shared.monitor() {
                reply.push((Channel::Ctl, self.shared.screens_message(&m)));
            }
        }
        #[cfg(windows)]
        if self.blocked_told.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            if let Some(n) = local_mouse::blocked_note() {
                self.blocked_told = Some(Instant::now());
                crate::health::note(n);
            }
        }
        #[cfg(windows)]
        if !self.turn.busy() && self.perms().control {
            INPUT.at("devolver el puntero a su sitio");
            if let (Some(i), Some(m), Some(ev)) = (&mut self.injector, self.shared.monitor(), self.turn.last_move()) {
                if i.left_its_place(&m) {
                    self.apply_input(&ev, reply);
                }
            }
        }
        INPUT.at("los permisos y el sonido");
        let p = self.perms();
        if self.announced != Some(p) {
            self.announced = Some(p);
            if let Some(i) = &mut self.injector {
                i.set_enabled(p.control);
            }
            // Sin permiso de control, la copia elevada suelta lo pulsado y espera: al
            // devolverlo no hace falta otro aviso de Windows.
            if !p.control {
                if let Some(a) = self.shared.admin() {
                    a.pause();
                }
            }
            if let Some(c) = &self.clip {
                c.set_enabled(p.clipboard);
            }
            if let Some(c) = &self.sound_out {
                c.set_enabled(p.audio);
            }
            self.announced_at = Instant::now();
            reply.push((Channel::Ctl, encode_perms(p)));
            if let Some(m) = self.shared.monitor() {
                reply.push((Channel::Ctl, self.shared.screens_message(&m)));
            }
        } else if self.announced_at.elapsed() >= Duration::from_secs(2) {
            self.announced_at = Instant::now();
            reply.push((Channel::Ctl, encode_perms(p)));
            // Las pantallas van con los permisos: si se conecta o quita una, llega sola.
            if let Some(m) = self.shared.monitor() {
                reply.push((Channel::Ctl, self.shared.screens_message(&m)));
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
        let p = Permissions { control: false, clipboard: true, audio: true };
        assert_eq!(decode_perms(&encode_perms(p)), Some(p));
        assert_eq!(decode_perms(br#"{"t":"clip","control":true,"clipboard":true}"#), None);
        assert_eq!(decode_perms(b"\x01\x02"), None);
    }

    #[test]
    fn el_ayudado_ignora_permisos_ajenos() {
        let shared = Shared::new(Permissions { control: false, clipboard: false, audio: false });
        let mut io = SessionIo { role: Role::Helped, shared: shared.clone(), injector: None, _watch: None, turn: Turn::default(), clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now(), last_screen_check: Instant::now(), sound_out: None, sound_in: None, listening: None, said_can: None, #[cfg(any(windows, target_os = "macos"))] pointer: None, #[cfg(windows)] blocked_told: None, #[cfg(target_os = "linux")] _share: None };
        let mut reply = Vec::new();
        assert!(io.on_data(Channel::Ctl, &encode_perms(Permissions { control: true, clipboard: true, audio: true }), &mut reply));
        assert_eq!(io.perms(), Permissions { control: false, clipboard: false, audio: false });
        // Y anuncia los suyos en el primer tick.
        io.tick(&mut reply);
        assert_eq!(reply.len(), 1);
        assert_eq!(decode_perms(&reply[0].1), Some(Permissions { control: false, clipboard: false, audio: false }));
    }

    #[test]
    fn solo_se_enseñan_las_pantallas_elegidas() {
        let mon = |name: &str, left: i32| Monitor { name: name.into(), left, top: 0, width: 1920, height: 1080, primary: left == 0 };
        let all = vec![mon("A", 0), mon("B", 1920), mon("C", 3840)];
        assert_eq!(allowed_of(all.clone(), None).len(), 3);
        let only = allowed_of(all.clone(), Some(&["B".to_string(), "C".to_string()]));
        let s = screens_of(&only, &all[2]);
        // La primera no aparece, y las demás conservan su número.
        assert_eq!((s.list.len(), s.current, s.number(0), s.number(1)), (2, 1, 2, 3));
        // Una que se conecte después no entra en lo elegido.
        let mut more = all.clone();
        more.push(mon("D", 5760));
        assert_eq!(allowed_of(more, Some(&["B".to_string()])), vec![(2, all[1].clone())]);
        // Lo que manda una versión anterior, sin números, se numera por orden.
        let old = decode_screens(br#"{"t":"screens","screens":{"list":[{"width":1,"height":1,"primary":true},{"width":1,"height":1,"primary":false}],"current":0}}"#).unwrap();
        assert_eq!((old.number(0), old.number(1)), (1, 2));
    }

    #[test]
    fn quitar_la_pantalla_que_se_ve_pasa_a_la_principal() {
        let mon = |name: &str, left: i32| Monitor { name: name.into(), left, top: 0, width: 1920, height: 1080, primary: name == "A" };
        // La principal no es la primera de la lista.
        let all = vec![mon("Z", -1920), mon("A", 0), mon("B", 1920)];
        let shared = Shared::new(Permissions { control: true, clipboard: false, audio: false });
        let video: crate::stream::SwitchHandle = Default::default();
        shared.set_video_switch(video.clone());
        shared.set_monitor(Some(all[2].clone()));
        // Quitar una que no se está viendo no cambia nada de lo que se ve.
        assert!(shared.share_screen_in(all.clone(), "Z", false));
        assert_eq!((shared.monitor(), video.lock().unwrap().take()), (Some(all[2].clone()), None));
        assert!(shared.screens_changed.swap(false, Ordering::Relaxed));
        // Quitar la que se ve pasa a la principal, sin esperar.
        assert!(shared.share_screen_in(all.clone(), "Z", true));
        assert!(shared.share_screen_in(all.clone(), "B", false));
        assert_eq!((shared.monitor(), video.lock().unwrap().take()), (Some(all[1].clone()), Some(crate::stream::Switch::To(all[1].clone()))));
        // La última no se puede quitar, y al darlas todas vuelve a «todas».
        assert!(shared.share_screen_in(all.clone(), "Z", false));
        assert!(!shared.share_screen_in(all.clone(), "A", false));
        assert!(!shared.share_screen_in(all.clone(), "no existe", true));
        assert!(shared.share_screen_in(all.clone(), "Z", true) && shared.share_screen_in(all.clone(), "B", true));
        assert_eq!(*shared.allowed.lock().unwrap(), None);
    }

    #[test]
    fn se_avisa_solo_si_quitan_la_que_se_ve() {
        let shared = Shared::new(Permissions { control: true, clipboard: false, audio: false });
        let list = |ns: &[usize], current: usize| Screens { list: ns.iter().map(|n| ScreenInfo { width: 1, height: 1, primary: *n == 1, n: *n }).collect(), current };
        shared.update_screens(list(&[1, 2, 3], 1));
        assert_eq!(shared.take_lost_screen(), None);
        // Quitan otra: se sigue en la 2 y no se dice nada.
        shared.update_screens(list(&[1, 2], 1));
        assert_eq!(shared.take_lost_screen(), None);
        // Quitan la que se ve: se dice una vez, y la lista que se repite no lo repite.
        shared.update_screens(list(&[1], 0));
        shared.update_screens(list(&[1], 0));
        assert_eq!((shared.take_lost_screen(), shared.take_lost_screen()), (Some((2, 1)), None));
        // Cambiar de pantalla no es perderla.
        shared.update_screens(list(&[1, 2], 0));
        shared.update_screens(list(&[1, 2], 1));
        assert_eq!(shared.take_lost_screen(), None);
    }

    #[test]
    fn no_se_puede_pedir_una_pantalla_no_compartida() {
        let shared = Shared::new(Permissions { control: true, clipboard: false, audio: false });
        let video: crate::stream::SwitchHandle = Default::default();
        shared.set_video_switch(video.clone());
        shared.set_allowed(Some(vec!["no existe".into()]));
        for i in 0..4 {
            shared.switch_screen(i);
        }
        assert_eq!((shared.monitor(), video.lock().unwrap().clone()), (None, None));
        // Si la que se enseñaba ya no se puede enseñar, se deja de mandar imagen.
        shared.set_monitor(crate::capture::monitors().into_iter().next());
        if shared.monitor().is_some() {
            shared.check_screen();
            assert_eq!((shared.monitor(), video.lock().unwrap().clone()), (None, Some(crate::stream::Switch::Pause)));
        }
    }

    #[test]
    fn sin_control_el_administrador_queda_en_pausa() {
        use std::io::BufRead;
        let perms = |control| Permissions { control, clipboard: false, audio: false };
        let shared = Shared::new(perms(true));
        shared.set_monitor(Some(Monitor { name: "A".into(), left: 0, top: 0, width: 1920, height: 1080, primary: true }));
        let (link, mut far) = crate::admin::AdminLink::fake();
        shared.set_admin(link.clone());
        // Sin inyector: la prueba no toca el ratón de verdad.
        let mut io = SessionIo { role: Role::Helped, shared: shared.clone(), injector: None, _watch: None, turn: Turn::default(), clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now(), last_screen_check: Instant::now(), sound_out: None, sound_in: None, listening: None, said_can: None, #[cfg(any(windows, target_os = "macos"))] pointer: None, #[cfg(windows)] blocked_told: None, #[cfg(target_os = "linux")] _share: None };
        let mut reply = Vec::new();
        let mut line = || {
            let mut l = String::new();
            far.read_line(&mut l).unwrap();
            l
        };
        let key = |sc, down| InputEvent::Key { sc, extended: false, down }.encode();
        io.tick(&mut reply);
        io.on_data(Channel::Ctl, &key(0x1E, true), &mut reply);
        assert!(line().contains("30"));
        // Se quitan ratón y teclado: suelta lo pulsado, sigue abierta y no le llega nada.
        shared.set_perms(perms(false));
        io.tick(&mut reply);
        io.on_data(Channel::Ctl, &key(0x1F, true), &mut reply);
        assert!(line().contains(r#""e":null"#));
        assert_eq!(link.state(), crate::admin::AdminState::Active);
        // Al devolverlos sigue con la misma, y lo de la pausa no llegó.
        shared.set_perms(perms(true));
        io.tick(&mut reply);
        io.on_data(Channel::Ctl, &key(0x20, true), &mut reply);
        assert!(line().contains("32"));
        // Quitarla a propósito sí la cierra, también en pausa.
        shared.set_perms(perms(false));
        io.tick(&mut reply);
        shared.drop_admin();
        assert_eq!(link.state(), crate::admin::AdminState::Closed);
        shared.set_perms(perms(true));
        assert!(shared.admin().is_none());
    }

    #[test]
    fn el_raton_de_la_persona_manda() {
        use std::io::BufRead;
        let shared = Shared::new(Permissions { control: true, clipboard: false, audio: false });
        shared.set_monitor(Some(Monitor { name: "A".into(), left: 0, top: 0, width: 1920, height: 1080, primary: true }));
        // Se mira lo que llega a la copia elevada: así la prueba no mueve el ratón.
        let (link, mut far) = crate::admin::AdminLink::fake();
        shared.set_admin(link);
        let mut io = SessionIo { role: Role::Helped, shared: shared.clone(), injector: None, _watch: None, turn: Turn::default(), clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now(), last_screen_check: Instant::now(), sound_out: None, sound_in: None, listening: None, said_can: None, #[cfg(any(windows, target_os = "macos"))] pointer: None, #[cfg(windows)] blocked_told: None, #[cfg(target_os = "linux")] _share: None };
        let mut line = || {
            let mut l = String::new();
            far.read_line(&mut l).unwrap();
            l
        };
        let busy = |r: &mut Vec<(Channel, Vec<u8>)>| std::mem::take(r).iter().filter_map(|(_, m)| local_mouse::decode_busy(m)).collect::<Vec<_>>();
        let mv = |seq| InputEvent::Move { x: 0.5, y: 0.5, seq }.encode();
        let click = InputEvent::Button { button: crate::input::MouseButton::Left, down: true }.encode();
        let mut reply = Vec::new();
        io.on_data(Channel::Pos, &mv(1), &mut reply);
        assert!(line().contains(r#""n":1"#) && busy(&mut reply).is_empty());
        // La persona mueve el suyo: se sueltan los botones y lo del otro no llega.
        shared.person_mouse.note();
        io.on_data(Channel::Pos, &mv(2), &mut reply);
        io.on_data(Channel::Ctl, &click, &mut reply);
        assert_eq!(busy(&mut reply), [true]);
        (0..5).for_each(|_| assert!(line().contains(r#""d":false"#)));
        // Tres segundos quieto: el primer clic vuelve antes a donde apunta el otro.
        shared.person_mouse.note_at(Instant::now() - local_mouse::HOLD);
        io.tick(&mut reply);
        assert_eq!(busy(&mut reply), [false]);
        io.on_data(Channel::Ctl, &click, &mut reply);
        assert!(line().contains(r#""n":2"#));
        assert!(line().contains(r#""d":true"#));
        // Sin permiso de control no hay turno, y quien ayuda apunta el aviso.
        shared.set_perms(Permissions { control: false, clipboard: false, audio: false });
        shared.person_mouse.note();
        io.tick(&mut reply);
        assert!(busy(&mut reply).is_empty());
        io.role = Role::Helper;
        io.on_data(Channel::Ctl, &local_mouse::encode_busy(true), &mut reply);
        assert!(shared.mouse_busy());
    }

    #[test]
    fn el_que_ayuda_apunta_los_permisos() {
        let shared = Shared::new(Permissions { control: true, clipboard: true, audio: true });
        let mut io = SessionIo { role: Role::Helper, shared: shared.clone(), injector: None, _watch: None, turn: Turn::default(), clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now(), last_screen_check: Instant::now(), sound_out: None, sound_in: None, listening: None, said_can: None, #[cfg(any(windows, target_os = "macos"))] pointer: None, #[cfg(windows)] blocked_told: None, #[cfg(target_os = "linux")] _share: None };
        let mut reply = Vec::new();
        assert!(io.on_data(Channel::Ctl, &encode_perms(Permissions { control: false, clipboard: true, audio: true }), &mut reply));
        assert_eq!(shared.remote_perms(), Some(Permissions { control: false, clipboard: true, audio: true }));
        assert!(!io.on_data(Channel::Ctl, b"hola", &mut reply));
    }

    /// Con la 0.5.0: ni ella entiende el aviso como otra cosa, ni aquí falta nada sin él.
    #[test]
    fn el_aviso_de_sonido_no_se_confunde() {
        let m = crate::sound::encode_short();
        assert!(crate::sound::decode_short(&m));
        assert!(InputEvent::decode(&m).is_none() && decode_perms(&m).is_none() && decode_choose(&m).is_none());
        assert!(clipboard::decode(&m).is_none() && crate::sound::decode_packet(&m).is_none() && !crate::cursor::decode_can(&m));
        assert!(!crate::sound::decode_short(&encode_perms(Permissions { control: true, clipboard: true, audio: true })));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn el_puntero_va_aparte_si_el_otro_lo_pide() {
        let Some(m) = crate::capture::monitors().first().cloned() else { return };
        let shared = Shared::new(Permissions { control: false, clipboard: false, audio: false });
        shared.set_monitor(Some(m));
        let mut io = SessionIo { role: Role::Helped, shared: shared.clone(), injector: None, _watch: None, turn: Turn::default(), clip: None, reasm: Reassembler::default(), announced: None, announced_at: Instant::now(), last_injector_tick: Instant::now(), last_screen_check: Instant::now(), sound_out: None, sound_in: None, listening: None, said_can: None, #[cfg(any(windows, target_os = "macos"))] pointer: None, #[cfg(windows)] blocked_told: None, #[cfg(target_os = "linux")] _share: None };
        let (mut far, mut reply) = (crate::cursor::Remote::default(), Vec::new());
        assert!(!shared.pointer_apart.load(Ordering::Relaxed));
        assert!(io.on_data(Channel::Ctl, &crate::cursor::encode_can(), &mut reply));
        assert!(shared.pointer_apart.load(Ordering::Relaxed));
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(5));
            io.tick(&mut reply);
        }
        reply.iter().for_each(|(_, d)| {
            far.on_data(d);
        });
        assert!(far.place.is_some());
    }
}
