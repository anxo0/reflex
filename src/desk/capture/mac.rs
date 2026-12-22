//! Pantallas del Mac. Aquí todo va en puntos y no en píxeles: es en lo que macOS coloca
//! las pantallas y el puntero, y con Retina un punto son varios píxeles.

use std::time::Duration;

use objc2_core_graphics::{CGDirectDisplayID, CGDisplayBounds, CGError, CGGetActiveDisplayList, CGMainDisplayID};

use super::{Frame, Monitor};

const MAX_DISPLAYS: usize = 16;

pub fn monitors() -> Vec<Monitor> {
    let mut ids: [CGDirectDisplayID; MAX_DISPLAYS] = [0; MAX_DISPLAYS];
    let mut count = 0u32;
    // SAFETY: caben `MAX_DISPLAYS` y los dos punteros viven durante la llamada.
    if unsafe { CGGetActiveDisplayList(MAX_DISPLAYS as u32, ids.as_mut_ptr(), &mut count) } != CGError::Success {
        return Vec::new();
    }
    let main = CGMainDisplayID();
    ids[..count as usize]
        .iter()
        .map(|&id| {
            let r = CGDisplayBounds(id);
            Monitor {
                name: format!("pantalla {id}"),
                left: r.origin.x.round() as i32,
                top: r.origin.y.round() as i32,
                width: r.size.width.round() as u32,
                height: r.size.height.round() as u32,
                primary: id == main,
            }
        })
        .collect()
}

/// Todavía no captura: el otro PC no recibe imagen.
pub struct Capturer {
    monitor: Monitor,
}

impl Capturer {
    pub fn new(monitor: Monitor, _prefer_fast: bool) -> Self {
        Self { monitor }
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub fn backend_name(&self) -> &'static str {
        "nada (pendiente en Mac)"
    }

    pub fn next(&mut self, timeout: Duration) -> Option<&Frame> {
        std::thread::sleep(timeout);
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn como_mucho_una_pantalla_principal() {
        // En una máquina sin pantalla la lista puede venir vacía.
        let list = super::monitors();
        assert!(list.iter().filter(|m| m.primary).count() <= 1);
        assert!(list.iter().all(|m| m.width > 0 && m.height > 0));
    }
}
