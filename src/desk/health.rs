//! Para saber qué se ha atascado en el PC ayudado. Cada hilo apunta en qué está; si no pasa
//! al siguiente paso en un rato, queda en el registro de los dos PC: quien ayuda ve la
//! imagen parada y no puede mirar el del otro.
//!
//! Solo van nombres de pasos, tiempos y números: nada de lo que se ve o se escribe.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct Beat(Mutex<Option<(&'static str, Instant)>>);

/// El hilo que mueve el ratón y el teclado en el PC ayudado.
pub static INPUT: Beat = Beat::new();

impl Beat {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn at(&self, step: &'static str) {
        *self.0.lock().unwrap() = Some((step, Instant::now()));
    }

    /// Deja de vigilarse.
    pub fn done(&self) {
        *self.0.lock().unwrap() = None;
    }

    /// El paso en el que está, si lleva en él más de `limit`.
    pub fn stuck(&self, limit: Duration) -> Option<&'static str> {
        self.0.lock().unwrap().filter(|(_, t)| t.elapsed() > limit).map(|(step, _)| step)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Note {
    t: String,
    note: String,
}

const TAG: &str = "diag";

pub fn encode(note: &str) -> Vec<u8> {
    serde_json::to_vec(&Note { t: TAG.into(), note: note.into() }).unwrap_or_default()
}

/// Lo que cuenta el otro PC, en una sola línea y sin pasarse de largo.
pub fn decode(data: &[u8]) -> Option<String> {
    let n: Note = serde_json::from_slice(data).ok()?;
    (n.t == TAG).then(|| n.note.chars().filter(|c| !c.is_control()).take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_nota_el_paso_atascado() {
        let b = Beat::new();
        assert_eq!(b.stuck(Duration::ZERO), None);
        b.at("capturar");
        assert_eq!(b.stuck(Duration::from_secs(5)), None);
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(b.stuck(Duration::from_millis(1)), Some("capturar"));
        b.done();
        assert_eq!(b.stuck(Duration::ZERO), None);
    }

    #[test]
    fn la_nota_no_mete_lineas_en_el_registro() {
        assert_eq!(decode(&encode("vídeo\n[00:00:00] falso")).unwrap(), "vídeo[00:00:00] falso");
        assert_eq!(decode(b"{\"t\":\"perms\"}"), None);
    }
}
