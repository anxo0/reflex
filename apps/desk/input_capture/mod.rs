//! Captura de ratón y teclado en el PC que ayuda.
//!
//! Ratón: lo da egui. `PointerTranslator` convierte los eventos de puntero del
//! fotograma (posición sobre el rectángulo de la imagen, botones, rueda) a `InputEvent`.
//! En Windows, los movimientos los da `MouseCapture` sin esperar al fotograma.
//! Teclado: `KeyboardCapture`, en el archivo de cada sistema.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::input::{InputEvent, MouseButton};

#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win_mouse;
#[cfg(windows)]
pub use self::win_mouse::{Area, MouseCapture, set_window};
#[cfg(windows)]
pub use self::win::{KeyboardCapture, attach_window};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{KeyboardCapture, attach_window, window};

/// Tecla física: código de escaneo y si es extendida.
pub type PhysKey = (u16, bool);

/// A dónde va una tecla que se pulsa controlando otro PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Remote,
    Local,
    /// Se queda aquí, y también los modificadores que ya se le habían mandado al otro PC.
    HandOver,
}

pub fn is_modifier((sc, _): PhysKey) -> bool {
    matches!(sc, 0x1D | 0x38 | 0x2A | 0x36 | 0x5B | 0x5C)
}

/// Decide a dónde va la pulsación de `key`. `system`: los atajos del sistema van al otro
/// PC. `sent`: lo que él tiene pulsado por nosotros. `kept`: lo pulsado que se quedó aquí.
pub fn route(system: bool, sent: &HashSet<PhysKey>, kept: &HashSet<PhysKey>, key: PhysKey) -> Route {
    // Un atajo que empezó aquí acaba aquí, aunque la opción cambie a medias.
    if !kept.is_empty() {
        return Route::Local;
    }
    if system {
        return Route::Remote;
    }
    let held = |sc, extended| sent.contains(&(sc, extended));
    let ctrl = held(0x1D, false) || held(0x1D, true);
    // AltGr llega como Ctrl izquierdo + Alt derecho, y no es ni Ctrl ni Alt.
    let altgr = held(0x38, true) && ctrl;
    let alt = held(0x38, false) || held(0x38, true) && !altgr;
    let ours = match key {
        (0x5B | 0x5C, true) => true,
        (0x0F, false) => alt,
        (0x01, false) => alt || ctrl && !altgr,
        _ => false,
    };
    if !ours {
        Route::Remote
    } else if sent.iter().any(|k| is_modifier(*k)) {
        Route::HandOver
    } else {
        Route::Local
    }
}

/// Unidades de Windows por línea de rueda (`WHEEL_DELTA`).
const WHEEL_DELTA: f32 = 120.0;
/// Puntos de egui que equivalen a un paso de rueda, para los paneles táctiles.
const POINTS_PER_NOTCH: f32 = 40.0;
/// Pasos de rueda por página.
const NOTCHES_PER_PAGE: f32 = 3.0;

/// El último movimiento mandado y su número. Uno solo para todo el que mande movimientos:
/// el otro PC descarta los que llegan con un número viejo.
#[derive(Default)]
pub struct MoveLog {
    seq: u32,
    last: Option<(f32, f32)>,
}

impl MoveLog {
    /// El movimiento a `p`, o nada si el puntero ya está ahí.
    fn next(&mut self, p: (f32, f32)) -> Option<InputEvent> {
        if self.last == Some(p) {
            return None;
        }
        self.last = Some(p);
        self.seq = self.seq.wrapping_add(1);
        Some(InputEvent::Move { x: p.0, y: p.1, seq: self.seq })
    }
}

/// Hay que tenerlo cogido hasta haber mandado: el orden de los números es el de salida.
pub type SharedMoves = Arc<Mutex<MoveLog>>;

/// Convierte el puntero de egui en `InputEvent` para el monitor que se ve en la imagen.
/// Guarda los botones pulsados (para soltarlos aunque se suelten fuera de la imagen),
/// el número de secuencia de los movimientos y los restos de rueda.
#[derive(Default)]
pub struct PointerTranslator {
    moves: SharedMoves,
    pressed: HashSet<MouseButton>,
    wheel_rest: (f32, f32),
}

impl PointerTranslator {
    pub fn new() -> Self {
        Self::default()
    }

    /// El contador de movimientos, para compartirlo con `MouseCapture`.
    pub fn moves(&self) -> SharedMoves {
        self.moves.clone()
    }

