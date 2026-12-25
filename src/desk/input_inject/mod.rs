//! Ratón y teclado que llegan del otro PC. Aquí está lo común: las posiciones, el
//! registro de lo pulsado y los últimos clics. `Injector`, que los aplica de verdad, y
//! `panel_guard` van en el archivo de cada sistema.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::capture::Monitor;
use crate::input::{InputEvent, MouseButton};

#[cfg(windows)]
mod relative;
#[cfg(windows)]
pub use self::relative::can_reach;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{EXTRA_INFO, Injector, panel_guard};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::{Injector, OURS, note_free, panel_guard};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{Injector, panel_guard};

/// Una tecla pulsada sin noticias durante este tiempo se suelta sola.
pub const STALE_KEY: Duration = Duration::from_secs(30);

/// Píxel del escritorio virtual para una posición normalizada (0 a 1) sobre el monitor.
pub fn norm_to_pixel(x: f32, y: f32, m: &Monitor) -> (i32, i32) {
    let axis = |v: f32, start: i32, len: u32| -> i32 {
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        start + (v * (len.max(1) - 1) as f32).round() as i32
    };
    (axis(x, m.left, m.width), axis(y, m.top, m.height))
}

/// Teclas y botones que hemos dejado pulsados en este PC.
#[derive(Default)]
pub struct PressedRegistry {
    keys: HashMap<(u16, bool), Instant>,
    buttons: HashSet<MouseButton>,
}

impl PressedRegistry {
    /// Apunta una pulsación (o una repetición, que renueva la hora).
    pub fn key_down(&mut self, sc: u16, extended: bool, now: Instant) {
        self.keys.insert((sc, extended), now);
    }

    /// Quita una tecla. `true` si estaba pulsada.
    pub fn key_up(&mut self, sc: u16, extended: bool) -> bool {
        self.keys.remove(&(sc, extended)).is_some()
    }

    /// Saca las teclas que llevan más de `max` sin noticias.
    pub fn take_stale(&mut self, now: Instant, max: Duration) -> Vec<(u16, bool)> {
        let stale: Vec<(u16, bool)> = self.keys.iter().filter(|(_, t)| now.saturating_duration_since(**t) > max).map(|(k, _)| *k).collect();
        for k in &stale {
            self.keys.remove(k);
        }
        stale
    }

    pub fn button_down(&mut self, b: MouseButton) {
        self.buttons.insert(b);
    }

    pub fn button_up(&mut self, b: MouseButton) -> bool {
        self.buttons.remove(&b)
    }

    /// Saca todo lo pulsado: teclas y botones.
    pub fn take_all(&mut self) -> (Vec<(u16, bool)>, Vec<MouseButton>) {
        let mut keys: Vec<(u16, bool)> = self.keys.drain().map(|(k, _)| k).collect();
        keys.sort();
        let mut buttons: Vec<MouseButton> = self.buttons.drain().collect();
        buttons.sort_by_key(|b| *b as u8);
        (keys, buttons)
    }

    /// Saca solo los botones del ratón pulsados.
    pub fn take_buttons(&mut self) -> Vec<MouseButton> {
        self.buttons.drain().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.buttons.is_empty()
    }
}

/// Último punto (píxeles del escritorio virtual) al que el otro PC llevó el ratón. El
/// panel se protege mirando este punto y no `GetCursorPos`: el movimiento inyectado
/// puede no haberse aplicado aún cuando llega el clic, y entonces el cursor real
/// estaría en otro sitio.
static LAST_POINT: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

/// Cuándo hizo clic por última vez el otro PC.
static LAST_REMOTE_CLICK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Si el otro PC ha hecho clic hace poco: lo que se pulse ahora en el panel puede ser
/// suyo y no de la persona de delante.
pub fn remote_click_recent() -> bool {
    LAST_REMOTE_CLICK.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(2))
}

/// Apunta que el otro PC acaba de pulsar algo.
fn note_remote_action() {
    *LAST_REMOTE_CLICK.lock().unwrap() = Some(Instant::now());
}

/// Si la ventana de Reflex Desk tiene el foco y si tiene el puntero encima. Lo apunta la
/// propia ventana; hace falta donde el sistema no deja preguntarlo (Wayland).
static PANEL: (AtomicBool, AtomicBool) = (AtomicBool::new(false), AtomicBool::new(false));

pub fn note_panel(focus: bool, pointer: bool) {
    PANEL.0.store(focus, Ordering::Release);
    PANEL.1.store(pointer, Ordering::Release);
}

