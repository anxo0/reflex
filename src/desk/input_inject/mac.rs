//! Ratón y teclado que llegan, en Mac: se mandan a macOS como eventos (`CGEvent`), que
//! necesitan el permiso de Accesibilidad. Sin él no se llega aquí (ver `share_state`).
//!
//! Las teclas van por su sitio y los modificadores por lo que hacen (ver `mac::keymap`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CGPoint, CGRect};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton, CGRectMakeWithDictionaryRepresentation,
    CGScrollEventUnit, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
};

use super::{LAST_POINT, PressedRegistry, STALE_KEY, norm_to_pixel, note_point, note_remote_action, panel_has_focus};
use crate::capture::Monitor;
use crate::input::{InputEvent, InputNotice, MouseButton, seq_is_newer};
use crate::mac::keymap::{self, ALT_GR, CAPS_LOCK, CONTROL, LEFT_ALT, LEFT_COMMAND, LEFT_CTRL, PhysKey, TAB_KEY};
use crate::mac::{access, keyboard};

/// Marca de nuestros eventos, para no tomarlos por la persona de este Mac.
pub const OURS: i64 = 0x5246_4C58;

/// Puntos que se desplaza la pantalla por cada paso de rueda (120), más o menos lo mismo
/// que en Windows.
const WHEEL_POINTS: i32 = 60;
const NOTCH: i32 = 120;

/// Dos clics seguidos en el mismo sitio son un doble clic.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_AREA: i32 = 4;

/// Cada movimiento que llega. Sirve para dejar de empujar el borde en cuanto hay otro.
static MOVES: AtomicU32 = AtomicU32::new(0);

/// Si ese punto está en el borde de la pantalla.
fn on_edge((x, y): (i32, i32), m: &Monitor) -> bool {
    x <= m.left || y <= m.top || x >= m.left + m.width as i32 - 1 || y >= m.top + m.height as i32 - 1
}

/// El Dock escondido, y la barra de menús con una app a pantalla completa, salen al insistir
/// con el ratón contra el borde. El otro equipo solo dice una vez que ha llegado ahí, así que
/// se insiste por él durante medio segundo, si nadie mueve el ratón mientras tanto.
fn push_edge(at: (i32, i32), mine: u32) {
    const EVERY: Duration = Duration::from_millis(16);
    const TIMES: u32 = 32;
    std::thread::spawn(move || {
        let source = CGEventSource::new(CGEventSourceStateID::Private);
        CGEventSource::set_user_data(source.as_deref(), OURS);
        for _ in 0..TIMES {
            std::thread::sleep(EVERY);
            let now = CGEvent::location(CGEvent::new(None).as_deref());
            if MOVES.load(Ordering::Acquire) != mine || (now.x - at.0 as f64).abs() > 1.0 || (now.y - at.1 as f64).abs() > 1.0 {
                return;
            }
            let e = CGEvent::new_mouse_event(source.as_deref(), CGEventType::MouseMoved, CGPoint::new(at.0 as f64, at.1 as f64), CGMouseButton::Left);
            CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
        }
    });
}

/// Una tecla de este Mac: código, si se pulsa, y si es una repetición.
type Step = (u16, bool, bool);

/// Lo que el otro equipo tiene pulsado y qué tecla de este Mac es cada una. `None`: está
/// pulsada allí, pero aquí no hace nada.
#[derive(Default)]
struct Keys(HashMap<PhysKey, Option<u16>>);

impl Keys {
    /// Cambia la tecla que hace una que ya está pulsada.
    fn swap(&mut self, key: PhysKey, to: Option<u16>, out: &mut Vec<Step>) {
        let Some(now) = self.0.get_mut(&key).filter(|now| **now != to) else { return };
        out.extend(now.map(|k| (k, false, false)));
        out.extend(to.map(|k| (k, true, false)));
        *now = to;
    }

    fn event(&mut self, key: PhysKey, down: bool, iso: bool) -> Vec<Step> {
        if !down {
            return self.0.remove(&key).flatten().map(|k| (k, false, false)).into_iter().collect();
        }
        if let Some(held) = self.0.get(&key) {
            // Un modificador no se repite.
            return held.filter(|k| keymap::modifier_bits(*k).is_none()).map(|k| (k, true, true)).into_iter().collect();
        }
        let Some(code) = keymap::from_scan(key, iso) else { return Vec::new() };
        let mut out = Vec::new();
        if key == TAB_KEY {
            // Alt+Tab cambia de app, que aquí es Cmd+Tab. Y Ctrl+Tab, de pestaña: aquí es
            // Control y no Command.
            self.swap(LEFT_CTRL, Some(CONTROL), &mut out);
            self.swap(LEFT_ALT, Some(LEFT_COMMAND), &mut out);
        } else if key == ALT_GR {
            // Windows manda AltGr como Ctrl izquierdo + Alt derecho: ese Ctrl sobra.
            self.swap(LEFT_CTRL, None, &mut out);
        } else if keymap::modifier_bits(code).is_none() && self.0.get(&LEFT_CTRL) == Some(&Some(CONTROL)) {
            self.swap(LEFT_CTRL, Some(LEFT_COMMAND), &mut out);
        }
        self.0.insert(key, Some(code));
        out.push((code, true, false));
        out
    }

