//! Colchón entre la red y la salida de sonido. Todo son cuentas: la hora se le
//! pasa, así que se prueba sin altavoces ni esperas.
//!
//! Con cada bloque que llega mira la holgura: lo guardado menos lo que hace que la salida
//! recogió por última vez. Así no importa en qué momento de su periodo llegue. Si durante unos segundos
//! siempre ha sobrado, ese sonido solo es retraso y se quita un trozo; si casi no queda
//! holgura, se alarga un poco antes de que se corte. Los trozos se quitan y se ponen
//! donde la onda se repite, con un fundido corto, sin cambiar el tono. Si aun así falta
//! sonido, se repite la última onda apagándose y se guarda más margen un rato.

use std::collections::VecDeque;
use std::time::Instant;

/// Holgura que debe tener hasta el bloque que más se retrasa.
const MARGIN_MS: f64 = 3.0;
/// Con menos que esto se alarga ya.
const LOW_MS: f64 = 1.0;
/// Cuánto se deja crecer sobre el margen antes de recortar.
const EXTRA_MS: f64 = 4.0;
/// Margen extra por cada corte de la red, hasta un tope; se olvida poco a poco.
const LEARN_MS: f64 = 5.0;
const LEARN_MAX_MS: f64 = 40.0;
const FORGET_MS: f64 = 4_000.0;
/// Lo que sobra al empezar, mientras no se conoce la red. En Linux la salida recoge a
/// tirones de 30 a 50 ms.
const START_MS: f64 = if cfg!(target_os = "linux") { 60.0 } else { 20.0 };
/// Con más que esto (la red se atascó y llegó todo junto) se salta a lo último.
const MAX_MS: f64 = 140.0;
/// Si falta sonido más de esto no es la red: el otro PC se ha callado.
const PAUSE_MS: f64 = 120.0;
/// Fundido de los empalmes.
const FADE_MS: f64 = 2.5;
/// Trozo más largo que se quita o se repite de una vez: una onda de 100 Hz.
const LAG_MS: f64 = 10.0;
/// Lo que dura la última onda repetida al faltar sonido.
const GHOST_MS: f64 = 20.0;
/// La memoria: ocho tramos de medio segundo.
const BUCKET_MS: f64 = 500.0;
const BUCKETS: usize = 8;

/// La menor y la mayor holgura de cada tramo, el actual el último.
#[derive(Default)]
struct Window {
    buckets: VecDeque<(isize, isize)>,
    /// Muestras servidas en el tramo actual.
    used: usize,
}

impl Window {
    fn note(&mut self, slack: isize, bucket: usize) {
        if self.buckets.is_empty() || self.used >= bucket {
            self.used = 0;
            self.buckets.push_back((slack, slack));
            if self.buckets.len() > BUCKETS {
                self.buckets.pop_front();
            }
        }
        let b = self.buckets.back_mut().unwrap();
        *b = (b.0.min(slack), b.1.max(slack));
    }

    /// La menor de los últimos `n` tramos, si ya han pasado.
    fn low(&self, n: usize) -> Option<isize> {
        (self.buckets.len() >= n.max(1)).then(|| self.buckets.iter().rev().take(n).map(|b| b.0).min().unwrap_or(0))
    }

    /// La menor de todas, cuando ya hay unos segundos.
    fn low_all(&self) -> Option<isize> {
        self.low(self.buckets.len().max(BUCKETS / 2))
    }

    /// Entre la mayor y la menor: lo que varía la red.
    fn spread(&self) -> Option<usize> {
        Some((self.buckets.iter().map(|b| b.1).max()? - self.low_all()?) as usize)
    }

