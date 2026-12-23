//! Juegos que atrapan el ratón (cámara en primera persona).
//!
//! Esos juegos esconden el puntero y solo miran cuánto se mueve el ratón: mandarles una
//! posición absoluta hace que la cámara gire sin control. Cuando el PC ayudado ve que un
//! programa ha atrapado el ratón ([`Detector`]) avisa por `ctl` ([`encode_state`]) y quien
//! ayuda encierra su puntero y pasa a mandar lo que se mueve ([`Grab`]). Al salir del juego
//! vuelve todo solo.
//!
//! Lo que se mueve va por `pos`, que no espera a paquetes perdidos, pero como totales desde
//! que se atrapó ([`Totals`]): si uno se pierde, el siguiente ya lo incluye. Delante de cada
//! clic va también por `ctl`, para que caiga donde toca. Las versiones que no conocen estos
//! mensajes los ignoran y siguen con posiciones absolutas.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::i18n::t as tr;
use crate::input::{InputEvent, MouseButton, seq_is_newer};
use crate::rtc::Channel;
use crate::session_io::Shared;

#[cfg(windows)]
mod win;
#[cfg(windows)]
use self::win as sys;
#[cfg(windows)]
pub use self::win::escape_key;
#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use self::other as sys;

const SUPPORTED: bool = cfg!(windows);

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// --- Mensajes ------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct StateMessage {
    t: String,
    on: bool,
}

const STATE_TAG: &str = "game";

/// Aviso para quien ayuda: un programa ha atrapado el ratón, o lo ha soltado.
pub fn encode_state(on: bool) -> Vec<u8> {
    serde_json::to_vec(&StateMessage { t: STATE_TAG.into(), on }).unwrap_or_default()
}

pub fn decode_state(data: &[u8]) -> Option<bool> {
    let m: StateMessage = serde_json::from_slice(data).ok()?;
    (m.t == STATE_TAG).then_some(m.on)
}

/// Lo que se ha movido el ratón desde que se atrapó. `g`: qué vez es; `n`: orden.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "in", rename = "mr")]
struct Totals {
    g: u32,
    n: u32,
    x: i32,
    y: i32,
}

impl Totals {
    fn new(g: u32) -> Self {
        Self { g, n: 0, x: 0, y: 0 }
    }

    fn add(&mut self, dx: i32, dy: i32) {
        self.x = self.x.wrapping_add(dx);
        self.y = self.y.wrapping_add(dy);
    }

    /// El mensaje siguiente, con el total de ahora.
    fn next(&mut self) -> Vec<u8> {
        self.n = self.n.wrapping_add(1);
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// Saca de los totales lo que falta por mover.
#[derive(Default)]
struct Receiver(Option<Totals>);

impl Receiver {
    fn take(&mut self, t: Totals) -> Option<(i32, i32)> {
        let from = match self.0 {
            Some(l) if l.g == t.g => l,
            Some(l) if !seq_is_newer(t.g, l.g) => return None,
            _ => Totals::new(t.g),
        };
        if !seq_is_newer(t.n, from.n) {
            return None; // llegó tarde
        }
        self.0 = Some(t);
        let cut = |now: i32, was: i32| now.wrapping_sub(was).clamp(-20_000, 20_000);
        Some((cut(t.x, from.x), cut(t.y, from.y)))
    }
}

// --- PC ayudado: saber si un programa ha atrapado el ratón ------------------------

/// Zona de la que un programa no deja salir al puntero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Clip {
    #[default]
    None,
    /// Una parte del escritorio (la ventana del juego).
    Zone,
    /// Unos pocos píxeles: no se puede mover.
    Point,
}

/// Lo que se ve del ratón en un momento.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    /// Ventana de delante. 0: ninguna, la nuestra o una a la que no llegamos.
    window: isize,
    /// Ocupa toda una pantalla.
    full: bool,
    /// Puntero escondido. `None`: no se sabe (sin ratón enchufado nunca se ve).
    hidden: Option<bool>,
    clip: Clip,
    at: (i32, i32),
    /// Último sitio al que lo ha llevado el otro PC.
    asked: Option<(i32, i32)>,
}

fn far(a: (i32, i32), b: (i32, i32), px: i32) -> bool {
    (a.0 - b.0).abs() > px || (a.1 - b.1).abs() > px
}

/// Decide si el ratón está atrapado. Que el puntero esté escondido no basta: también lo
/// esconden un vídeo o al escribir, pero esos lo enseñan en cuanto se mueve.
#[derive(Default)]
struct Detector {
    on: bool,
    window: isize,
    hidden_since: Option<Instant>,
    point_since: Option<Instant>,
    /// Desde cuándo no hay motivo para seguir.
    loose_since: Option<Instant>,
    last_at: Option<(i32, i32)>,
    /// Movimientos vistos con el puntero escondido.
    moves: VecDeque<Instant>,
    /// Sitio al que el programa devuelve el puntero, la última posición pedida lejos de él
    /// y cuántas veces seguidas.
    home: Option<(i32, i32)>,
    away: Option<(i32, i32)>,
    returns: u32,
    returned_at: Option<Instant>,
}

