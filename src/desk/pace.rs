//! Cuánto vídeo cabe por la conexión, cuando los dos PC saben medirlo así.
//!
//! El reparto de WebRTC está pensado para videollamadas: guarda paquetes en cola para
//! mandarlos poco a poco, y esa cola es retardo. Aquí cada imagen sale en cuanto está
//! hecha. Quien ayuda mide cuánto se retrasan las imágenes respecto a la más rápida
//! ([`Meter`]) y lo cuenta varias veces por segundo ([`Report`]).
//!
//! El ayudado ([`Control`]) separa dos cosas: lo que cree que cabe, que solo baja si
//! se estaba usando de verdad y salió menos de lo enviado, y lo que manda ahora, que
//! baja en cuanto hay cola y vuelve a lo anterior cuando se vacía. Así un fotograma
//! clave suelto con la pantalla quieta no hunde la calidad.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const EVERY: Duration = Duration::from_millis(100);
/// Retraso que no baja de aquí en todo un intervalo: hay cola en el camino.
const QUEUE_MS: f32 = 12.0;
/// Lo menos que baja de una vez lo que cabe.
const STEP: f32 = 0.92;
/// Retraso de atasco claro: se avisa sin esperar al intervalo entero.
const JAM_MS: f32 = 50.0;
/// Cada cuánto se renueva el viaje más rápido, y con cuántas imágenes como poco.
const BASE_EVERY: Duration = Duration::from_secs(2);
const BASE_FRAMES: u32 = 15;

pub const START: f32 = 10_000_000.0;
const MIN: f32 = 500_000.0;
const MAX: f32 = 50_000_000.0;

/// Lo que cuenta quien recibe.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Menor retraso de las imágenes del intervalo, en milisegundos.
    pub fbq: f32,
    /// Bits por segundo recibidos.
    pub bps: f32,
    /// Veces que faltó algo.
    pub lost: u32,
}

/// En el PC que ayuda.
pub struct Meter {
    began: Instant,
    /// Viaje más rápido (con los dos relojes sin igualar), en milisegundos, en la
    /// ventana anterior y en la actual. Al ir por ventanas se adapta a relojes que se
    /// separan y a cambios de ruta.
    base: [f64; 2],
    base_since: Instant,
    base_frames: u32,
    least: f64,
    /// Menor retraso de las últimas imágenes seguidas con atasco, y cuántas van.
    jam: (f64, u32),
    bytes: usize,
    frames: u32,
    lost: u32,
    since: Instant,
}

impl Meter {
    pub fn new(now: Instant) -> Self {
        Self {
            began: now,
            base: [f64::MAX; 2],
            base_since: now,
            base_frames: 0,
            least: f64::MAX,
            jam: (f64::MAX, 0),
            bytes: 0,
            frames: 0,
            lost: 0,
            since: now,
        }
    }

    /// Imagen entera recibida; `sent_ms` es su marca de tiempo en el reloj del otro PC.
    pub fn frame(&mut self, now: Instant, sent_ms: f64, bytes: usize, lost: bool) {
        let trip = (now - self.began).as_secs_f64() * 1000.0 - sent_ms;
        if now - self.base_since > BASE_EVERY && self.base_frames >= BASE_FRAMES {
            self.base = [self.base[1], f64::MAX];
            (self.base_since, self.base_frames) = (now, 0);
        }
        self.base[1] = self.base[1].min(trip);
        self.base_frames += 1;
        self.least = self.least.min(trip);
        self.jam = if trip - self.fastest() > JAM_MS as f64 { (self.jam.0.min(trip), self.jam.1 + 1) } else { (f64::MAX, 0) };
        self.bytes += bytes;
        self.frames += 1;
        self.lost += lost as u32;
    }

    fn fastest(&self) -> f64 {
        self.base[0].min(self.base[1])
    }

