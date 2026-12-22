//! El permiso de Linux para compartir la pantalla y dejar que otro la maneje.
//!
//! En Wayland un programa no puede ver la pantalla ni mover el ratón por su cuenta: se
//! lo pide al escritorio por los «portales» (D-Bus) y el escritorio enseña su propio
//! aviso. Aquí se abre una sola sesión para todo (pantallas, ratón y teclado) cuando la
//! persona ya ha aceptado en Reflex Desk, y se cierra al acabar la conexión.
//!
//! - Aceptar sin marcar ninguna pantalla deja el portal sin contestar para siempre, sin
//!   error: se nota en que GNOME ya comparte (ver [`watch_unanswered`]) y se vuelve a
//!   pedir. También se puede pedir a mano con [`retry`].
//! - El permiso recordado vale para una sola vez y da otro nuevo. Con monitores iguales
//!   puede devolver dos veces la misma pantalla: entonces se descarta y se pregunta.

use std::collections::HashMap;
use std::os::fd::OwnedFd as StdFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{self, ObjectPath, OwnedObjectPath, OwnedValue, Value};

use crate::capture::Monitor;
use crate::logs::log;

const BUS: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const REMOTE: &str = "org.freedesktop.portal.RemoteDesktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";

/// En qué punto está el permiso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No se está compartiendo nada.
    Idle,
    /// El aviso del escritorio está (o debería estar) en pantalla.
    Asking,
    Granted,
    /// La persona ha dicho que no, o el escritorio no lo admite.
    Refused,
}

/// Una pantalla concedida.
#[derive(Clone, Debug)]
struct Stream {
    node: u32,
    /// Lleva el nombre de un monitor del escritorio.
    known: bool,
    monitor: Monitor,
}

/// Una sesión concedida.
pub struct Granted {
    conn: Connection,
    session: OwnedObjectPath,
    streams: Vec<Stream>,
    /// La persona ha activado el control en el aviso.
    pub control: bool,
}

struct Slot {
    state: State,
    granted: Option<Arc<Granted>>,
    /// Conexión de la petición en marcha: cerrarla cierra también su sesión.
    conn: Option<Connection>,
    /// Sube en cada petición: lo que llegue de una anterior no cuenta.
    turn: u32,
    since: Option<Instant>,
    /// La última [`Share`]: una anterior que se suelte tarde no toca esta.
    owner: u32,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot { state: State::Idle, granted: None, conn: None, turn: 0, since: None, owner: 0 });

pub fn state() -> State {
    SLOT.lock().unwrap().state
}

/// El último aviso se aceptó sin marcar ninguna pantalla.
static NO_SCREEN: AtomicBool = AtomicBool::new(false);

pub fn no_screen() -> bool {
    NO_SCREEN.load(Ordering::Relaxed)
}

/// Cuánto lleva el aviso esperando respuesta.
pub fn asking_for() -> Option<Duration> {
    let s = SLOT.lock().unwrap();
    (s.state == State::Asking).then(|| s.since.map(|t| t.elapsed())).flatten()
}

pub fn granted() -> Option<Arc<Granted>> {
    SLOT.lock().unwrap().granted.clone()
}

/// Las pantallas concedidas, si hay sesión.
pub fn monitors() -> Option<Vec<Monitor>> {
    let g = granted()?;
    let now = desktop_monitors();
    // Con las medidas de ahora, por si se cambia la resolución; una desconectada ya no está.
    let fresh = |s: &Stream| if s.known && !now.is_empty() { now.iter().find(|m| m.name == s.monitor.name).cloned() } else { Some(s.monitor.clone()) };
    Some(g.streams.iter().filter_map(fresh).collect())
}

/// Mientras viva hay sesión con el escritorio.
pub struct Share(u32);

impl Share {
    pub fn start() -> Self {
        let id = {
            let mut s = SLOT.lock().unwrap();
            s.owner = s.owner.wrapping_add(1);
            s.owner
        };
        NO_SCREEN.store(false, Ordering::Relaxed);
        ask(true);
        Self(id)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut s = SLOT.lock().unwrap();
        if s.owner != self.0 {
            return;
        }
        s.turn = s.turn.wrapping_add(1);
        close(&mut s);
        s.state = State::Idle;
    }
}