    /// Lee los eventos de puntero del fotograma. `image` es el rectángulo (en puntos de
    /// egui) donde se pinta la imagen del monitor remoto.
    pub fn translate(&mut self, input: &egui::InputState, image: egui::Rect) -> Vec<InputEvent> {
        self.translate_events(&input.events, input.pointer.hover_pos(), image)
    }

    /// Igual que `translate`, a partir de la lista de eventos y la posición del puntero.
    pub fn translate_events(&mut self, events: &[egui::Event], hover: Option<egui::Pos2>, image: egui::Rect) -> Vec<InputEvent> {
        let mut out = Vec::new();
        self.send_events(events, hover, image, true, |ev| out.push(ev));
        out
    }

    /// Lo mismo, mandándolo sobre la marcha sin que otro movimiento se cuele en medio. Sin
    /// `moves`, los movimientos los manda otro y aquí solo salen los de los botones.
    pub fn send_events(&mut self, events: &[egui::Event], hover: Option<egui::Pos2>, image: egui::Rect, moves: bool, mut send: impl FnMut(InputEvent)) {
        if image.width() <= 0.0 || image.height() <= 0.0 {
            return;
        }
        let log = self.moves.clone();
        let mut log = log.lock().unwrap();
        let mut send_move = |pos: egui::Pos2, send: &mut dyn FnMut(InputEvent)| {
            if let Some(ev) = log.next(normalize(pos, image)) {
                send(ev);
            }
        };
        for ev in events {
            match ev {
                egui::Event::PointerMoved(pos) => {
                    // Fuera de la imagen solo seguimos el puntero si se está arrastrando.
                    if moves && (image.contains(*pos) || !self.pressed.is_empty()) {
                        send_move(*pos, &mut send);
                    }
                }
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let b = map_button(*button);
                    if *pressed {
                        if image.contains(*pos) && self.pressed.insert(b) {
                            send_move(*pos, &mut send);
                            send(InputEvent::Button { button: b, down: true });
                        }
                    } else if self.pressed.remove(&b) {
                        send_move(*pos, &mut send);
                        send(InputEvent::Button { button: b, down: false });
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if !hover.is_some_and(|p| image.contains(p)) {
                        continue;
                    }
                    let k = match unit {
                        egui::MouseWheelUnit::Line => WHEEL_DELTA,
                        egui::MouseWheelUnit::Point => WHEEL_DELTA / POINTS_PER_NOTCH,
                        egui::MouseWheelUnit::Page => WHEEL_DELTA * NOTCHES_PER_PAGE,
                    };
                    // egui: y positiva = contenido hacia abajo = rueda hacia delante (positiva
                    // en Windows). x positiva = contenido a la derecha = rueda inclinada a la
                    // izquierda (negativa en Windows).
                    self.wheel_rest.0 += -delta.x * k;
                    self.wheel_rest.1 += delta.y * k;
                    let dx = self.wheel_rest.0.trunc();
                    let dy = self.wheel_rest.1.trunc();
                    self.wheel_rest.0 -= dx;
                    self.wheel_rest.1 -= dy;
                    if dx != 0.0 || dy != 0.0 {
                        send(InputEvent::Wheel { dx: dx as i32, dy: dy as i32 });
                    }
                }
                _ => {}
            }
        }
    }

    /// Botones que siguen pulsados en el otro PC, para soltarlos (al perder el foco,
    /// al salir de la sesión o al quitar el control).
    pub fn release(&mut self) -> Vec<InputEvent> {
        self.wheel_rest = (0.0, 0.0);
        let mut v: Vec<MouseButton> = self.pressed.drain().collect();
        v.sort_by_key(|b| *b as u8);
        v.into_iter().map(|button| InputEvent::Button { button, down: false }).collect()
    }

    /// Hay algún botón pulsado (un arrastre en curso).
    pub fn dragging(&self) -> bool {
        !self.pressed.is_empty()
    }
}

/// Si el puntero se ha movido en este fotograma.
pub fn moved(events: &[egui::Event]) -> bool {
    events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)))
}

/// Cuántas veces se ha pulsado o soltado un botón en este fotograma.
pub fn button_events(events: &[egui::Event]) -> u32 {
    events.iter().filter(|e| matches!(e, egui::Event::PointerButton { .. })).count() as u32
}

/// Posición dentro de la imagen, de 0 a 1 y recortada a los bordes.
pub fn normalize(pos: egui::Pos2, image: egui::Rect) -> (f32, f32) {
    let x = ((pos.x - image.min.x) / image.width()).clamp(0.0, 1.0);
    let y = ((pos.y - image.min.y) / image.height()).clamp(0.0, 1.0);
    (x, y)
}