    pub fn report(&mut self, now: Instant) -> Option<Report> {
        let dt = now - self.since;
        // Con un atasco claro no se espera al intervalo entero, y cuentan solo las
        // últimas imágenes: las de antes del atasco lo taparían.
        let jam = self.jam.1 >= 2;
        if dt < if jam { EVERY / 3 } else { EVERY } || self.frames == 0 {
            return None;
        }
        let delay = if jam { self.jam.0 } else { self.least } - self.fastest();
        let r = Report { fbq: delay as f32, bps: self.bytes as f32 * 8.0 / dt.as_secs_f32(), lost: self.lost };
        (self.least, self.jam, self.bytes, self.frames, self.lost, self.since) = (f64::MAX, (f64::MAX, 0), 0, 0, 0, now);
        Some(r)
    }
}

/// En el PC ayudado.
pub struct Control {
    /// Lo que se manda ahora: lo que cabe, o menos mientras se vacía una cola.
    pub bps: f32,
    /// Lo que se cree que cabe.
    fits: f32,
    /// Bits por segundo enviados de media, sin que un fotograma clave suelto cuente de más.
    used: f32,
    /// Se está usando buena parte de lo que cabe.
    busy: bool,
    /// Avisos seguidos con cola, y bits por segundo que han salido mientras tanto.
    queued: u32,
    out: f32,
    /// Última bajada de lo que cabe, y el retraso que había.
    lowered: Option<(Instant, f32)>,
    heard: Instant,
    /// Bytes enviados desde la última noticia.
    unheard: usize,
}

impl Control {
    pub fn new(now: Instant) -> Self {
        Self { bps: START, fits: START, used: 0.0, busy: false, queued: 0, out: 0.0, lowered: None, heard: now, unheard: 0 }
    }

    pub fn sent(&mut self, bytes: usize) {
        self.unheard += bytes;
    }

    /// Devuelve la tasa nueva si cambia.
    pub fn report(&mut self, r: Report, now: Instant) -> Option<u64> {
        if !(r.fbq.is_finite() && r.bps.is_finite()) {
            return None;
        }
        let dt = (now - self.heard).as_secs_f32().max(0.001);
        let sent = (self.unheard as f32 * 8.0 / dt).min(self.fits);
        self.used += (sent - self.used) * (1.0 - (-dt / 0.4).exp());
        (self.heard, self.unheard) = (now, 0);
        let before = self.bps;
        // Con la pantalla casi quieta, ni un retraso ni su falta dicen lo que cabe.
        // Si ya se usaba al empezar la cola, sigue valiendo aunque ahora se mande menos.
        self.busy = self.used > self.fits * 0.4 || self.busy && self.queued > 0;
        let since = self.lowered.map_or(f32::MAX, |(t, _)| (now - t).as_secs_f32());
        if r.fbq > QUEUE_MS {
            if self.queued == 0 {
                // Se parte de que sale lo mismo que entra: una pausa corta no pesa mucho.
                self.out = self.used;
            }
            self.queued += 1;
            self.out += (r.bps - self.out) * (1.0 - (-dt / 0.25).exp());
            // Tras bajar hay que esperar a que se note, salvo que la cola siga creciendo.
            let again = since > 0.5 || self.lowered.is_some_and(|(_, q)| r.fbq > q + 20.0);
            if self.busy && again {
                // Si sale menos de lo que se manda, lo que sale es lo que cabe.
                let short = self.out < self.used * 0.9;
                // Uno o dos avisos pueden ser la variación normal de una Wi-Fi.
                if self.queued > if short { 1 } else { 2 } {
                    let to = if short { self.out * 0.95 } else { self.fits * STEP };
                    self.fits = to.clamp(self.fits * 0.3, self.fits * STEP);
                    self.lowered = Some((now, r.fbq));
                }
            }
            // Mientras haya cola se manda menos, para que se vacíe.
            self.bps = self.fits * (1.0 - r.fbq / 200.0).max(0.1);
        } else {
            if self.queued > 2 && self.busy {
                // Se bajó de más: lo que ha salido mientras había cola sí cabe.
                self.fits = self.fits.max((self.out * 0.9).min(self.fits * 1.5));
            }
            self.queued = 0;
            // Solo sube si se está usando: con la pantalla quieta no se aprende nada.
            if self.used > self.fits * 0.6 && r.fbq < QUEUE_MS * 0.6 {
                // Recién bajada sube despacio, y cada vez más deprisa si no hay cola.
                self.fits *= 1.0 + dt.min(0.3) * (0.02 + 0.03 * since * since).min(0.5);
            }
            self.bps = self.fits;
        }
        self.fits = self.fits.clamp(MIN, MAX);
        self.bps = self.bps.clamp(MIN, MAX);
        (self.bps != before).then_some(self.bps as u64)
    }