/// Vuelve a sacar el aviso del escritorio, sin usar el permiso recordado.
pub fn retry() {
    if state() != State::Idle {
        ask(false);
    }
}

fn close(s: &mut Slot) {
    s.granted = None;
    if let Some(c) = s.conn.take() {
        // En otro hilo: cerrar puede esperar a lo que quede por mandar.
        std::thread::spawn(move || drop(c.close()));
    }
}

fn ask(use_token: bool) {
    let turn = {
        let mut s = SLOT.lock().unwrap();
        close(&mut s);
        s.turn = s.turn.wrapping_add(1);
        s.state = State::Asking;
        s.since = Some(Instant::now());
        s.turn
    };
    let run = move || {
        let mut r = open(turn, use_token);
        if use_token && matches!(&r, Ok(Some(g)) if repeated(&g.streams)) {
            log("Permiso de pantalla: el recordado repite pantalla, se vuelve a preguntar");
            forget_token();
            r = open(turn, false);
        }
        let mut s = SLOT.lock().unwrap();
        if s.turn != turn {
            return; // se pidió otra vez o se cortó mientras tanto
        }
        if s.state != State::Asking {
            return; // ya se ha quitado desde el escritorio
        }
        s.state = State::Refused;
        match r {
            Ok(Some(g)) => {
                log(format!("Permiso de pantalla: concedido, {} pantallas, control {}", g.streams.len(), if g.control { "sí" } else { "no" }));
                s.granted = Some(Arc::new(g));
                s.state = State::Granted;
                return;
            }
            Ok(None) => log("Permiso de pantalla: la persona ha dicho que no"),
            Err(e) => log(format!("Permiso de pantalla: {e:#}")),
        }
        close(&mut s);
    };
    if std::thread::Builder::new().name("desk-permiso".into()).spawn(run).is_err() {
        SLOT.lock().unwrap().state = State::Refused;
    }
}

/// Dos pantallas en el mismo sitio son la misma repetida.
fn repeated(s: &[Stream]) -> bool {
    s.iter().enumerate().any(|(i, a)| s[..i].iter().any(|b| (a.monitor.left, a.monitor.top) == (b.monitor.left, b.monitor.top)))
}

type Dict<'a> = HashMap<&'a str, Value<'a>>;

