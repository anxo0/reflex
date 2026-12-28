//! Ratón y teclado que llegan, en Linux: se los pasa al escritorio por el portal, en la
//! misma sesión con la que se comparte la pantalla.
//!
//! En Wayland no se puede saber qué ventana hay bajo el puntero ni cuál está delante si
//! no es nuestra. El panel se protege con lo que sí se sabe: si tiene el foco o el
//! puntero encima (lo apunta la propia ventana con `note_panel`).

use std::collections::HashSet;
use std::time::Instant;

use super::{PressedRegistry, STALE_KEY, note_remote_action, panel_has_focus, panel_has_pointer};
use crate::capture::Monitor;
use crate::input::{InputEvent, InputNotice, MouseButton, seq_is_newer};
use crate::linux::keymap::to_evdev;
use crate::linux::portal::{self, Granted};

/// Una unidad de rueda de Windows.
const NOTCH: i32 = 120;

pub struct Injector {
    enabled: bool,
    pressed: PressedRegistry,
    down: HashSet<(u16, bool)>,
    last_seq: Option<u32>,
    wheel: (i32, i32),
    monitor: Option<Monitor>,
}

fn button_code(b: MouseButton) -> i32 {
    match b {
        MouseButton::Left => 0x110,
        MouseButton::Right => 0x111,
        MouseButton::Middle => 0x112,
        MouseButton::X1 => 0x113,
        MouseButton::X2 => 0x114,
    }
}

/// Pasos enteros de rueda; lo que sobra se guarda para la próxima.
fn notches(rest: &mut i32, add: i32) -> i32 {
    *rest = rest.saturating_add(add);
    let n = *rest / NOTCH;
    *rest %= NOTCH;
    // Un tope: el escritorio los da de uno en uno y un número enorme lo dejaría colgado.
    n.clamp(-20, 20)
}

impl Injector {
    /// Empieza con el control permitido.
    pub fn new() -> Self {
        Self { enabled: true, pressed: PressedRegistry::default(), down: HashSet::new(), last_seq: None, wheel: (0, 0), monitor: None }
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
        if !self.enabled {
            return None;
        }
        let g = portal::granted()?;
        if self.monitor.as_ref().is_some_and(|m| m != monitor) {
            // Otra pantalla: lo que se arrastraba se suelta.
            for b in self.pressed.take_buttons() {
                g.button(button_code(b), false);
            }
        }
        self.monitor = Some(monitor.clone());
        match *ev {
            InputEvent::Move { x, y, seq } => {
                // El mismo otra vez es volver a llevar el puntero a su sitio (`local_mouse`).
                if self.last_seq.is_some_and(|last| seq != last && !seq_is_newer(seq, last)) {
                    return None; // llegó tarde por el canal sin orden
                }
                self.last_seq = Some(seq);
                g.pointer(monitor, x, y);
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
                g.button(button_code(button), down);
            }
            InputEvent::Wheel { dx, dy } => {
                // En Windows, positivo es hacia arriba; aquí, hacia abajo.
                let (h, v) = (notches(&mut self.wheel.0, dx), notches(&mut self.wheel.1, dy));
                if v != 0 {
                    g.wheel(0, -v);
                }
                if h != 0 {
                    g.wheel(1, h);
                }
            }
            InputEvent::Key { sc, extended, down } => self.key(&g, sc, extended, down),
            InputEvent::ReleaseAll => self.release_all(),
            InputEvent::CtrlAltDel => {
                let keys = [(0x1D, false), (0x38, false), (0x53, true)];
                keys.iter().for_each(|(sc, e)| self.key(&g, *sc, *e, true));
                keys.iter().rev().for_each(|(sc, e)| self.key(&g, *sc, *e, false));
            }
        }
        None
    }

    fn key(&mut self, g: &Granted, sc: u16, extended: bool, down: bool) {
        let Some(code) = to_evdev(sc, extended) else { return };
        if down {
            self.pressed.key_down(sc, extended, Instant::now());
            // Windows repite la pulsación mientras se mantiene; aquí repite el escritorio.
            if !self.down.insert((sc, extended)) {
                return;
            }
        } else {
            self.down.remove(&(sc, extended));
            if !self.pressed.key_up(sc, extended) {
                return;
            }
        }
        g.key(code, down);
    }

    fn release_keys(&mut self, keys: Vec<(u16, bool)>) {
        let g = portal::granted();
        for k in keys {
            self.down.remove(&k);
            if let (Some(g), Some(code)) = (&g, to_evdev(k.0, k.1)) {
                g.key(code, false);
            }
        }
    }

    /// Suelta todo lo que tengamos pulsado en este PC.
    pub fn release_all(&mut self) {
        let (keys, buttons) = self.pressed.take_all();
        self.release_keys(keys);
        if let Some(g) = portal::granted() {
            buttons.into_iter().for_each(|b| g.button(button_code(b), false));
        }
    }

    /// Suelta las teclas que llevan más de 30 s sin noticias.
    pub fn tick(&mut self) {
        let stale = self.pressed.take_stale(Instant::now(), STALE_KEY);
        if !stale.is_empty() {
            crate::logs::log(format!("Reflex Desk: se sueltan {} teclas pulsadas sin noticias", stale.len()));
            self.release_keys(stale);
        }
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// El panel de Reflex Desk de este PC no se toca desde fuera. Devuelve el aviso si `ev`
/// es un clic o una tecla que iría al panel.
pub fn panel_guard(ev: &InputEvent, _admin: bool) -> Option<InputNotice> {
    let blocked = match *ev {
        InputEvent::Button { down: true, .. } => panel_has_pointer(),
        InputEvent::Key { down: true, .. } => panel_has_focus(),
        _ => return None,
    };
    // También las teclas: aquí un cambio del panel puede venir de un Intro.
    note_remote_action();
    blocked.then_some(InputNotice::LocalPanel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_rueda_junta_los_trozos() {
        let mut r = 0;
        assert_eq!(notches(&mut r, 60), 0);
        assert_eq!(notches(&mut r, 60), 1);
        assert_eq!(notches(&mut r, -240), -2);
        assert_eq!(r, 0);
        assert_eq!(notches(&mut r, i32::MAX), 20);
    }
}