    /// Los modificadores que hay puestos, para los demás eventos.
    fn flags(&self) -> u64 {
        self.0.values().flatten().filter_map(|k| keymap::modifier_bits(*k)).fold(0, |all, b| all | b)
    }
}

pub struct Injector {
    enabled: bool,
    pressed: PressedRegistry,
    keys: Keys,
    source: Source,
    last_seq: Option<u32>,
    /// Lo que sobra de la rueda, que aún no llega a un punto.
    wheel: (i32, i32),
    monitor: Option<Monitor>,
    at: (i32, i32),
    down: Vec<MouseButton>,
    /// Último clic: botón, dónde, cuándo y cuántos seguidos van.
    click: Option<(MouseButton, (i32, i32), Instant, i64)>,
}

struct Source(Option<CFRetained<CGEventSource>>);
// SAFETY: solo se usa desde un hilo a la vez.
unsafe impl Send for Source {}

/// Botón, número y los tres tipos de evento: pulsar, soltar y arrastrar.
fn button_types(b: MouseButton) -> (CGMouseButton, CGEventType, CGEventType, CGEventType) {
    use CGEventType as T;
    let other = |n| (CGMouseButton(n), T::OtherMouseDown, T::OtherMouseUp, T::OtherMouseDragged);
    match b {
        MouseButton::Left => (CGMouseButton::Left, T::LeftMouseDown, T::LeftMouseUp, T::LeftMouseDragged),
        MouseButton::Right => (CGMouseButton::Right, T::RightMouseDown, T::RightMouseUp, T::RightMouseDragged),
        MouseButton::Middle => other(2),
        MouseButton::X1 => other(3),
        MouseButton::X2 => other(4),
    }
}

/// Puntos enteros de rueda; lo que sobra se guarda para la próxima.
fn wheel_points(rest: &mut i32, add: i32) -> i32 {
    // Un tope: un número enorme llevaría la página al final de golpe.
    *rest += add.clamp(-20 * NOTCH, 20 * NOTCH) * WHEEL_POINTS;
    let n = *rest / NOTCH;
    *rest %= NOTCH;
    n
}

impl Injector {
    /// Empieza con el control permitido.
    pub fn new() -> Self {
        // Con estado propio: lo que la persona tenga pulsado en su teclado no se mezcla.
        let source = CGEventSource::new(CGEventSourceStateID::Private);
        CGEventSource::set_user_data(source.as_deref(), OURS);
        Self {
            enabled: true,
            pressed: PressedRegistry::default(),
            keys: Keys::default(),
            source: Source(source),
            last_seq: None,
            wheel: (0, 0),
            monitor: None,
            at: (0, 0),
            down: Vec::new(),
            click: None,
        }
    }