/// Llama a un método que contesta con una señal `Response`. Devuelve el código (0 bien,
/// 1 cancelado) y los datos. Se corta si se cierra la conexión.
fn request<B>(conn: &Connection, iface: &str, method: &str, body: impl FnOnce(Dict<'static>) -> B) -> Result<(u32, HashMap<String, OwnedValue>)>
where
    B: serde::Serialize + zvariant::DynamicType,
{
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let token = format!("reflex{}_{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let me = conn.unique_name().context("D-Bus sin nombre")?.trim_start_matches(':').replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{me}/{token}");
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Request")?.member("Response")?.path(path)?.build();
    // Se escucha antes de llamar: la respuesta puede llegar enseguida.
    let mut answers = MessageIterator::for_match_rule(rule, conn, Some(4))?;
    let body = body(HashMap::from([("handle_token", Value::from(token))]));
    conn.call_method(Some(BUS), PATH, Some(iface), method, &body).with_context(|| format!("{iface}.{method}"))?;
    let msg = answers.next().context("se cerró la conexión con el escritorio")??;
    Ok(msg.body().deserialize()?)
}

fn open(turn: u32, use_token: bool) -> Result<Option<Granted>> {
    let conn = Connection::session().context("no hay D-Bus de sesión")?;
    {
        let mut s = SLOT.lock().unwrap();
        if s.turn != turn {
            bail!("ya no hace falta");
        }
        close(&mut s);
        s.conn = Some(conn.clone());
    }
    // Dice quién pide el permiso. Los portales anteriores a la 1.19.4 no lo tienen.
    let _ = conn.call_method(Some(BUS), PATH, Some("org.freedesktop.host.portal.Registry"), "Register", &(crate::platform::APP_ID, Dict::new()));
    let (code, r) = request(&conn, REMOTE, "CreateSession", |mut o| {
        o.insert("session_handle_token", Value::from(format!("reflex{}_{turn}", std::process::id())));
        (o,)
    })?;
    if code != 0 {
        bail!("no se pudo abrir la sesión ({code})");
    }
    let handle: String = r.get("session_handle").context("sesión sin nombre")?.try_clone()?.try_into()?;
    let session = OwnedObjectPath::try_from(handle)?;
    let path: ObjectPath<'static> = session.clone().into_inner();
    let token = use_token.then(read_token).flatten();
    let (code, _) = request(&conn, REMOTE, "SelectDevices", |mut o| {
        o.insert("types", Value::from(3u32)); // teclado y ratón
        o.insert("persist_mode", Value::from(2u32));
        if let Some(t) = token {
            o.insert("restore_token", Value::from(t));
        }
        (path.clone(), o)
    })?;
    if code != 0 {
        bail!("el escritorio no deja pedir el ratón y el teclado ({code})");
    }
    let (code, _) = request(&conn, CAST, "SelectSources", |mut o| {
        o.insert("types", Value::from(1u32)); // monitores enteros
        o.insert("multiple", Value::from(true));
        o.insert("cursor_mode", Value::from(2u32)); // el puntero, dentro de la imagen
        (path.clone(), o)
    })?;
    if code != 0 {
        bail!("el escritorio no deja pedir la pantalla ({code})");
    }
    watch_unanswered(turn);
    let (code, mut r) = request(&conn, REMOTE, "Start", |o| (path, "", o))?;
    match code {
        0 => {}
        1 => return Ok(None),
        c => bail!("el escritorio no ha dado el permiso ({c})"),
    }
    if let Some(t) = r.remove("restore_token").and_then(|v| String::try_from(v).ok()) {
        save_token(&t);
    }
    watch_close(&conn, &session, turn);
    let control = r.remove("devices").and_then(|v| u32::try_from(v).ok()).unwrap_or(0) & 3 == 3;
    let known = desktop_monitors();
    let list: Vec<(u32, HashMap<String, OwnedValue>)> = r.remove("streams").context("sin pantallas")?.try_into()?;
    let streams = list
        .into_iter()
        .enumerate()
        .map(|(i, (node, mut p))| {
            let mut pair = |k: &str| p.remove(k).and_then(|v| <(i32, i32)>::try_from(v).ok());
            let (left, top) = pair("position").unwrap_or((0, 0));
            let (width, height) = pair("size").unwrap_or((0, 0));
            // El nombre es el del monitor que está en ese sitio.
            let at = known.iter().find(|m| (m.left, m.top) == (left, top));
            let name = at.map(|m| m.name.clone()).unwrap_or_else(|| format!("pantalla {}", i + 1));
            let primary = at.map_or(i == 0, |m| m.primary);
            Stream { node, known: at.is_some(), monitor: Monitor { name, left, top, width: width.max(0) as u32, height: height.max(0) as u32, primary } }
        })
        .collect::<Vec<_>>();
    if streams.is_empty() {
        return Ok(None);
    }
    let mut streams = streams;
    streams.sort_by_key(|s| (!s.monitor.primary, s.monitor.left, s.monitor.top));
    Ok(Some(Granted { conn, session, streams, control }))
}

/// Las capturas de pantalla que tiene abiertas GNOME. `None` en otros escritorios.
fn casts(conn: &Connection) -> Option<Vec<String>> {
    let r = conn.call_method(Some("org.gnome.Mutter.ScreenCast"), "/org/gnome/Mutter/ScreenCast/Session", Some("org.freedesktop.DBus.Introspectable"), "Introspect", &()).ok()?;
    let xml: String = r.body().deserialize().ok()?;
    Some(xml.split("<node name=\"").skip(1).filter_map(|s| s.split('"').next()).map(String::from).collect())
}

/// Con el aviso delante, GNOME aún no ha abierto la captura. Si la abre y el portal sigue
/// sin contestar, es que se aceptó sin marcar ninguna pantalla: se vuelve a preguntar.
fn watch_unanswered(turn: u32) {
    let run = move || {
        let conn = Connection::session().ok()?;
        let before = casts(&conn)?;
        let mut seen = 0;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            {
                let s = SLOT.lock().unwrap();
                if s.turn != turn || s.state != State::Asking {
                    return None;
                }
            }
            seen = if casts(&conn)?.iter().any(|c| !before.contains(c)) { seen + 1 } else { 0 };
            if seen >= 5 {
                break;
            }
        }
        log("Permiso de pantalla: aceptado sin marcar ninguna, se vuelve a preguntar");
        NO_SCREEN.store(true, Ordering::Relaxed);
        ask(false);
        Some(())
    };
    let _ = std::thread::Builder::new().name("desk-permiso-2".into()).spawn(run);
}

/// La persona puede cortar desde la barra del escritorio: entonces deja de haber permiso.
fn watch_close(conn: &Connection, session: &OwnedObjectPath, turn: u32) {
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Session").and_then(|b| b.member("Closed")).and_then(|b| b.path(session.clone())).map(|b| b.build());
    let Ok(mut closed) = rule.and_then(|r| MessageIterator::for_match_rule(r, conn, Some(1))) else { return };
    std::thread::spawn(move || {
        if !matches!(closed.next(), Some(Ok(_))) {
            return; // se cerró la conexión: la cortamos nosotros
        }
        let mut s = SLOT.lock().unwrap();
        if s.turn == turn {
            log("Permiso de pantalla: se ha quitado desde el escritorio");
            close(&mut s);
            s.state = State::Refused;
        }
    });
}

impl Granted {
    fn node(&self, m: &Monitor) -> Option<u32> {
        self.streams.iter().find(|s| s.monitor.name == m.name).map(|s| s.node)
    }

    /// Lo que hace falta para leer la imagen de `m`: la conexión con PipeWire y su nodo.
    pub fn video(&self, m: &Monitor) -> Result<(StdFd, u32)> {
        let node = self.node(m).context("esa pantalla no está concedida")?;
        let opts: Dict = HashMap::new();
        let r = self.conn.call_method(Some(BUS), PATH, Some(CAST), "OpenPipeWireRemote", &(&self.session, opts))?;
        let fd: zvariant::OwnedFd = r.body().deserialize()?;
        Ok((fd.into(), node))
    }

    fn notify<B: serde::Serialize + zvariant::DynamicType>(&self, method: &str, body: &B) {
        super::mouse::sent();
        let r = Proxy::new(&self.conn, BUS, PATH, REMOTE).and_then(|p| p.call_noreply(method, body));
        if let Err(e) = r {
            log(format!("Ratón y teclado: {method}: {e}"));
        }
    }

    /// Lleva el puntero a un punto de `m`, de 0 a 1.
    pub fn pointer(&self, m: &Monitor, x: f32, y: f32) {
        let Some(node) = self.node(m) else { return };
        let axis = |v: f32, len: u32| v.clamp(0.0, 1.0) as f64 * (len.max(1) - 1) as f64;
        self.notify("NotifyPointerMotionAbsolute", &(&self.session, Dict::new(), node, axis(x, m.width), axis(y, m.height)));
    }

    /// Botón del ratón, con su número de Linux.
    pub fn button(&self, code: i32, down: bool) {
        self.notify("NotifyPointerButton", &(&self.session, Dict::new(), code, down as u32));
    }

    /// Pasos de rueda: eje 0 vertical (positivo, hacia abajo) y 1 horizontal.
    pub fn wheel(&self, axis: u32, steps: i32) {
        self.notify("NotifyPointerAxisDiscrete", &(&self.session, Dict::new(), axis, steps));
    }

    pub fn key(&self, code: u32, down: bool) {
        self.notify("NotifyKeyboardKeycode", &(&self.session, Dict::new(), code as i32, down as u32));
    }
}

fn token_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("permiso-pantalla")
}

