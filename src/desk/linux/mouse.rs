//! Saber cuándo mueve el ratón la persona de delante. Wayland no deja leer el ratón, pero
//! GNOME dice cuánto hace que no se toca nada. Si se está tocando algo sin parar y no es lo
//! que manda el otro PC, es la persona moviendo su ratón: al escribir hay muchos más huecos.
//! Un clic o la rueda sin mover el ratón no se notan.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use zbus::blocking::{Connection, Proxy};

use crate::local_mouse::Activity;
use crate::logs::log;

/// Cada cuánto se mira, y mientras el otro PC mueve el suyo.
const EVERY: Duration = Duration::from_millis(15);
const EVERY_BUSY: Duration = Duration::from_millis(5);
/// Lo que puede tardar el escritorio en aplicar lo que manda el otro PC.
const LATE: Duration = Duration::from_millis(60);
/// Hueco mínimo sin nada del otro PC para poder decir algo.
const GAP: Duration = Duration::from_millis(8);
/// De las últimas `LOOKS` miradas, en no más de `SPAN`, cuántas tienen que ver actividad.
const LOOKS: usize = 10;
const NEEDED: usize = 6;
const SPAN: Duration = Duration::from_millis(1500);
/// Si los dos mueven a la vez no hay huecos: se cuenta. En `CROWD` tiene que haber al menos
/// `EXTRA` actividades más que cosas mandadas.
const CROWD: Duration = Duration::from_millis(400);
const EXTRA: usize = 10;

/// Cuándo se ha mandado cada cosa del otro PC hace poco. La última se guarda siempre.
static SENT: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());

/// Se manda algo del otro PC: ratón o teclado.
pub fn sent() {
    let (mut s, now) = (SENT.lock().unwrap(), Instant::now());
    while s.front().is_some_and(|t| now.duration_since(*t) > CROWD + LATE) {
        s.pop_front();
    }
    s.push_back(now);
}

/// Una mirada: se preguntó en `asked`, contestó en `told` y llevaba `idle` sin tocarse.
#[derive(Clone, Copy)]
struct Look {
    asked: Instant,
    told: Instant,
    idle: Duration,
}

#[derive(Default)]
struct Judge {
    /// Hasta cuándo pudo ser la última actividad vista.
    last: Option<Instant>,
    looks: VecDeque<(Instant, bool)>,
    /// Las actividades distintas de los últimos `CROWD`.
    fresh: VecDeque<Instant>,
}

impl Judge {
    /// Dice si la persona está moviendo su ratón. `sent`: lo mandado por el otro PC.
    fn look(&mut self, l: Look, sent: &VecDeque<Instant>) -> bool {
        // La actividad fue entre estos dos momentos, según lo que tardara la respuesta: solo
        // es otra distinta si es seguro que fue después.
        let (Some(from), Some(to)) = (l.asked.checked_sub(l.idle), l.told.checked_sub(l.idle)) else { return false };
        let new = self.last.is_some_and(|last| from > last);
        if new || self.last.is_none() {
            self.last = Some(to);
        }
        let now = l.told;
        if new {
            self.fresh.push_back(now);
        }
        while self.fresh.front().is_some_and(|t| now.duration_since(*t) > CROWD) {
            self.fresh.pop_front();
        }
        let sent_lately = sent.iter().filter(|t| now.saturating_duration_since(**t) <= CROWD + LATE).count();
        if self.fresh.len() >= sent_lately + EXTRA {
            return new;
        }
        let free = sent.back().map(|t| *t + LATE);
        if free.is_some_and(|f| l.asked < f + GAP) {
            return false; // puede ser del otro PC
        }
        self.looks.push_back((now, new && free.is_none_or(|f| from > f)));
        while self.looks.len() > LOOKS || self.looks.front().is_some_and(|l| now.duration_since(l.0) > SPAN) {
            self.looks.pop_front();
        }
        self.looks.back().is_some_and(|l| l.1) && self.looks.iter().filter(|l| l.1).count() >= NEEDED
    }
}

/// Mira en su propio hilo y se lo cuenta a `activity` hasta que `stop` diga que pare.
pub fn watch(activity: Arc<Activity>, stop: Arc<AtomicBool>) -> Result<()> {
    std::thread::Builder::new().name("desk-raton".into()).spawn(move || {
        if let Err(e) = run(&activity, &stop) {
            log(format!("Ratón: este escritorio no dice cuándo se usa ({e})"));
        }
    })?;
    Ok(())
}

fn run(activity: &Activity, stop: &AtomicBool) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let idle = Proxy::new(&conn, "org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core", "org.gnome.Mutter.IdleMonitor")?;
    let mut judge = Judge::default();
    while !stop.load(Ordering::Relaxed) {
        let asked = Instant::now();
        let ms: u64 = idle.call("GetIdletime", &())?;
        let look = Look { asked, told: Instant::now(), idle: Duration::from_millis(ms) };
        let sent = SENT.lock().unwrap().clone();
        if judge.look(look, &sent) {
            activity.note_at(look.told);
        }
        let busy = sent.back().is_some_and(|t| t.elapsed() < LATE + GAP);
        std::thread::sleep(if busy { EVERY_BUSY } else { EVERY }.saturating_sub(asked.elapsed()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cuántas veces dice que es la persona en `secs` segundos, con actividad suya cada
    /// `person` ms y del otro PC cada `other` ms (0: nada). Cada respuesta tarda `slow` ms.
    fn count(secs: u64, person: u64, other: u64, slow: u64) -> usize {
        let start = Instant::now();
        let at = |t: u64| start + Duration::from_millis(t);
        let last = |t: u64, every: u64| if every > 0 { t - t % every } else { 0 };
        let (mut j, mut t, mut n) = (Judge::default(), 2000, 0);
        while t < 2000 + secs * 1000 {
            let told = t + slow;
            // Lo del otro se ve 5 ms después de mandarlo.
            let active = last(told, person).max(if other > 0 { last(told - 5, other) + 5 } else { 0 });
            let sent = if other > 0 { (0..60).rev().filter_map(|i| last(told, other).checked_sub(i * other)).map(at).collect() } else { VecDeque::new() };
            n += j.look(Look { asked: at(t), told: at(told), idle: Duration::from_millis(told - active) }, &sent) as usize;
            t = told + if other > 0 && other < 60 { 5 } else { 15 };
        }
        n
    }

    #[test]
    fn mover_el_raton_se_nota() {
        assert!(count(1, 8, 0, 1) > 50);
        assert!(count(1, 16, 0, 1) > 30);
    }

    #[test]
    fn escribir_o_un_clic_suelto_no() {
        // Diez teclas por segundo, con su pulsar y su soltar.
        assert_eq!(count(5, 50, 0, 1), 0);
        assert_eq!(count(5, 700, 0, 1), 0);
        assert_eq!(count(5, 0, 0, 1), 0);
    }

    #[test]
    fn lo_del_otro_pc_no_cuenta() {
        for every in [8, 16, 33, 90, 200, 1000] {
            assert_eq!(count(5, 0, every, 1), 0, "cada {every} ms");
        }
        // Tampoco si el escritorio va lento y tarda en contestar.
        for every in [16, 33, 90] {
            assert_eq!(count(5, 0, every, 40), 0, "lento, cada {every} ms");
        }
    }

    #[test]
    fn se_nota_aunque_muevan_los_dos() {
        for other in [16, 33, 200] {
            assert!(count(3, 2, other, 1) > 0, "cada {other} ms");
        }
        // Escribir mientras el otro mueve el ratón no es moverlo.
        assert_eq!(count(5, 50, 16, 1), 0);
    }
}