    /// Permiso de control. Al quitarlo se suelta todo y se ignora lo que llegue.
    pub fn set_enabled(&mut self, on: bool) {
        if !on {
            self.release_all();
        }
        self.enabled = on;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn apply(&mut self, ev: &InputEvent, monitor: &Monitor) -> Option<InputNotice> {
        self.tick();
        if !self.enabled || !access::accessibility() {
            return None;
        }
        if self.monitor.as_ref().is_some_and(|m| m != monitor) {
            // Otra pantalla: lo que se arrastraba se suelta.
            self.pressed.take_buttons().into_iter().for_each(|b| self.button(b, false));
        }
        self.monitor = Some(monitor.clone());
        match *ev {
            InputEvent::Move { x, y, seq } => {
                // El mismo otra vez es volver a llevar el puntero a su sitio (`local_mouse`).
                if self.last_seq.is_some_and(|last| seq != last && !seq_is_newer(seq, last)) {
                    return None; // llegó tarde por el canal sin orden
                }
                self.last_seq = Some(seq);
                let to = norm_to_pixel(x, y, monitor);
                note_point(to.0, to.1);
                self.move_to(to);
                let mine = MOVES.fetch_add(1, Ordering::AcqRel) + 1;
                if self.down.is_empty() && self.keys.flags() == 0 && on_edge(to, monitor) {
                    push_edge(to, mine);
                }
            }
            // Solo se piden desde Windows (ver `game_mouse`).
            InputEvent::MoveBy { .. } => {}
            InputEvent::Button { .. } | InputEvent::Key { .. } if panel_guard(ev, false).is_some() => return Some(InputNotice::LocalPanel),
            InputEvent::Button { button, down } => {
                if down {
                    self.pressed.button_down(button);
                } else if !self.pressed.button_up(button) {
                    return None; // soltar algo que no pulsamos: no lo tocamos
                }
                self.button(button, down);
            }
            InputEvent::Wheel { dx, dy } => {
                let (h, v) = (wheel_points(&mut self.wheel.0, dx), wheel_points(&mut self.wheel.1, dy));
                if (h, v) != (0, 0) {
                    // En Windows, positivo es a la derecha; aquí, a la izquierda.
                    self.post(CGEvent::new_scroll_wheel_event2(self.source.0.as_deref(), CGScrollEventUnit::Pixel, 2, v, -h, 0), self.keys.flags());
                }
            }
            InputEvent::Key { sc, extended, down } => self.key((sc, extended), down),
            InputEvent::ReleaseAll => self.release_all(),
            InputEvent::CtrlAltDel => {} // en Mac no existe
        }
        None
    }

    fn post(&self, event: Option<CFRetained<CGEvent>>, flags: u64) {
        CGEvent::set_flags(event.as_deref(), CGEventFlags(flags));
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }

    fn move_to(&mut self, to: (i32, i32)) {
        let (kind, button) = self.down.last().map_or((CGEventType::MouseMoved, CGMouseButton::Left), |b| (button_types(*b).3, button_types(*b).0));
        let e = CGEvent::new_mouse_event(self.source.0.as_deref(), kind, CGPoint::new(to.0 as f64, to.1 as f64), button);
        let set = |f, v: i32| CGEvent::set_integer_value_field(e.as_deref(), f, v as i64);
        // Hay programas que miran lo que se mueve y no dónde está.
        set(CGEventField::MouseEventDeltaX, to.0 - self.at.0);
        set(CGEventField::MouseEventDeltaY, to.1 - self.at.1);
        self.at = to;
        self.post(e, self.keys.flags());
    }

    fn button(&mut self, b: MouseButton, down: bool) {
        MOVES.fetch_add(1, Ordering::AcqRel);
        let (number, press, release, _) = button_types(b);
        // La persona puede haber movido el puntero: el clic va donde lo tiene el otro.
        self.at = LAST_POINT.lock().unwrap().unwrap_or(self.at);
        if down {
            let near = |p: (i32, i32)| (p.0 - self.at.0).abs() <= DOUBLE_CLICK_AREA && (p.1 - self.at.1).abs() <= DOUBLE_CLICK_AREA;
            let count = self.click.filter(|(last, at, when, _)| *last == b && near(*at) && when.elapsed() < DOUBLE_CLICK).map_or(1, |c| c.3 + 1);
            self.click = Some((b, self.at, Instant::now(), count));
            self.down.push(b);
        } else {
            self.down.retain(|x| *x != b);
        }
        let e = CGEvent::new_mouse_event(self.source.0.as_deref(), if down { press } else { release }, CGPoint::new(self.at.0 as f64, self.at.1 as f64), number);
        let count = self.click.filter(|c| c.0 == b).map_or(1, |c| c.3);
        CGEvent::set_integer_value_field(e.as_deref(), CGEventField::MouseEventClickState, count);
        self.post(e, self.keys.flags());
    }

    fn key(&mut self, key: PhysKey, down: bool) {
        let (kind, iso) = keyboard::current();
        if down {
            let repeated = self.keys.0.contains_key(&key);
            self.pressed.key_down(key.0, key.1, Instant::now());
            // Bloq Mayús no hace nada como evento: se cambia su estado.
            if keymap::from_scan(key, iso) == Some(CAPS_LOCK) {
                if !repeated {
                    self.keys.0.insert(key, None);
                    keyboard::toggle_caps_lock();
                }
                return;
            }
        } else {
            self.pressed.key_up(key.0, key.1);
        }
        let mut held = self.keys.flags();
        let steps = self.keys.event(key, down, iso);
        for (code, down, repeat) in steps {
            if let Some(bits) = keymap::modifier_bits(code) {
                held = if down { held | bits } else { held & !bits };
            }
            self.post_key(code, down, repeat, held, kind);
        }
    }

    fn post_key(&self, code: u16, down: bool, repeat: bool, held: u64, kind: u32) {
        /// Los que macOS pone según la tecla: teclado numérico y función (flechas, F1...).
        const OF_THE_KEY: u64 = 0x20_0000 | 0x80_0000;
        let e = CGEvent::new_keyboard_event(self.source.0.as_deref(), code, down);
        CGEvent::set_integer_value_field(e.as_deref(), CGEventField::KeyboardEventKeyboardType, kind as i64);
        if repeat {
            CGEvent::set_integer_value_field(e.as_deref(), CGEventField::KeyboardEventAutorepeat, 1);
        }
        let own = CGEvent::flags(e.as_deref()).0 & OF_THE_KEY;
        let caps = if keyboard::caps_lock() { CGEventFlags::MaskAlphaShift.0 } else { 0 };
        self.post(e, own | caps | held);
    }

    /// Suelta todo lo que tengamos pulsado en este Mac.
    pub fn release_all(&mut self) {
        let (keys, buttons) = self.pressed.take_all();
        keys.into_iter().for_each(|k| self.key(k, false));
        buttons.into_iter().for_each(|b| self.button(b, false));
        self.keys = Keys::default();
    }

    /// Suelta las teclas que llevan más de 30 s sin noticias.
    pub fn tick(&mut self) {
        let stale = self.pressed.take_stale(Instant::now(), STALE_KEY);
        if !stale.is_empty() {
            crate::logs::log(format!("Reflex Desk: se sueltan {} teclas pulsadas sin noticias", stale.len()));
            stale.into_iter().for_each(|k| self.key(k, false));
        }
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Lo que se puede tocar del panel desde el otro equipo, en puntos desde la esquina de la
/// ventana: x, y, ancho y alto. Lo apunta la propia ventana.
static FREE: Mutex<Vec<[f32; 4]>> = Mutex::new(Vec::new());

pub fn note_free(areas: Vec<[f32; 4]>) {
    *FREE.lock().unwrap() = areas;
}

/// El panel de Reflex Desk de este Mac no se toca desde fuera. Devuelve el aviso si `ev`
/// es un clic o una tecla que iría al panel.
pub fn panel_guard(ev: &InputEvent, _admin: bool) -> Option<InputNotice> {
    let blocked = match *ev {
        // Donde lo mandó el otro, que puede no haberse aplicado aún, y donde está de verdad.
        InputEvent::Button { down: true, .. } => {
            let asked = LAST_POINT.lock().unwrap().map(|(x, y)| CGPoint::new(x as f64, y as f64));
            asked.into_iter().chain([CGEvent::location(CGEvent::new(None).as_deref())]).any(on_protected_panel)
        }
        InputEvent::Key { down: true, .. } => panel_has_focus(),
        _ => return None,
    };
    note_remote_action();
    blocked.then_some(InputNotice::LocalPanel)
}

fn on_protected_panel(at: CGPoint) -> bool {
    let free = FREE.lock().unwrap();
    our_windows().iter().any(|w| protected(*w, &free, at))
}

fn protected(w: CGRect, free: &[[f32; 4]], at: CGPoint) -> bool {
    let (x, y) = (at.x - w.origin.x, at.y - w.origin.y);
    let inside = |[l, t, w, h]: [f64; 4]| x >= l && y >= t && x < l + w && y < t + h;
    inside([0.0, 0.0, w.size.width, w.size.height]) && !free.iter().any(|f| inside(f.map(f64::from)))
}

/// Las ventanas de esta app que se ven, sin el marco ni los números, que dejan pasar los clics. El panel va siempre encima de las demás, así que no
/// hace falta mirar si algo lo tapa.
fn our_windows() -> Vec<CGRect> {
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else { return Vec::new() };
    // SAFETY: Apple documenta una lista de diccionarios con esas tres claves y esos tipos.
    unsafe {
        let list = list.cast_unchecked::<CFDictionary<CFString, objc2_core_foundation::CFType>>();
        let number = |w: &CFDictionary<CFString, objc2_core_foundation::CFType>, key| w.get(key).and_then(|p| p.downcast_ref::<CFNumber>()?.as_i32());
        list.iter()
            .filter(|w| number(w, kCGWindowOwnerPID) == Some(std::process::id() as i32) && number(w, kCGWindowLayer) != Some(crate::overlay::LEVEL as i32))
            .filter_map(|w| {
                let bounds = w.get(kCGWindowBounds)?;
                let mut r = CGRect::default();
                CGRectMakeWithDictionaryRepresentation(bounds.downcast_ref::<CFDictionary>(), &mut r).then_some(r)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::CGSize;

    use super::*;
    use crate::mac::keymap::LEFT_OPTION;

    const A: PhysKey = (0x1E, false);
    const C: PhysKey = (0x2E, false);
    const TWO: PhysKey = (0x03, false);

    fn all(keys: &mut Keys, events: &[(PhysKey, bool)]) -> Vec<Step> {
        events.iter().flat_map(|&(k, down)| keys.event(k, down, true)).collect()
    }

    #[test]
    fn ctrl_c_es_cmd_c() {
        let mut k = Keys::default();
        assert_eq!(all(&mut k, &[(LEFT_CTRL, true), (C, true)]), [(LEFT_COMMAND, true, false), (0x08, true, false)]);
        assert_eq!(k.flags() & keymap::COMMAND_FLAG, keymap::COMMAND_FLAG);
        // Mantenida se repite; el modificador, no.
        assert_eq!(all(&mut k, &[(LEFT_CTRL, true), (C, true)]), [(0x08, true, true)]);
        assert_eq!(all(&mut k, &[(C, false), (LEFT_CTRL, false)]), [(0x08, false, false), (LEFT_COMMAND, false, false)]);
        assert_eq!((k.flags(), all(&mut k, &[(A, false)])), (0, vec![]));
    }

    #[test]
    fn altgr_de_windows_es_solo_option() {
        // AltGr+2, la @: Windows manda antes un Ctrl, y lo repite.
        let mut k = Keys::default();
        let steps = all(&mut k, &[(LEFT_CTRL, true), (ALT_GR, true), (LEFT_CTRL, true), (ALT_GR, true), (TWO, true)]);
        assert_eq!(steps, [(LEFT_COMMAND, true, false), (LEFT_COMMAND, false, false), (0x3D, true, false), (0x13, true, false)]);
        assert_eq!(k.flags() & keymap::COMMAND_FLAG, 0);
        assert_eq!(all(&mut k, &[(TWO, false), (LEFT_CTRL, false), (ALT_GR, false)]), [(0x13, false, false), (0x3D, false, false)]);
    }

    #[test]
    fn cambiar_de_app_y_de_pestana() {
        let mut k = Keys::default();
        let tab = keymap::TAB;
        assert_eq!(all(&mut k, &[(LEFT_ALT, true), (TAB_KEY, true)]), [(LEFT_OPTION, true, false), (LEFT_OPTION, false, false), (LEFT_COMMAND, true, false), (tab, true, false)]);
        assert_eq!(all(&mut k, &[(TAB_KEY, false), (LEFT_ALT, false)]), [(tab, false, false), (LEFT_COMMAND, false, false)]);
        // Ctrl+Tab, y sin soltar Ctrl, Ctrl+C.
        assert_eq!(all(&mut k, &[(LEFT_CTRL, true), (TAB_KEY, true)]), [(LEFT_COMMAND, true, false), (LEFT_COMMAND, false, false), (CONTROL, true, false), (tab, true, false)]);
        assert_eq!(all(&mut k, &[(TAB_KEY, false), (C, true)]), [(tab, false, false), (CONTROL, false, false), (LEFT_COMMAND, true, false), (0x08, true, false)]);
        assert_eq!(all(&mut k, &[(C, false), (LEFT_CTRL, false)]), [(0x08, false, false), (LEFT_COMMAND, false, false)]);
    }

    #[test]
    fn la_rueda_no_pierde_lo_que_sobra() {
        let mut r = 0;
        assert_eq!((wheel_points(&mut r, 120), wheel_points(&mut r, -240)), (60, -120));
        assert_eq!((wheel_points(&mut r, 1), wheel_points(&mut r, 1)), (0, 1));
        assert_eq!(wheel_points(&mut 0, i32::MAX), 1200);
    }

    #[test]
    fn el_borde_de_la_pantalla() {
        let m = Monitor { name: "x".into(), left: -1920, top: 100, width: 1920, height: 1080, primary: false };
        assert!(on_edge((-1920, 500), &m) && on_edge((-1, 500), &m) && on_edge((-900, 100), &m) && on_edge((-900, 1179), &m));
        assert!(!on_edge((-1919, 101), &m) && !on_edge((-2, 1178), &m));
    }

    #[test]
    fn el_panel_solo_se_toca_donde_se_puede() {
        let w = CGRect::new(CGPoint::new(1000.0, 500.0), CGSize::new(372.0, 400.0));
        let free = [[300.0, 20.0, 40.0, 40.0]];
        let at = |x, y| protected(w, &free, CGPoint::new(x, y));
        assert!(at(1010.0, 510.0) && at(1371.0, 899.0));
        assert!(!at(1310.0, 530.0) && !at(999.0, 510.0) && !at(1372.0, 510.0));
    }
}