impl Detector {
    fn push(&mut self, l: Look, now: Instant) -> bool {
        if l.window != self.window {
            *self = Self { window: l.window, ..Self::default() };
        }
        if l.window == 0 {
            return false;
        }
        let hidden = l.hidden == Some(true);
        let since = |s: &mut Option<Instant>, yes: bool| {
            if !yes {
                *s = None;
                return None;
            }
            Some(now.saturating_duration_since(*s.get_or_insert(now)))
        };
        let hid = since(&mut self.hidden_since, hidden);
        let point = since(&mut self.point_since, l.clip == Clip::Point);
        self.watch_returns(&l, now);
        if !hidden {
            self.moves.clear();
        } else if self.last_at.is_some_and(|p| far(p, l.at, 1)) {
            self.moves.push_back(now);
        }
        while self.moves.front().is_some_and(|t| now.saturating_duration_since(*t) > ms(1000)) {
            self.moves.pop_front();
        }
        self.last_at = Some(l.at);

        let returns = self.returns >= 3;
        if self.on {
            let holds = hidden || (l.hidden.is_none() && l.clip != Clip::None);
            if since(&mut self.loose_since, !holds).is_some_and(|t| t >= ms(150)) {
                *self = Self { window: l.window, ..Self::default() };
            }
            return self.on;
        }
        // Escondido pese a moverse un buen rato y a pantalla completa: no es un vídeo.
        let stubborn = l.full && self.moves.len() >= 8 && self.moves.front().is_some_and(|t| now.saturating_duration_since(*t) >= ms(400));
        self.on = match hid {
            Some(t) => stubborn || t >= if l.clip == Clip::Point || returns { ms(80) } else if l.clip == Clip::Zone { ms(250) } else { Duration::MAX },
            // A la vista no es un juego, aunque algo lo tenga encerrado: eso lo suelta `Injector`.
            None => l.hidden.is_none() && (point.is_some_and(|t| t >= ms(250)) || (l.clip == Clip::Zone && returns)),
        };
        self.on
    }

    /// Cuenta las veces que se pide llevar el puntero lejos y aparece en el mismo sitio.
    fn watch_returns(&mut self, l: &Look, now: Instant) {
        if self.returned_at.is_some_and(|t| now.saturating_duration_since(t) > ms(1000)) {
            (self.returns, self.returned_at) = (0, None);
        }
        let Some(asked) = l.asked else { return };
        match self.home {
            Some(h) if !far(h, l.at, 2) => {
                if far(asked, h, 8) && self.away.is_none_or(|a| far(a, asked, 2)) {
                    self.away = Some(asked);
                    self.returns += 1;
                    self.returned_at = Some(now);
                }
            }
            // Donde se pidió: el programa aún no lo ha devuelto.
            Some(_) if !far(asked, l.at, 2) => {}
            _ => (self.home, self.away, self.returns) = (Some(l.at), None, 0),
        }
    }
}

/// Si ahora mismo hay un programa con el ratón de este PC atrapado: lo que se mueva el
/// puntero es cosa suya.
static CAPTURED: AtomicBool = AtomicBool::new(false);

pub fn captured_here() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

#[derive(Default)]
struct Helped {
    watch: sys::Watch,
    detector: Detector,
    receiver: Receiver,
    on: bool,
    /// Cuándo mandó el otro PC lo que se mueve: sus posiciones absolutas de esos momentos
    /// sobran.
    relative: Option<Instant>,
    looked: Option<Instant>,
    told: Option<Instant>,
}

/// Lo que comparte la sesión, en los dos PC.
#[derive(Default)]
pub struct Game {
    helped: Mutex<Helped>,
    /// Que ayuda: última vez que el otro PC dijo que el ratón está atrapado.
    heard: Mutex<Option<Instant>>,
}

impl Drop for Game {
    fn drop(&mut self) {
        if self.helped.get_mut().is_ok_and(|h| h.on) {
            CAPTURED.store(false, Ordering::Relaxed);
        }
    }
}

impl Game {
    /// Ayudado: mira el ratón y avisa si cambia. `admin`: también llegamos a las ventanas
    /// de administrador.
    pub fn tick(&self, control: bool, admin: bool, reply: &mut Vec<(Channel, Vec<u8>)>) {
        if !SUPPORTED || cfg!(test) {
            return;
        }
        let (mut h, now) = (self.helped.lock().unwrap(), Instant::now());
        if h.looked.is_some_and(|t| now.duration_since(t) < ms(8)) {
            return;
        }
        h.looked = Some(now);
        let look = if control { h.watch.look(admin) } else { Look::default() };
        h.step(look, now, reply);
    }