    /// Sin noticias aunque se manda mucho: la red está atascada. Es pasajero: con la
    /// primera noticia buena se vuelve a lo que cabía.
    pub fn tick(&mut self, now: Instant) -> Option<u64> {
        if self.unheard < 100_000 || now - self.heard < Duration::from_millis(500) {
            return None;
        }
        (self.heard, self.unheard) = (now, 0);
        self.bps = (self.bps * 0.5).max(MIN);
        Some(self.bps as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Azar repetible.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn range(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.next()
        }
    }

    /// Una red y lo que se ve en la pantalla. Los tiempos van en segundos.
    struct Scene {
        secs: usize,
        /// Bits por segundo que caben.
        cap: fn(f64) -> f64,
        /// Cola máxima del router, en segundos de envío; lo que no entra se pierde.
        buffer: f64,
        /// Viaje de ida.
        trip: fn(f64) -> f64,
        /// Variación añadida al viaje, de 0 a esto, a tramos de 10 a 60 ms.
        jitter: f64,
        /// Paquetes perdidos al azar, de 0 a 1.
        loss: f64,
        /// Lo que se adelanta el reloj de quien envía, en partes por millón.
        skew: f64,
        /// Informes perdidos, y retraso añadido al azar (llegan en desorden).
        report_loss: f64,
        report_jitter: f64,
        /// Lo que pide el contenido respecto a la tasa; 0 es la pantalla casi quieta.
        motion: fn(f64) -> f64,
        /// Segundos con fotograma clave de 320 KB.
        keys: &'static [f64],
        seed: u64,
    }

    const BASE: Scene = Scene {
        secs: 20,
        cap: |_| 1e9,
        buffer: 0.3,
        trip: |_| 0.02,
        jitter: 0.0,
        loss: 0.0,
        skew: 0.0,
        report_loss: 0.0,
        report_jitter: 0.0,
        motion: |_| 1.0,
        keys: &[],
        seed: 7,
    };

    #[derive(Default)]
    struct Second {
        /// Tasa mínima y última del control, y lo enviado, en Mbps.
        low: f64,
        rate: f64,
        sent: f64,
        /// Cola que encontró cada imagen al salir, en milisegundos.
        queue: Vec<f64>,
    }

    struct Frame {
        sent: f64,
        bytes: usize,
        /// Paquetes que faltan, y llegada del último.
        left: usize,
        done: f64,
        dead: bool,
    }

    /// Igual que en el envío de vídeo con la tarjeta gráfica.
    fn target(bps: f32) -> (f64, f64) {
        let t = (bps as f64 * 0.85).clamp(4e5, 4e7);
        (t, if t < 1.5e6 { 20.0 } else if t < 3e6 { 30.0 } else { 60.0 })
    }

    fn simulate(s: &Scene) -> Vec<Second> {
        let t0 = Instant::now();
        let at = |t: f64| t0 + Duration::from_secs_f64(t);
        let (mut m, mut c, mut rng) = (Meter::new(t0), Control::new(t0), Rng(s.seed * 7919 + 1));
        let mut out: Vec<Second> = Vec::new();
        // Paquetes por salir: hora, imagen, bytes y veces que ya se ha mandado.
        let mut packets: Vec<(f64, usize, usize, u32)> = Vec::new();
        let mut frames: Vec<Frame> = Vec::new();
        let mut news: Vec<(f64, Report)> = Vec::new();
        let (mut free, mut due, mut first, mut last_arrival) = (0.0f64, 0.0f64, 0usize, 0.0f64);
        let (mut extra, mut extra_until) = (0.0, 0.0);
        let (mut missed, mut key, mut keys) = (false, None, s.keys.iter().peekable());
        let mut key_asked = -1.0;
        for ms in 0..s.secs * 1000 {
            let t = ms as f64 / 1000.0;
            if ms % 1000 == 0 {
                out.push(Second { low: f64::MAX, ..Default::default() });
            }
            let sec = out.last_mut().unwrap();
            for (_, r) in news.extract_if(.., |(when, _)| *when <= t) {
                // Ida y vuelta por JSON, como en la conexión.
                c.report(serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap(), at(t));
            }
            c.tick(at(t));
            sec.rate = c.bps as f64 / 1e6;
            sec.low = sec.low.min(sec.rate);

            if keys.next_if(|k| **k <= t).is_some() {
                key = Some(320_000.0);
            }
            if t >= due {
                let (rate, fps) = target(c.bps);
                let motion = (s.motion)(t);
                let mut bytes = if motion == 0.0 { rng.range(3000.0, 5000.0) } else { rate / 8.0 / fps * motion * rng.range(0.6, 1.4) };
                due = t + if motion == 0.0 { 1.0 / 7.0 } else { 1.0 / fps };
                if let Some(k) = key.take() {
                    bytes = bytes.max(k);
                }
                let bytes = bytes as usize;
                c.sent(bytes);
                sec.sent += bytes as f64 * 8.0 / 1e6;
                sec.queue.push((free - t).max(0.0) * 1000.0);
                let n = bytes.div_ceil(1200);
                packets.extend((0..n).map(|_| (t, frames.len(), bytes / n, 0)));
                frames.push(Frame { sent: t, bytes, left: n, done: 0.0, dead: false });
            }

            if t >= extra_until {
                extra = rng.range(0.0, s.jitter);
                extra_until = t + rng.range(0.01, 0.06);
            }
            let ready: Vec<_> = packets.extract_if(.., |p| p.0 <= t).collect();
            for (_, id, bytes, tries) in ready {
                let full = free - t > s.buffer;
                if !full {
                    free = free.max(t) + bytes as f64 * 8.0 / (s.cap)(t);
                }
                let arrives = (free.max(t) + (s.trip)(t) + extra).max(last_arrival);
                if full || rng.next() < s.loss {
                    // Se vuelve a pedir; a la tercera se da por perdida.
                    if tries < 2 {
                        packets.push((arrives + 0.01 + (s.trip)(t), id, bytes, tries + 1));
                    } else {
                        frames[id].dead = true;
                    }
                    continue;
                }
                last_arrival = arrives;
                let f = &mut frames[id];
                f.left -= 1;
                f.done = f.done.max(arrives);
            }

            // Se entregan en orden.
            while let Some(f) = frames.get(first) {
                if f.dead {
                    missed = true;
                } else if f.left == 0 && f.done <= t {
                    m.frame(at(t), f.sent * 1000.0 * (1.0 + s.skew / 1e6), f.bytes, missed);
                    if missed && t - key_asked > 0.25 {
                        let (rate, fps) = target(c.bps);
                        (key, key_asked) = (Some(rate / 8.0 / fps * 4.0), t);
                    }
                    missed = false;
                } else {
                    break;
                }
                first += 1;
            }
            if let Some(r) = m.report(at(t)) {
                if rng.next() >= s.report_loss {
                    news.push((t + (s.trip)(t) + rng.range(0.0, s.report_jitter), r));
                }
            }
        }
        out
    }

    struct Sum {
        /// Tasa mínima del control y media enviada, en Mbps.
        low: f64,
        sent: f64,
        /// Cola: parte de las imágenes con menos de 50 ms, percentil 95 y peor caso.
        good: f64,
        p95: f64,
        worst: f64,
    }

    fn sum(name: &str, r: &[Second], from: usize, to: usize) -> Sum {
        let part = &r[from..to];
        let mut q: Vec<f64> = part.iter().flat_map(|s| s.queue.iter().copied()).collect();
        q.sort_by(f64::total_cmp);
        let s = Sum {
            low: part.iter().map(|s| s.low).fold(f64::MAX, f64::min),
            sent: part.iter().map(|s| s.sent).sum::<f64>() / part.len() as f64,
            good: q.iter().filter(|q| **q < 50.0).count() as f64 / q.len() as f64,
            p95: q[q.len() * 95 / 100],
            worst: q[q.len() - 1],
        };
        println!("{name:<34} s {from:>2}-{to:<2} mín {:5.2}  env {:5.2} Mbps  <50 ms {:5.1} %  p95 {:4.0}  peor {:4.0} ms", s.low, s.sent, s.good * 100.0, s.p95, s.worst);
        s
    }

    #[test]
    fn quieto_con_claves_sueltas_no_se_hunde() {
        for (name, cap) in [("quieto, mismo PC", (|_| 1e9) as fn(f64) -> f64), ("quieto, 20 Mbps", |_| 20e6), ("quieto, 45 Mbps", |_| 45e6)] {
            // De 10 a 14 s vuelve el movimiento.
            let r = simulate(&Scene { secs: 14, cap, motion: |t| if t < 10.0 { 0.0 } else { 1.0 }, keys: &[2.0, 4.0, 4.3, 7.0, 9.5], ..BASE });
            sum(name, &r, 0, 10);
            assert!(r[9].rate > 9.0);
            let back = sum("  vuelve el movimiento", &r, 11, 14);
            assert!(back.sent > 8.0 && back.good > 0.97);
        }
    }

    /// El fallo visto: un retraso de la clave que no es de la red, sin más que imágenes pequeñas.
    #[test]
    fn un_retraso_puntual_quieto_no_cuenta() {
        let t = Instant::now();
        let mut c = Control::new(t);
        for i in 0..100u64 {
            c.sent(if i == 20 { 320_000 } else { 4_000 });
            let fbq = match i { 20 => 180.0, 21 => 60.0, 22 => 20.0, _ => 1.0 };
            c.report(Report { fbq, bps: 400_000.0, lost: 0 }, t + Duration::from_millis(143 * (i + 1)));
        }
        println!("retraso puntual, quieto: acaba en {:.2} Mbps", c.bps / 1e6);
        assert!(c.bps >= 9e6, "{}", c.bps);
    }

    #[test]
    fn enlaces_fijos() {
        for (name, cap, fits) in [("fijo 3 Mbps", (|_| 3e6) as fn(f64) -> f64, 3.0), ("fijo 6 Mbps", |_| 6e6, 6.0), ("fijo 20 Mbps", |_| 20e6, 20.0), ("fijo 100 Mbps", |_| 100e6, 40.0)] {
            for seed in 1..4 {
                let r = simulate(&Scene { cap, seed, ..BASE });
                sum(&format!("{name} (arranque)"), &r, 0, 3);
                let s = sum(name, &r, 5, 20);
                assert!(s.sent > fits * 0.72 && s.good > 0.95, "{name}");
            }
        }
    }

    #[test]
    fn contenido_que_pesa_menos_de_lo_pedido() {
        // Ratos de mucho y de poco movimiento.
        let r = simulate(&Scene { secs: 30, cap: |_| 20e6, motion: |t| [0.3, 1.0, 0.0, 0.6, 1.0][(t / 2.0) as usize % 5], keys: &[4.5, 14.5, 24.5], ..BASE });
        let s = sum("contenido variable, 20 Mbps", &r, 5, 30);
        assert!(s.low > 5.0 && s.good > 0.95);
    }

    #[test]
    fn caida_de_30_a_5_y_vuelta() {
        for seed in 1..4 {
            let r = simulate(&Scene { secs: 36, cap: |t| if (10.0..20.0).contains(&t) { 5e6 } else { 30e6 }, seed, ..BASE });
            sum("caída 30 a 5 (dos segundos)", &r, 10, 12);
            let low = sum("caída 30 a 5 (después)", &r, 12, 20);
            assert!(low.sent > 3.2 && low.good > 0.97);
            let back = sum("vuelta a 30", &r, 28, 36);
            assert!(back.sent > 20.0 && back.good > 0.97);
        }
    }

    #[test]
    fn wifi_con_variacion_de_retraso() {
        for (name, cap, fits) in [("wifi 5-30 ms, 100 Mbps", (|_| 100e6) as fn(f64) -> f64, 15.0), ("wifi 5-30 ms, 20 Mbps", |_| 20e6, 9.0)] {
            for seed in 1..5 {
                let r = simulate(&Scene { cap, trip: |_| 0.01, jitter: 0.025, seed, secs: 30, ..BASE });
                let s = sum(name, &r, 5, 30);
                assert!(s.sent > fits && s.low > 4.0 && s.good > 0.97, "{name}");
            }
        }
    }

    #[test]
    fn perdidas_al_azar_sin_atasco() {
        for (name, loss, least) in [("pérdidas 0,5 %, 50 Mbps", 0.005, 25.0), ("pérdidas 2 %, 50 Mbps", 0.02, 7.0)] {
            for seed in 1..4 {
                let r = simulate(&Scene { cap: |_| 50e6, loss, seed, ..BASE });
                let s = sum(name, &r, 5, 20);
                assert!(s.sent > least && s.good > 0.97, "{name}");
            }
        }
    }

    #[test]
    fn todo_a_la_vez() {
        for seed in 1..4 {
            let r = simulate(&Scene { cap: |_| 20e6, trip: |_| 0.01, jitter: 0.025, loss: 0.01, report_loss: 0.2, report_jitter: 0.15, skew: 50.0, seed, secs: 30, ..BASE });
            let s = sum("wifi + pérdidas + informes mal", &r, 5, 30);
            assert!(s.sent > 6.0 && s.good > 0.95);
        }
    }

    #[test]
    fn cola_muy_corta_en_el_router() {
        let r = simulate(&Scene { cap: |_| 6e6, buffer: 0.01, ..BASE });
        let s = sum("6 Mbps, solo 40 ms de cola", &r, 5, 20);
        assert!(s.sent > 1.5 && s.sent < 6.5);
    }

    #[test]
    fn relojes_que_se_separan() {
        for (name, skew) in [("reloj +50 ppm", 50.0), ("reloj -50 ppm", -50.0)] {
            let r = simulate(&Scene { cap: |_| 20e6, skew, secs: 120, ..BASE });
            let s = sum(name, &r, 60, 120);
            assert!(s.sent > 14.0 && s.good > 0.98);
        }
    }

    #[test]
    fn cambio_de_ruta() {
        let r = simulate(&Scene { cap: |_| 20e6, trip: |t| if t < 10.0 { 0.02 } else { 0.04 }, secs: 30, ..BASE });
        let s = sum("ruta +20 ms, en movimiento", &r, 10, 18);
        assert!(s.low > 6.0);
        assert!(sum("  después", &r, 18, 30).sent > 14.0);
        let r = simulate(&Scene { trip: |t| if t < 5.0 { 0.02 } else { 0.04 }, motion: |t| if t < 15.0 { 0.0 } else { 1.0 }, ..BASE });
        assert!(sum("ruta +20 ms, quieto", &r, 5, 20).low > 7.0);
    }

    #[test]
    fn informes_perdidos_o_en_desorden() {
        for (name, cap, fits) in [("informes mal, 6 Mbps", (|_| 6e6) as fn(f64) -> f64, 6.0), ("informes mal, 20 Mbps", |_| 20e6, 20.0)] {
            for seed in 1..4 {
                let r = simulate(&Scene { cap, report_loss: 0.3, report_jitter: 0.15, seed, ..BASE });
                let s = sum(name, &r, 5, 20);
                assert!(s.sent > fits * 0.6 && s.good > 0.95, "{name}");
            }
        }
    }

    #[test]
    fn sin_noticias_baja_y_luego_se_recupera() {
        let t = Instant::now();
        let mut c = Control::new(t);
        assert_eq!(c.tick(t + Duration::from_secs(5)), None);
        c.sent(200_000);
        assert_eq!(c.tick(t + Duration::from_secs(5)), Some(5_000_000));
        c.report(Report { fbq: 0.0, bps: 5e6, lost: 0 }, t + Duration::from_millis(5100));
        assert!(c.bps >= START);
    }

    #[test]
    fn el_informe_empieza_por_fbq() {
        let r = Report { fbq: 1.5, bps: 2e6, lost: 3 };
        let json = serde_json::to_vec(&r).unwrap();
        assert!(json.starts_with(b"{\"fbq\""));
        assert_eq!(serde_json::from_slice::<Report>(&json).unwrap(), r);
    }
}