fn map_button(b: egui::PointerButton) -> MouseButton {
    match b {
        egui::PointerButton::Primary => MouseButton::Left,
        egui::PointerButton::Secondary => MouseButton::Right,
        egui::PointerButton::Middle => MouseButton::Middle,
        egui::PointerButton::Extra1 => MouseButton::X1,
        egui::PointerButton::Extra2 => MouseButton::X2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Rect, TouchPhase};

    fn rect() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0))
    }

    fn btn(x: f32, y: f32, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: pos2(x, y), button, pressed, modifiers: Modifiers::NONE }
    }

    fn wheel(unit: MouseWheelUnit, x: f32, y: f32) -> Event {
        Event::MouseWheel {
            unit,
            delta: vec2(x, y),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        }
    }

    const CTRL: PhysKey = (0x1D, false);
    const ALT: PhysKey = (0x38, false);
    const ALTGR: PhysKey = (0x38, true);
    const SHIFT: PhysKey = (0x2A, false);
    const WIN: PhysKey = (0x5B, true);
    const TAB: PhysKey = (0x0F, false);
    const ESC: PhysKey = (0x01, false);
    const R: PhysKey = (0x13, false);

    #[test]
    fn a_donde_va_cada_atajo() {
        use Route::*;
        let go = |system, sent: &[PhysKey], kept: &[PhysKey], key| route(system, &sent.iter().copied().collect(), &kept.iter().copied().collect(), key);
        // Encendido: todo al otro PC.
        for (sent, key) in [(&[][..], WIN), (&[ALT], TAB), (&[CTRL], ESC), (&[WIN], R)] {
            assert_eq!(go(true, sent, &[], key), Remote);
        }
        // Apagado: los atajos del sistema se quedan, con sus modificadores.
        assert_eq!(go(false, &[], &[], WIN), Local);
        assert_eq!(go(false, &[], &[], (0x5C, true)), Local);
        assert_eq!(go(false, &[], &[WIN], R), Local);
        for (sent, key) in [(&[ALT][..], TAB), (&[ALT, SHIFT], TAB), (&[ALTGR], TAB), (&[ALT], ESC), (&[CTRL], ESC), (&[CTRL, SHIFT], ESC), (&[CTRL], WIN)] {
            assert_eq!(go(false, sent, &[], key), HandOver, "{sent:?} + {key:?}");
        }
        // Lo demás sigue yendo al otro PC: escribir, Ctrl+C, Ctrl+Tab, Esc y AltGr.
        for (sent, key) in [(&[][..], R), (&[], TAB), (&[], ESC), (&[], ALT), (&[], CTRL), (&[CTRL], (0x2E, false)), (&[CTRL], TAB), (&[ALT], (0x3E, false)), (&[CTRL, ALTGR], (0x03, false)), (&[CTRL, ALTGR], TAB), (&[CTRL, ALTGR], ESC)] {
            assert_eq!(go(false, sent, &[], key), Remote, "{sent:?} + {key:?}");
        }
        // Una letra que se mantiene no hace falta pasarla aquí.
        assert_eq!(go(false, &[R], &[], WIN), Local);
        // Lo que empezó aquí acaba aquí aunque se encienda a medias.
        assert_eq!(go(true, &[], &[WIN], R), Local);
    }

    #[test]
    fn normaliza_y_recorta() {
        assert_eq!(normalize(pos2(100.0, 50.0), rect()), (0.0, 0.0));
        assert_eq!(normalize(pos2(200.0, 100.0), rect()), (0.5, 0.5));
        assert_eq!(normalize(pos2(300.0, 150.0), rect()), (1.0, 1.0));
        assert_eq!(normalize(pos2(0.0, 500.0), rect()), (0.0, 1.0));
    }

    #[test]
    fn movimiento_solo_sobre_la_imagen_y_con_secuencia() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[Event::PointerMoved(pos2(10.0, 10.0))], None, rect());
        assert!(out.is_empty());
        let out = t.translate_events(
            &[Event::PointerMoved(pos2(200.0, 100.0)), Event::PointerMoved(pos2(200.0, 100.0)), Event::PointerMoved(pos2(300.0, 150.0))],
            None,
            rect(),
        );
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 1 }, InputEvent::Move { x: 1.0, y: 1.0, seq: 2 }]);
    }

    #[test]
    fn un_solo_contador_para_todos() {
        let mut t = PointerTranslator::new();
        let other = t.moves();
        assert_eq!(other.lock().unwrap().next((0.1, 0.1)), Some(InputEvent::Move { x: 0.1, y: 0.1, seq: 1 }));
        assert_eq!(other.lock().unwrap().next((0.1, 0.1)), None);
        // Los movimientos los manda otro: de aquí solo salen los de los botones.
        let mut out = Vec::new();
        t.send_events(&[Event::PointerMoved(pos2(110.0, 60.0)), btn(200.0, 100.0, PointerButton::Primary, true)], None, rect(), false, |e| out.push(e));
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 2 }, InputEvent::Button { button: MouseButton::Left, down: true }]);
        // El otro lo movió después: soltar en el mismo sitio de antes tiene que volver a él.
        other.lock().unwrap().next((0.9, 0.9));
        let out = t.translate_events(&[btn(200.0, 100.0, PointerButton::Primary, false)], None, rect());
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 4 }, InputEvent::Button { button: MouseButton::Left, down: false }]);
        // La vuelta del contador.
        other.lock().unwrap().seq = u32::MAX;
        assert_eq!(other.lock().unwrap().next((0.2, 0.2)), Some(InputEvent::Move { x: 0.2, y: 0.2, seq: 0 }));
    }

    #[test]
    fn arrastre_que_sale_de_la_imagen() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[btn(200.0, 100.0, PointerButton::Primary, true)], None, rect());
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 1 }, InputEvent::Button { button: MouseButton::Left, down: true }]);
        assert!(t.dragging());
        // Fuera de la imagen con el botón pulsado: se sigue, pegado al borde.
        let out = t.translate_events(&[Event::PointerMoved(pos2(400.0, 100.0))], None, rect());
        assert_eq!(out, vec![InputEvent::Move { x: 1.0, y: 0.5, seq: 2 }]);
        // Soltar fuera también se manda.
        let out = t.translate_events(&[btn(400.0, 100.0, PointerButton::Primary, false)], None, rect());
        assert_eq!(out, vec![InputEvent::Button { button: MouseButton::Left, down: false }]);
        assert!(!t.dragging());
    }

    #[test]
    fn pulsar_fuera_no_se_manda() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[btn(10.0, 10.0, PointerButton::Secondary, true), btn(10.0, 10.0, PointerButton::Secondary, false)], None, rect());
        assert!(out.is_empty());
    }

    #[test]
    fn todos_los_botones() {
        let mut t = PointerTranslator::new();
        let evs: Vec<Event> = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
            .into_iter()
            .map(|b| btn(150.0, 75.0, b, true))
            .collect();
        let out = t.translate_events(&evs, None, rect());
        let downs: Vec<MouseButton> = out
            .iter()
            .filter_map(|e| match e {
                InputEvent::Button { button, down: true } => Some(*button),
                _ => None,
            })
            .collect();
        assert_eq!(downs, vec![MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::X1, MouseButton::X2]);
        let ups = t.release();
        assert_eq!(ups.len(), 5);
        assert!(ups.iter().all(|e| matches!(e, InputEvent::Button { down: false, .. })));
        assert!(t.release().is_empty());
    }

    #[test]
    fn rueda_con_sentido_de_windows() {
        let mut t = PointerTranslator::new();
        let dentro = Some(pos2(150.0, 75.0));
        // Una línea hacia arriba (contenido hacia abajo) = +120 en Windows.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Line, 0.0, 1.0)], dentro, rect()), vec![InputEvent::Wheel { dx: 0, dy: 120 }]);
        // Inclinar a la derecha: egui da x negativa, Windows espera +120.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Line, -1.0, 0.0)], dentro, rect()), vec![InputEvent::Wheel { dx: 120, dy: 0 }]);
        // Fuera de la imagen no se manda.
        assert!(t.translate_events(&[wheel(MouseWheelUnit::Line, 0.0, 1.0)], Some(pos2(0.0, 0.0)), rect()).is_empty());
    }

    #[test]
    fn rueda_fina_acumula_restos() {
        let mut t = PointerTranslator::new();
        let dentro = Some(pos2(150.0, 75.0));
        // 0,25 puntos = 0,75 unidades: aún nada.
        assert!(t.translate_events(&[wheel(MouseWheelUnit::Point, 0.0, 0.25)], dentro, rect()).is_empty());
        // Otros 0,25 puntos: 1,5 en total, se manda 1 y queda 0,5.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Point, 0.0, 0.25)], dentro, rect()), vec![InputEvent::Wheel { dx: 0, dy: 1 }]);
    }
}