    /// Ayudado: lee un evento de ratón o teclado. `Some(None)`: era uno, pero no hay nada
    /// que hacer con él.
    pub fn decode(&self, data: &[u8]) -> Option<Option<InputEvent>> {
        if let Ok(t) = serde_json::from_slice::<Totals>(data) {
            let mut h = self.helped.lock().unwrap();
            let moved = h.receiver.take(t).filter(|_| h.on);
            if moved.is_some() {
                h.relative = Some(Instant::now());
            }
            return Some(moved.map(|(dx, dy)| InputEvent::MoveBy { dx, dy }));
        }
        let ev = InputEvent::decode(data)?;
        Some(match ev {
            // Solo sale de los totales, y solo con el ratón atrapado.
            InputEvent::MoveBy { .. } => None,
            InputEvent::Move { .. } if self.helped.lock().unwrap().relative.is_some_and(|t| t.elapsed() < ms(1000)) => None,
            ev => Some(ev),
        })
    }

    /// Si con el movimiento `newer` sobra `older`, que iba justo antes. Los totales llevan
    /// dentro lo anterior y una posición tapa a la otra.
    pub fn replaces(newer: &[u8], older: &[u8]) -> bool {
        if let (Ok(b), Ok(a)) = (serde_json::from_slice::<Totals>(newer), serde_json::from_slice::<Totals>(older)) {
            return a.g == b.g && seq_is_newer(b.n, a.n);
        }
        matches!((InputEvent::decode(newer), InputEvent::decode(older)), (Some(InputEvent::Move { seq: b, .. }), Some(InputEvent::Move { seq: a, .. })) if seq_is_newer(b, a))
    }

    /// Que ayuda: atiende el aviso del otro PC. `true` si era eso.
    pub fn on_state(&self, data: &[u8]) -> bool {
        let Some(on) = decode_state(data) else { return false };
        *self.heard.lock().unwrap() = on.then(Instant::now);
        true
    }

    /// Que ayuda: el ratón del otro PC está atrapado. Si deja de repetirlo, ya no.
    fn captured(&self) -> bool {
        SUPPORTED && self.heard.lock().unwrap().is_some_and(|t| t.elapsed() < ms(3500))
    }
}

impl Helped {
    fn step(&mut self, look: Look, now: Instant, reply: &mut Vec<(Channel, Vec<u8>)>) {
        let on = self.detector.push(look, now);
        if on != self.on {
            (self.on, self.relative) = (on, None);
            CAPTURED.store(on, Ordering::Relaxed);
        } else if !on || self.told.is_some_and(|t| now.duration_since(t) < ms(1000)) {
            return;
        }
        // Se repite mientras dura: si se corta, quien ayuda recupera su ratón.
        self.told = Some(now);
        reply.push((Channel::Ctl, encode_state(on)));
    }
}

// --- PC que ayuda: encerrar el puntero y mandar lo que se mueve ---------------------

/// Cuándo mandar: enseguida, pero juntando lo que llega más seguido que `EVERY`, y unas
/// pocas veces más al parar por si se perdió el último.
struct Pacer {
    sent: Option<Instant>,
    pending: bool,
    repeats: usize,
}

const EVERY: Duration = ms(4);
const REPEAT: [Duration; 3] = [ms(15), ms(40), ms(120)];

impl Default for Pacer {
    fn default() -> Self {
        Self { sent: None, pending: false, repeats: REPEAT.len() }
    }
}

impl Pacer {
    fn moved(&mut self) {
        self.pending = true;
    }

    /// Cuánto falta para mandar. `None`: no hay nada.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let gap = if self.pending { EVERY } else { *REPEAT.get(self.repeats)? };
        Some(self.sent.map_or(Duration::ZERO, |t| (t + gap).saturating_duration_since(now)))
    }

    fn sent(&mut self, now: Instant) {
        self.repeats = if self.pending { 0 } else { self.repeats + 1 };
        (self.sent, self.pending) = (Some(now), false);
    }
}

/// Ctrl + Alt (el izquierdo: con AltGr se escribe) + Z suelta el ratón.
fn is_escape(pressed: &HashSet<(u16, bool)>, vk: u32) -> bool {
    let has = |sc, ext| pressed.contains(&(sc, ext));
    vk == 0x5A && (has(0x1D, false) || has(0x1D, true)) && has(0x38, false) && !has(0x38, true)
}

