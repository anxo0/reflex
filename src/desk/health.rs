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

/// Lo que hay que contar al otro PC, además de dejarlo en el registro de este.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn note(text: String) {
    crate::logs::log(&text);
    let mut n = NOTES.lock().unwrap();
    if n.len() < 20 {
        n.push(text);
    }
}

pub fn take_notes() -> Vec<String> {
    std::mem::take(&mut *NOTES.lock().unwrap())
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

/// Notas del otro PC que se apuntan por minuto: para que no pueda llenar el registro.
const PER_MINUTE: u32 = 60;

#[derive(Default)]
pub struct Limit(Option<Instant>, u32);

impl Limit {
    pub fn allows(&mut self) -> bool {
        if self.0.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            *self = Self(Some(Instant::now()), 0);
        }
        self.1 += 1;
        self.1 <= PER_MINUTE
    }
}

/// Apunta una nota del otro PC.
pub fn heard(note: &str) {
    static LIMIT: Mutex<Limit> = Mutex::new(Limit(None, 0));
    if LIMIT.lock().unwrap().allows() {
        crate::logs::log(format!("El otro PC: {note}"));
    }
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
    fn no_se_puede_llenar_el_registro() {
        let mut l = Limit::default();
        assert_eq!((0..500).filter(|_| l.allows()).count(), PER_MINUTE as usize);
    }

    #[test]
    fn la_nota_no_mete_lineas_en_el_registro() {
        assert_eq!(decode(&encode("vídeo\n[00:00:00] falso")).unwrap(), "vídeo[00:00:00] falso");
        assert_eq!(decode(b"{\"t\":\"perms\"}"), None);
    }
}