fn panel_has_focus() -> bool {
    PANEL.0.load(Ordering::Acquire)
}

fn panel_has_pointer() -> bool {
    PANEL.1.load(Ordering::Acquire)
}

/// Si el puntero está en la esquina `corner` y el otro PC lo dejó lejos de ella: lo ha
/// recolocado un programa.
#[cfg(windows)]
pub fn jumped_to(corner: (i32, i32), at: (i32, i32), from: (i32, i32)) -> bool {
    (at.0 - corner.0).abs() <= 40 && (at.1 - corner.1).abs() <= 40 && ((from.0 - corner.0).abs() > 100 || (from.1 - corner.1).abs() > 100)
}

/// Cuándo movió el ratón por última vez el otro PC.
static LAST_MOVE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

#[cfg(windows)]
pub fn remote_moved_recently() -> bool {
    LAST_MOVE.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(1))
}

fn note_point(x: i32, y: i32) {
    // Volver a llevarlo al mismo sitio (`left_its_place`) no es que lo mueva el otro PC.
    if LAST_POINT.lock().unwrap().replace((x, y)) != Some((x, y)) {
        *LAST_MOVE.lock().unwrap() = Some(Instant::now());
    }
}

/// Último sitio al que el otro PC llevó el ratón.
#[cfg(any(windows, target_os = "macos"))]
pub fn last_point() -> Option<(i32, i32)> {
    *LAST_POINT.lock().unwrap()
}

/// Anota a dónde lleva el ratón un evento (para cuando lo aplica la copia elevada).
pub fn note_move(ev: &InputEvent, monitor: &Monitor) {
    if let InputEvent::Move { x, y, .. } = *ev {
        let (px, py) = norm_to_pixel(x, y, monitor);
        note_point(px, py);
    } else if let InputEvent::MoveBy { .. } = *ev {
        *LAST_MOVE.lock().unwrap() = Some(Instant::now());
        *LAST_POINT.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, width: u32, height: u32) -> Monitor {
        Monitor { name: "prueba".into(), left, top, width, height, primary: false }
    }

    #[test]
    fn normalizado_a_pixel() {
        let m = monitor(1920, -200, 2560, 1440);
        assert_eq!(norm_to_pixel(0.0, 0.0, &m), (1920, -200));
        assert_eq!(norm_to_pixel(1.0, 1.0, &m), (1920 + 2559, -200 + 1439));
        assert_eq!(norm_to_pixel(0.5, 0.5, &m), (1920 + 1280, -200 + 720));
        // Fuera de rango o NaN: se recorta.
        assert_eq!(norm_to_pixel(-3.0, 7.0, &m), (1920, -200 + 1439));
        assert_eq!(norm_to_pixel(f32::NAN, 0.0, &m), (1920, -200));
    }

    #[test]
    fn registro_de_pulsadas() {
        let t0 = Instant::now();
        let mut r = PressedRegistry::default();
        assert!(r.is_empty());
        r.key_down(0x1D, false, t0); // Ctrl izquierdo
        r.key_down(0x38, true, t0); // AltGr
        r.button_down(MouseButton::Left);
        assert!(!r.is_empty());
        assert!(r.key_up(0x38, true));
        assert!(!r.key_up(0x38, true));
        assert!(!r.key_up(0x38, false)); // Alt izquierdo es otra tecla
        let (keys, buttons) = r.take_all();
        assert_eq!(keys, vec![(0x1D, false)]);
        assert_eq!(buttons, vec![MouseButton::Left]);
        assert!(r.is_empty());
    }

    #[test]
    fn teclas_olvidadas_se_sueltan_a_los_30_s() {
        let t0 = Instant::now();
        let mut r = PressedRegistry::default();
        r.key_down(0x2A, false, t0); // Mayúsculas
        r.key_down(0x1E, false, t0); // A
        // A sigue repitiéndose: renueva su hora.
        r.key_down(0x1E, false, t0 + Duration::from_secs(25));
        assert!(r.take_stale(t0 + Duration::from_secs(29), STALE_KEY).is_empty());
        assert_eq!(r.take_stale(t0 + Duration::from_secs(31), STALE_KEY), vec![(0x2A, false)]);
        assert!(r.take_stale(t0 + Duration::from_secs(31), STALE_KEY).is_empty());
        assert_eq!(r.take_stale(t0 + Duration::from_secs(56), STALE_KEY), vec![(0x1E, false)]);
        assert!(r.is_empty());
    }
}