/// Cuándo tiene que estar encerrado el puntero.
#[derive(Default)]
struct Policy {
    captured: bool,
    /// Se soltó a propósito: no se vuelve a encerrar hasta hacer clic en la imagen.
    paused: bool,
}

impl Policy {
    fn set_captured(&mut self, on: bool) {
        self.captured = on;
        self.paused &= on;
    }

    /// `ready`: la ventana está delante y el ratón es nuestro. `over`: está sobre la imagen.
    fn hold(&mut self, ready: bool, over: bool, holding: bool, escaped: bool) -> bool {
        self.paused |= escaped && self.captured;
        self.captured && ready && !self.paused && (holding || over)
    }
}

/// El ratón de este PC mientras el otro lo tiene atrapado. Sin él se comporta como si no
/// existiera.
#[derive(Default)]
pub struct Grab {
    hold: Option<sys::Hold>,
    policy: Policy,
    /// Última posición que no se mandó: al salir del juego el puntero va ahí.
    skipped: Option<InputEvent>,
    /// Botones del clic que solo sirve para volver a entrar.
    eaten: HashSet<MouseButton>,
    /// No se pudo encerrar: se sigue con posiciones absolutas.
    broken: bool,
    told: Option<Instant>,
}

impl Grab {
    /// Suelta el ratón y olvida lo de esta sesión.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Al empezar cada fotograma, antes de pasar los eventos por [`Self::filter`]. Dice si
    /// un juego del otro PC tiene el ratón atrapado.
    pub fn begin(&mut self, io: Option<&Shared>, send: &dyn Fn(InputEvent)) -> bool {
        let on = !self.broken && io.is_some_and(|io| io.game.captured());
        self.policy.set_captured(on);
        if !on {
            self.hold = None;
            if let Some(ev) = self.skipped.take() {
                send(ev);
            }
        }
        on
    }

    /// Lo que se manda de verdad de un evento del ratón.
    pub fn filter(&mut self, ev: InputEvent) -> Option<InputEvent> {
        match ev {
            InputEvent::Button { button, down: false } if self.eaten.remove(&button) => None,
            _ if !self.policy.captured => Some(ev),
            InputEvent::Move { .. } => {
                self.skipped = Some(ev);
                None
            }
            InputEvent::Button { button, down: true } if self.policy.paused => {
                self.policy.paused = false;
                self.eaten.insert(button);
                None
            }
            ev => {
                // Lo movido hasta ahora tiene que llegar antes que el clic.
                if let (Some(h), InputEvent::Button { .. } | InputEvent::Wheel { .. }) = (&self.hold, &ev) {
                    h.flush();
                }
                Some(ev)
            }
        }
    }

    /// Al terminar el fotograma: encierra o suelta el puntero. `ready`: la ventana está
    /// delante y el ratón no está sobre la barra.
    pub fn update(&mut self, ctx: &egui::Context, io: Option<&Shared>, image: egui::Rect, ready: bool, sink: Option<impl Fn(Channel, Vec<u8>) + Send + Sync + 'static>) {
        let (Some(io), Some(sink)) = (io, sink) else { return };
        if self.hold.as_ref().is_some_and(|h| !h.alive()) {
            self.hold = None;
        }
        let escaped = sys::take_escape();
        let over = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| image.contains(p));
        if !self.policy.hold(ready && !io.mouse_busy(), over, self.hold.is_some(), escaped) {
            self.hold = None;
            if escaped && self.policy.paused {
                io.notice(tr("Ratón suelto. Haz clic en la imagen para volver al juego.", "Mouse released. Click the image to go back to the game."));
            }
            return;
        }
        let c = image.center() * ctx.pixels_per_point();
        let point = (c.x.round() as i32, c.y.round() as i32);
        if let Some(h) = &self.hold {
            h.keep(point);
            return;
        }
        match sys::Hold::start(point, sink) {
            Ok(h) => {
                self.hold = Some(h);
                if self.told.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
                    self.told = Some(Instant::now());
                    io.notice(tr("El juego usa el ratón. Pulsa Ctrl+Alt+Z para soltarlo.", "The game is using the mouse. Press Ctrl+Alt+Z to release it."));
                }
            }
            Err(e) => {
                self.broken = true;
                crate::logs::log(format!("Ratón: no se pudo pasar a movimiento relativo ({e:#})"));
            }
        }
    }

    /// Después de elegir la forma del puntero: escondido dentro del juego, y a la vista si
    /// se ha soltado (el del otro PC sigue escondido).
    pub fn cursor(&self, ctx: &egui::Context, image: egui::Rect) {
        if self.hold.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else if self.policy.paused && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| image.contains(p)) {
            ctx.set_cursor_icon(egui::CursorIcon::Default);
        }
    }
}

#[cfg(test)]
mod tests;