    fn shift(&mut self, by: isize) {
        for b in &mut self.buckets {
            *b = (b.0 + by, b.1 + by);
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// La última onda, repitiéndose y apagándose mientras no llega sonido.
#[derive(Default)]
struct Ghost {
    wave: Vec<f32>,
    pos: usize,
    gain: f32,
    step: f32,
}

/// Muestras intercaladas ya en el formato de la salida.
pub struct Jitter {
    buf: VecDeque<f32>,
    channels: usize,
    /// Muestras por canal en un milisegundo.
    ms: f64,
    playing: bool,
    /// Lo que lleva faltando sonido. `None`: aún no ha sonado nada.
    dry: Option<usize>,
    /// Lo que lleva esperando lo guardado a que haya bastante para empezar.
    waited: usize,
    learned: f64,
    start: usize,
    /// Lo que dura lo último que llegó.
    block: usize,
    window: Window,
    /// Cuándo recogió la salida por última vez, y cuánto.
    filled: Option<(Instant, usize)>,
    since_splice: usize,
    fade_in: usize,
    /// Lo último que ha sonado.
    past: VecDeque<f32>,
    ghost: Ghost,
    pub stats: Stats,
}

/// Para el registro: cuántas veces ha faltado sonido y cuánto ha esperado de media.
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub gaps: u32,
    pub shorter: u32,
    pub longer: u32,
    waited: f64,
    blocks: f64,
    rate: f64,
}

impl Stats {
    /// Milisegundos que espera de media cada bloque desde que llega hasta que se sirve.
    pub fn wait_ms(&self) -> f64 {
        self.waited / self.blocks.max(1.0) / self.rate * 1000.0
    }
}

impl Jitter {
    pub fn new(rate: f64, channels: usize) -> Self {
        let ms = rate / 1000.0;
        Self {
            buf: VecDeque::new(),
            channels: channels.max(1),
            ms,
            playing: false,
            dry: None,
            waited: 0,
            learned: 0.0,
            start: (START_MS * ms) as usize,
            block: 0,
            window: Window::default(),
            filled: None,
            since_splice: 0,
            fade_in: 0,
            past: VecDeque::new(),
            ghost: Ghost::default(),
            stats: Stats { rate, ..Default::default() },
        }
    }

    fn frames(&self, ms: f64) -> usize {
        (ms * self.ms) as usize
    }

    fn level(&self) -> usize {
        self.buf.len() / self.channels
    }

    fn margin(&self) -> usize {
        self.frames(MARGIN_MS + self.learned)
    }

    pub fn push(&mut self, samples: &[f32], now: Instant) {
        if let (true, Some((at, n))) = (self.playing, self.filled) {
            let since = self.frames((now.saturating_duration_since(at).as_secs_f64() * 1000.0).min(PAUSE_MS));
            let slack = self.level() as isize - since as isize;
            self.window.note(slack, self.frames(BUCKET_MS));
            self.stats.waited += (slack + n as isize).max(0) as f64;
            self.stats.blocks += 1.0;
        }
        self.block = samples.len() / self.channels;
        self.buf.extend(samples);
        // Nadie recoge (sin salida o atascada): solo interesa lo último.
        if self.level() > self.frames(MAX_MS * 2.0) {
            let extra = self.level() - self.start;
            self.buf.drain(..extra * self.channels);
            self.window.clear();
            self.fade_in = self.frames(FADE_MS);
        }
    }

    pub fn fill<T: cpal::Sample + cpal::FromSample<f32>>(&mut self, out: &mut [T], now: Instant) {
        let n = out.len() / self.channels;
        self.filled = Some((now, n));
        self.window.used += n;
        self.learned = (self.learned - n as f64 / self.ms / FORGET_MS).max(0.0);
        if !self.playing {
            self.resume(n);
        }
        if self.playing {
            self.adjust(n);
        }
        let have = if self.playing { self.level().min(n) } else { 0 };
        let fade = self.frames(FADE_MS).max(1);
        for (i, frame) in out.chunks_exact_mut(self.channels).enumerate() {
            if i == have && self.playing {
                self.run_dry();
            }
            let real = i < have;
            let gain = 1.0 - self.fade_in as f32 / fade as f32;
            for (c, s) in frame.iter_mut().enumerate() {
                let mut v = if real { self.buf.pop_front().unwrap_or(0.0) * gain } else { 0.0 };
                if self.ghost.gain > 0.0 {
                    v += self.ghost.wave[self.ghost.pos * self.channels + c] * self.ghost.gain;
                }
                self.past.push_back(v);
                *s = T::from_sample(v);
            }
            if real {
                self.fade_in = self.fade_in.saturating_sub(1);
            }
            if self.ghost.gain > 0.0 {
                self.ghost.gain -= self.ghost.step;
                self.ghost.pos = (self.ghost.pos + 1) % (self.ghost.wave.len() / self.channels);
            }
        }
        if let (false, Some(d)) = (self.playing, self.dry.as_mut()) {
            *d += n - have;
        }
        let keep = self.frames(LAG_MS + FADE_MS) * self.channels;
        let extra = self.past.len().saturating_sub(keep);
        self.past.drain(..extra);
    }

    /// Mira si ya hay bastante para empezar o para seguir tras un corte.
    fn resume(&mut self, n: usize) {
        if self.buf.is_empty() {
            self.waited = 0;
            return;
        }
        // Tras un corte corto ya se va más atrasado, lo justo para el siguiente igual.
        let gap = self.dry.is_some_and(|d| d < self.frames(PAUSE_MS));
        let spare = if gap { self.margin() } else { self.start };
        self.waited += n;
        if self.level() < n + spare && self.waited < 2 * n + spare {
            return;
        }
        if gap {
            self.learned = (self.learned + LEARN_MS).min(LEARN_MAX_MS);
            self.stats.gaps += 1;
        }
        self.playing = true;
        self.dry = None;
        self.waited = 0;
        self.since_splice = 0;
        self.fade_in = self.frames(FADE_MS);
        self.ghost.step = self.ghost.gain / self.fade_in.max(1) as f32;
    }

    /// Se acabó lo guardado: sigue la última onda, apagándose.
    fn run_dry(&mut self) {
        self.playing = false;
        self.dry = Some(0);
        self.window.clear();
        let past = self.past.make_contiguous();
        let frames = past.len() / self.channels;
        let (lo, hi, fade) = ((FADE_MS * self.ms) as usize, (LAG_MS * self.ms) as usize, (FADE_MS * self.ms) as usize);
        if frames < hi + fade {
            return;
        }
        // Al revés que en un empalme: se compara el final con lo de antes.
        let tail = frames - fade;
        let lag = best_lag(past, self.channels, tail, lo..=hi, fade, false);
        self.ghost = Ghost { wave: past[(frames - lag) * self.channels..].to_vec(), pos: 0, gain: 1.0, step: 1.0 / (GHOST_MS * self.ms) as f32 };
    }

    /// Quita lo que sobra o alarga lo que hay, como mucho un trozo cada vez.
    fn adjust(&mut self, n: usize) {
        self.since_splice += n;
        let (lo, hi, fade) = (self.frames(FADE_MS), self.frames(LAG_MS), self.frames(FADE_MS));
        let margin = self.margin();
        let level = self.level();

        if level > n + self.frames(MAX_MS) {
            let cut = level - n - self.start.max(margin);
            shorten(&mut self.buf, self.channels, cut, fade);
            self.window.clear();
            self.since_splice = 0;
            self.stats.shorter += 1;
            return;
        }
        if let Some(s) = self.window.spread() {
            self.start = (s + margin + self.block).clamp(self.frames(10.0), self.frames(60.0));
        }

        let need = margin as isize;
        let short = self.window.low(1).filter(|l| *l < self.frames(LOW_MS) as isize);
        if let (Some(low), true) = (short, self.since_splice >= self.frames(100.0) && level >= lo + 2 * fade) {
            let max = ((need - low) as usize).clamp(lo, hi).min(level - fade);
            let lag = best_lag(self.buf.make_contiguous(), self.channels, 0, lo..=max, fade, true);
            lengthen(&mut self.buf, self.channels, lag, fade);
            self.spliced(lag as isize);
            self.stats.longer += 1;
            return;
        }

        // Lo que ha sobrado siempre en 4 s, o mucho en el último: esto se quita más deprisa.
        let over = |low: Option<isize>, more: f64| low.map_or(0, |l| (l - need - self.frames(more) as isize).max(0) as usize);
        let fast = over(self.window.low(2), 15.0);
        let (excess, every) = if fast >= lo { (fast, 100.0) } else { (if over(self.window.low_all(), EXTRA_MS) > 0 { over(self.window.low_all(), 0.0) } else { 0 }, 200.0) };
        let max = excess.min(hi).min(level.saturating_sub(n + fade));
        if max >= lo && self.since_splice >= self.frames(every) {
            let lag = best_lag(self.buf.make_contiguous(), self.channels, 0, lo..=max, fade, true);
            shorten(&mut self.buf, self.channels, lag, fade);
            self.spliced(-(lag as isize));
            self.stats.shorter += 1;
        }
    }

    fn spliced(&mut self, by: isize) {
        self.window.shift(by);
        self.since_splice = 0;
    }

    /// Lo tira todo (silenciado): al volver no suena nada viejo.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.past.clear();
        self.ghost = Ghost::default();
        self.window.clear();
        self.playing = false;
        self.dry = None;
        self.waited = 0;
    }
}

/// A qué distancia de `at` se parece más la onda a la de `at` (hacia delante, o hacia atrás
/// si no cabe). Con todo igual de parecido (silencio) gana la más larga si `longest`.
fn best_lag(x: &[f32], channels: usize, at: usize, lags: std::ops::RangeInclusive<usize>, len: usize, longest: bool) -> usize {
    let frames = x.len() / channels;
    let back = at > 0;
    let mono = |i: usize| x[i * channels] + if channels > 1 { x[i * channels + 1] } else { 0.0 };
    let step = (len / 60).max(1);
    let score = |lag: usize| {
        let other = if back { at - lag } else { at + lag };
        let (mut ab, mut aa, mut bb) = (0f32, 0f32, 0f32);
        for i in (0..len).step_by(step) {
            let (a, b) = (mono(at + i), mono(other + i));
            ab += a * b;
            aa += a * a;
            bb += b * b;
        }
        if aa * bb > 1e-9 { ab / (aa * bb).sqrt() } else { 0.0 }
    };
    let (lo, hi) = (*lags.start(), *lags.end());
    debug_assert!(if back { hi <= at } else { hi + len <= frames });
    let mut best = (f32::MIN, lo);
    let mut lag = lo;
    while lag <= hi {
        let s = score(lag);
        if s > best.0 || (longest && s >= best.0 - 1e-3) {
            best = (s.max(best.0), lag);
        }
        lag += step.min(2);
    }
    best.1
}

/// Quita `cut` tramas del principio, pasando con un fundido de lo de antes a lo de después.
fn shorten(buf: &mut VecDeque<f32>, channels: usize, cut: usize, fade: usize) {
    for i in 0..fade.min(buf.len() / channels - cut) {
        let w = (i as f32 + 0.5) / fade as f32;
        for c in 0..channels {
            let (a, b) = (i * channels + c, (cut + i) * channels + c);
            buf[b] = buf[a] * (1.0 - w) + buf[b] * w;
        }
    }
    buf.drain(..cut * channels);
}

/// Repite las `extra` primeras tramas, volviendo al principio con un fundido.
fn lengthen(buf: &mut VecDeque<f32>, channels: usize, extra: usize, fade: usize) {
    let first: Vec<f32> = buf.iter().take((extra + fade) * channels).copied().collect();
    for i in 0..fade {
        let w = (i as f32 + 0.5) / fade as f32;
        for c in 0..channels {
            let k = i * channels + c;
            buf[k] = first[extra * channels + k] * (1.0 - w) + first[k] * w;
        }
    }
    for v in first[..extra * channels].iter().rev() {
        buf.push_front(*v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 48_000;
    const BLOCK: usize = RATE / 100;

    /// Azar repetible, de 0 a 1.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as f64 / (1u64 << 31) as f64
        }
    }

    /// Lo que sale de una red de mentira hacia una salida que recoge 10 ms cada 10 ms.
    struct Heard {
        /// Desde que llega un bloque hasta que suena, de media, en cada segundo.
        wait: Vec<f64>,
        /// Milisegundos sin sonido guardado, en cada segundo.
        dry: Vec<f64>,
        /// El mayor salto entre dos muestras seguidas.
        jump: f32,
        stats: Stats,
    }

    impl Heard {
        fn wait_after(&self, s: usize) -> f64 {
            let v: Vec<f64> = self.wait[s..].iter().copied().filter(|w| w.is_finite()).collect();
            v.iter().sum::<f64>() / v.len() as f64
        }
        fn dry_after(&self, s: usize) -> f64 {
            self.dry[s..].iter().sum()
        }
    }

    /// `net(n)`: retraso en ms del bloque `n`, o `None` si se pierde (al llegar el siguiente
    /// se rellena, como hace el decodificador). `ppm`: cuánto más rápido va la salida.
    fn play(secs: usize, block_ms: usize, ppm: f64, mut net: impl FnMut(usize) -> Option<f64>) -> Heard {
        let tone = |i: usize| ((i % RATE) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
        let frames = block_ms * BLOCK / 10;
        // Llegadas en orden, como en una cola: ninguno adelanta al anterior.
        let (mut arrivals, mut last, mut pending) = (VecDeque::new(), 0f64, 0);
        for n in 0..secs * 1000 / block_ms {
            pending += 1;
            if let Some(d) = net(n) {
                last = last.max((n * block_ms) as f64 + 3.0 + d);
                arrivals.push_back((last, n + 1 - pending, pending));
                pending = 0;
            }
        }
        let zero = Instant::now();
        let at_ms = |ms: f64| zero + std::time::Duration::from_secs_f64(ms / 1000.0);
        let mut j = Jitter::new(RATE as f64, 2);
        let mut out = vec![0f32; BLOCK * 2];
        let (mut wait, mut dry) = (vec![(0.0, 0.0); secs], vec![0f64; secs]);
        let (mut jump, mut prev, mut sounded) = (0f32, 0f32, false);
        for k in 0..secs * 100 {
            let now = k as f64 * 10.0 * (1.0 - ppm / 1e6);
            let s = ((now / 1000.0) as usize).min(secs - 1);
            while arrivals.front().is_some_and(|a| a.0 <= now) {
                let (at, first, blocks) = arrivals.pop_front().unwrap();
                wait[s].0 += now - at + j.level() as f64 / 48.0;
                wait[s].1 += 1.0;
                let pcm: Vec<f32> = (first * frames..(first + blocks) * frames).flat_map(|i| [tone(i); 2]).collect();
                j.push(&pcm, at_ms(at));
            }
            let before = j.level();
            j.fill(&mut out, at_ms(now));
            sounded |= j.playing;
            // El último segundo no cuenta: ahí se acaban los bloques.
            if sounded && !j.playing && s + 1 < secs {
                dry[s] += (BLOCK - before.min(BLOCK)) as f64 / 48.0;
            }
            for f in out.as_chunks::<2>().0 {
                jump = jump.max((f[0] - prev).abs());
                prev = f[0];
            }
        }
        Heard { wait: wait.iter().map(|w| w.0 / w.1).collect(), dry, jump, stats: j.stats }
    }

    /// Un tono de 440 Hz salta como mucho 0,029 entre muestras; con empalmes, poco más.
    const SMOOTH: f32 = 0.06;

    #[test]
    fn red_estable() {
        let mut dice = Dice(1);
        let h = play(60, 10, 0.0, |_| Some(dice.roll()));
        println!("estable: espera {:.1} ms, sin sonido {:.1} ms, salto {:.3}, {:?}", h.wait_after(10), h.dry_after(0), h.jump, h.stats);
        assert_eq!(h.dry_after(0), 0.0);
        assert!(h.wait_after(10) < 20.0, "{}", h.wait_after(10));
        assert!(h.jump < SMOOTH, "{}", h.jump);
    }

    #[test]
    fn red_que_varia_de_5_a_30_ms() {
        for ms in [5.0, 10.0, 20.0, 30.0] {
            let mut dice = Dice(ms as u64);
            let h = play(120, 10, 0.0, |_| Some(dice.roll() * ms));
            println!("varía {ms} ms: espera {:.1} ms, sin sonido {:.1} ms (tras 5 s {:.1}), salto {:.3}, {:?}", h.wait_after(10), h.dry_after(0), h.dry_after(5), h.jump, h.stats);
            assert!(h.wait_after(10) < 20.0 + ms, "{}", h.wait_after(10));
            assert!(h.dry_after(5) < 60.0, "{}", h.dry_after(5));
            assert!(h.jump < SMOOTH, "{}", h.jump);
        }
    }

    #[test]
    fn con_perdidas() {
        for loss in [0.01, 0.05] {
            let mut dice = Dice(7);
            let h = play(120, 10, 0.0, |n| (n == 0 || dice.roll() > loss).then(|| dice.roll() * 3.0));
            println!("pérdidas {:.0} %: espera {:.1} ms, sin sonido {:.1} ms (tras 10 s {:.1}), salto {:.3}, {:?}", loss * 100.0, h.wait_after(10), h.dry_after(0), h.dry_after(10), h.jump, h.stats);
            assert!(h.wait_after(10) < 45.0, "{}", h.wait_after(10));
            // Menos de uno por mil sin tapar con sonido de verdad.
            assert!(h.dry_after(10) < 110.0, "{}", h.dry_after(10));
            assert!(h.jump < SMOOTH, "{}", h.jump);
        }
    }

    #[test]
    fn relojes_que_se_separan() {
        for ppm in [50.0, -50.0, 200.0, -200.0] {
            let mut dice = Dice(3);
            let h = play(900, 10, ppm, |_| Some(dice.roll() * 2.0));
            println!("{ppm} ppm: espera {:.1} ms (último minuto {:.1}), sin sonido {:.1} ms, salto {:.3}, {:?}", h.wait_after(10), h.wait_after(840), h.dry_after(0), h.jump, h.stats);
            assert_eq!(h.dry_after(0), 0.0);
            assert!(h.wait_after(840) < 22.0, "{}", h.wait_after(840));
            assert!(h.jump < SMOOTH, "{}", h.jump);
        }
    }

    #[test]
    fn atasco_que_llega_de_golpe() {
        // A los 20 s la red se para 100 ms y a los 40 s, 300 ms.
        let h = play(60, 10, 0.0, |n| {
            let t = n as f64 * 10.0;
            let stall = [(20_000.0, 100.0), (40_000.0, 300.0)];
            Some(stall.iter().map(|(at, len)| if t >= *at && t < at + len { at + len - t } else { 0.0 }).sum())
        });
        println!("atasco: antes {:.1}, a los 3 s {:.1}, final {:.1}; salto {:.3}, {:?}", h.wait[18], h.wait[24], h.wait[58], h.jump, h.stats);
        assert!(h.wait[24] < 45.0 && h.wait[58] < 35.0, "{:?}", h.wait);
        assert!(h.jump < SMOOTH, "{}", h.jump);
    }

    #[test]
    fn bloques_de_20_ms_de_la_version_anterior() {
        let mut dice = Dice(5);
        let h = play(60, 20, 0.0, |_| Some(dice.roll() * 2.0));
        println!("bloques de 20 ms: espera {:.1} ms, sin sonido {:.1} ms, {:?}", h.wait_after(10), h.dry_after(0), h.stats);
        assert_eq!(h.dry_after(0), 0.0);
        assert!(h.wait_after(10) < 25.0, "{}", h.wait_after(10));
    }

    #[test]
    fn pausa_y_vuelta() {
        let mut j = Jitter::new(1000.0, 1);
        let mut out = [0f32; 10];
        let mut now = Instant::now();
        let mut run = |j: &mut Jitter, blocks: usize, v: f32| {
            let mut first = None;
            for k in 0..blocks {
                now += std::time::Duration::from_millis(10);
                if v != 0.0 {
                    j.push(&[v; 10], now);
                }
                j.fill(&mut out, now);
                if first.is_none() && out[9] == v {
                    first = Some(k * 10);
                }
            }
            (first, out[9])
        };
        assert!(run(&mut j, 400, 0.5).0.is_some_and(|ms| ms <= START_MS as usize + 10));
        run(&mut j, 100, 0.0);
        assert_eq!((j.playing, j.level()), (false, 0));
        let learned = j.learned;
        // Al volver no cuenta como fallo de la red ni suena nada viejo.
        let (first, last) = run(&mut j, 50, 0.25);
        assert_eq!(last, 0.25);
        assert!(first.is_some_and(|ms| ms <= START_MS as usize + 10), "{first:?}");
        assert!(j.learned <= learned && j.stats.gaps == 0);
    }

    #[test]
    fn un_sonido_suelto_y_corto_suena() {
        let mut j = Jitter::new(1000.0, 1);
        let mut out = [0f32; 10];
        let now = Instant::now();
        j.push(&[0.5; 10], now);
        let heard = (0..20).any(|_| {
            j.fill(&mut out, now);
            out.iter().any(|v| *v > 0.4)
        });
        assert!(heard);
        assert_eq!(j.level(), 0);
    }

    #[test]
    fn sin_salida_no_crece_y_silenciar_lo_vacia() {
        let now = Instant::now();
        let mut j = Jitter::new(1000.0, 2);
        for _ in 0..1000 {
            j.push(&[0.1; 20], now);
        }
        assert!(j.level() <= 280 && j.buf.len() % 2 == 0);
        j.fill(&mut [0f32; 20], now);
        j.clear();
        let mut out = [1f32; 20];
        j.fill(&mut out, now);
        assert_eq!(out, [0.0; 20]);
    }

    #[test]
    fn los_empalmes_no_se_notan() {
        let sine = |n: usize| (0..n).flat_map(|i| [(i as f32 * 0.0576).sin(); 2]).collect::<VecDeque<f32>>();
        let smooth = |b: &VecDeque<f32>| b.iter().step_by(2).zip(b.iter().skip(2).step_by(2)).all(|(a, b)| (a - b).abs() < 0.08);
        let mut b = sine(2000);
        let lag = best_lag(b.make_contiguous(), 2, 0, 120..=480, 120, true);
        shorten(&mut b, 2, lag, 120);
        assert_eq!(b.len(), (2000 - lag) * 2);
        assert!(lag > 400 && smooth(&b), "{lag}");
        let mut b = sine(2000);
        let lag = best_lag(b.make_contiguous(), 2, 0, 120..=480, 120, false);
        lengthen(&mut b, 2, lag, 120);
        assert_eq!(b.len(), (2000 + lag) * 2);
        assert!(smooth(&b), "{lag}");
    }
}
