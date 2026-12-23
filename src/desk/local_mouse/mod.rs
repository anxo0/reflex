//! El ratón de la persona de delante manda sobre el del otro PC.
//!
//! Mientras la persona del PC ayudado mueve su ratón (o pulsa, o usa la rueda), lo que
//! llega del otro con el ratón no hace nada. Lo recupera cuando el de la persona lleva
//! [`HOLD`] quieto. El teclado no entra en el turno.
//!
//! [`Activity`] y [`Turn`] no dependen del sistema. [`MouseWatch`], que ve el ratón de la
//! persona, va en el archivo de cada uno.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::input::{InputEvent, MouseButton};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{MouseWatch, blocked_note, who_moves};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::MouseWatch;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::MouseWatch;

/// Cuánto tiene que estar quieto el ratón de la persona para que lo recupere el otro.
pub const HOLD: Duration = Duration::from_millis(1500);

/// Última vez que la persona de delante usó su ratón.
#[derive(Default)]
pub struct Activity(Mutex<Option<Instant>>);

impl Activity {
    pub fn note(&self) {
        self.note_at(Instant::now());
    }

    pub fn note_at(&self, t: Instant) {
        *self.0.lock().unwrap() = Some(t);
    }

    pub fn last(&self) -> Option<Instant> {
        *self.0.lock().unwrap()
    }
}

/// De quién es el ratón ahora mismo, en el PC ayudado.
#[derive(Default)]
pub struct Turn {
    busy: bool,
    /// Último movimiento que mandó el otro PC.
    last_move: Option<InputEvent>,
    /// El puntero ya no está donde el otro PC lo dejó.
    away: bool,
}

impl Turn {
    /// Mira si toca cambiar de turno. Devuelve el nuevo estado solo cuando cambia.
    pub fn update(&mut self, last_used: Option<Instant>, now: Instant) -> Option<bool> {
        let busy = last_used.is_some_and(|t| now.saturating_duration_since(t) < HOLD);
        if busy == self.busy {
            return None;
        }
        self.busy = busy;
        self.away |= busy;
        Some(busy)
    }

    #[cfg(windows)]
    pub fn last_move(&self) -> Option<InputEvent> {
        self.last_move.clone()
    }

    #[cfg(windows)]
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Lo que hay que aplicar de verdad cuando llega `ev`.
    pub fn filter(&mut self, ev: InputEvent) -> Vec<InputEvent> {
        match ev {
            InputEvent::Move { .. } => {
                self.last_move = Some(ev.clone());
                if self.busy {
                    return Vec::new();
                }
                self.away = false;
                vec![ev]
            }
            // Dentro de un juego: el clic no debe llevar antes el puntero a ningún sitio.
            InputEvent::MoveBy { .. } => {
                (self.last_move, self.away) = (None, false);
                if self.busy { Vec::new() } else { vec![ev] }
            }
            InputEvent::Button { down: true, .. } | InputEvent::Wheel { .. } => {
                if self.busy {
                    return Vec::new();
                }
                // Un clic sin mover antes caería donde la persona dejó el puntero, no
                // donde lo tiene el que ayuda.
                let first = if std::mem::take(&mut self.away) { self.last_move.clone() } else { None };
                first.into_iter().chain([ev]).collect()
            }
            ev => vec![ev],
        }
    }
}

/// Suelta los botones que el otro PC tuviera pulsados: si no, la persona seguiría
/// arrastrando lo suyo. Soltar uno que no estaba pulsado no hace nada.
pub fn release_buttons() -> impl Iterator<Item = InputEvent> {
    [MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::X1, MouseButton::X2].into_iter().map(|button| InputEvent::Button { button, down: false })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BusyMessage {
    t: String,
    busy: bool,
}

const BUSY_TAG: &str = "mouse";

/// Aviso para el que ayuda: el ratón lo está usando la persona, o vuelve a ser suyo.
pub fn encode_busy(busy: bool) -> Vec<u8> {
    serde_json::to_vec(&BusyMessage { t: BUSY_TAG.into(), busy }).unwrap_or_default()
}

pub fn decode_busy(bytes: &[u8]) -> Option<bool> {
    let m: BusyMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == BUSY_TAG).then_some(m.busy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(seq: u32) -> InputEvent {
        InputEvent::Move { x: 0.5, y: 0.5, seq }
    }

    fn click(down: bool) -> InputEvent {
        InputEvent::Button { button: MouseButton::Left, down }
    }

    #[test]
    fn la_persona_manda_hasta_segundo_y_medio_despues() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut turn = Turn::default();
        assert_eq!(turn.update(None, t), None);
        assert_eq!(turn.filter(mv(1)), vec![mv(1)]);
        assert_eq!(turn.update(Some(t), t), Some(true));
        assert!(turn.filter(mv(2)).is_empty() && turn.filter(click(true)).is_empty() && turn.filter(InputEvent::Wheel { dx: 0, dy: 120 }).is_empty());
        // El teclado y soltar sí pasan.
        let key = InputEvent::Key { sc: 30, extended: false, down: true };
        assert_eq!((turn.filter(key.clone()), turn.filter(click(false))), (vec![key], vec![click(false)]));
        // Se mueve otra vez al segundo: el segundo y medio vuelve a empezar.
        assert_eq!(turn.update(Some(t + ms(1000)), t + ms(2400)), None);
        assert!(turn.filter(mv(3)).is_empty());
        assert_eq!(turn.update(Some(t + ms(1000)), t + ms(2500)), Some(false));
        assert_eq!(turn.filter(mv(4)), vec![mv(4)]);
    }

    #[test]
    fn el_primer_clic_vuelve_a_su_sitio() {
        let t = Instant::now();
        let mut turn = Turn::default();
        turn.filter(mv(7));
        turn.update(Some(t), t);
        turn.update(Some(t), t + HOLD);
        // Sin mover antes: primero se lleva el puntero, y solo la primera vez.
        assert_eq!(turn.filter(click(true)), vec![mv(7), click(true)]);
        assert_eq!(turn.filter(click(true)), vec![click(true)]);
    }

    #[test]
    fn aviso_ida_y_vuelta() {
        assert_eq!(encode_busy(true), br#"{"t":"mouse","busy":true}"#);
        assert_eq!((decode_busy(&encode_busy(true)), decode_busy(&encode_busy(false))), (Some(true), Some(false)));
        assert_eq!((decode_busy(br#"{"t":"perm","busy":true}"#), decode_busy(b"hola")), (None, None));
    }
}