fn read_token() -> Option<String> {
    std::fs::read_to_string(token_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn save_token(t: &str) {
    if let Err(e) = crate::secret::write_private(&token_file(), t.as_bytes()) {
        log(format!("Permiso de pantalla: no se pudo recordar ({e})"));
    }
}

fn forget_token() {
    let _ = std::fs::remove_file(token_file());
}

type MonitorId = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, HashMap<String, OwnedValue>);
type Physical = (MonitorId, Vec<Mode>, HashMap<String, OwnedValue>);
type Logical = (i32, i32, f64, u32, bool, Vec<MonitorId>, HashMap<String, OwnedValue>);
type DisplayState = (u32, Vec<Physical>, Vec<Logical>, HashMap<String, OwnedValue>);

/// Los monitores que dice el escritorio (GNOME), sin permiso de nadie. Se guardan un
/// momento porque se preguntan muy a menudo y desde varios hilos.
pub fn desktop_monitors() -> Vec<Monitor> {
    static CACHE: Mutex<Option<(Instant, Vec<Monitor>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((_, list)) = c.as_ref().filter(|(t, _)| t.elapsed() < Duration::from_secs(2)) {
        return list.clone();
    }
    let list = read_monitors().unwrap_or_else(|e| {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| log(format!("Pantallas: el escritorio no las dice ({e:#})")));
        Vec::new()
    });
    *c = Some((Instant::now(), list.clone()));
    list
}

fn read_monitors() -> Result<Vec<Monitor>> {
    static CONN: Mutex<Option<Connection>> = Mutex::new(None);
    let conn = {
        let mut c = CONN.lock().unwrap();
        match c.as_ref() {
            Some(c) => c.clone(),
            None => c.insert(Connection::session()?).clone(),
        }
    };
    let name = "org.gnome.Mutter.DisplayConfig";
    let r = conn.call_method(Some(name), "/org/gnome/Mutter/DisplayConfig", Some(name), "GetCurrentState", &())?;
    let (_, physical, logical, props): DisplayState = r.body().deserialize()?;
    // Modo 1: las posiciones y los tamaños van ya divididos por la escala.
    let scaled = props.get("layout-mode").and_then(|v| u32::try_from(v).ok()) == Some(1);
    Ok(layout(&physical, &logical, scaled))
}

fn layout(physical: &[Physical], logical: &[Logical], scaled: bool) -> Vec<Monitor> {
    let mut out: Vec<Monitor> = logical
        .iter()
        .filter_map(|(left, top, scale, transform, primary, ids, _)| {
            let id = ids.first()?;
            let modes = &physical.iter().find(|p| &p.0 == id)?.1;
            let mode = modes.iter().find(|m| m.6.get("is-current").is_some_and(|v| bool::try_from(v).unwrap_or(false)))?;
            // Las vueltas impares son pantallas en vertical.
            let (w, h) = if transform % 2 == 1 { (mode.2, mode.1) } else { (mode.1, mode.2) };
            let k = if scaled && *scale > 0.0 { *scale } else { 1.0 };
            let size = |v: i32| (v as f64 / k).round() as u32;
            Some(Monitor { name: id.0.clone(), left: *left, top: *top, width: size(w), height: size(h), primary: *primary })
        })
        .collect();
    out.sort_by_key(|m| (!m.primary, m.left, m.top));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitores_con_escala_y_en_vertical() {
        let id = |c: &str| (c.to_string(), "unknown".to_string(), "unknown".to_string(), "unknown".to_string());
        let mode = |w, h, cur: bool| (format!("{w}x{h}"), w, h, 60.0, 1.0, vec![1.0], HashMap::from([("is-current".to_string(), OwnedValue::from(cur))]));
        let physical = vec![
            (id("DP-1"), vec![mode(640, 480, false), mode(1920, 1080, true)], HashMap::new()),
            (id("HDMI-1"), vec![mode(2560, 1440, true)], HashMap::new()),
        ];
        let logical = vec![(2048, 0, 1.0, 1, false, vec![id("DP-1")], HashMap::new()), (0, 0, 1.25, 0, true, vec![id("HDMI-1")], HashMap::new())];
        let m = layout(&physical, &logical, true);
        assert_eq!((m[0].name.as_str(), m[0].width, m[0].height, m[0].primary), ("HDMI-1", 2048, 1152, true));
        assert_eq!((m[1].name.as_str(), m[1].left, m[1].width, m[1].height), ("DP-1", 2048, 1080, 1920));
    }

    #[test]
    fn se_nota_la_misma_pantalla_dos_veces() {
        let s = |left| Stream { node: 1, known: true, monitor: Monitor { name: "x".into(), left, top: 0, width: 10, height: 10, primary: false } };
        assert!(repeated(&[s(0), s(0)]));
        assert!(!repeated(&[s(0), s(1280)]));
    }
}
