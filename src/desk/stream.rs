//! La imagen durante una sesión (fases 6 y 7 del plan).
//!
//! - `Sender`, en el PC ayudado: captura, codifica y entrega los fotogramas a la
//!   sesión WebRTC, en un hilo propio. Sin colas: si va atrasado, se salta imágenes.
//!   La tasa sigue a la estimación de ancho de banda de str0m.
//! - `Viewer`, en el PC que ayuda: decodifica en otro hilo y deja la última imagen
//!   lista para la textura.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender as MpscSender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{Capturer, Frame, Monitor, Shot};
use crate::codec::{Decoder, Rgba};
#[cfg(windows)]
use crate::gpu_encode::GpuEncoder;
use crate::health::Beat;
#[cfg(target_os = "linux")]
use crate::linux::gpu_encode::GpuEncoder;
#[cfg(target_os = "macos")]
use crate::mac::gpu_encode::GpuEncoder;
use crate::rtc::RtcEvent;
use crate::soft_encode::SoftEncoder;

/// Tasa con la que se empieza, antes de que llegue la primera estimación.
const START_BITRATE: u64 = 5_000_000;
const MIN_BITRATE: u64 = 400_000;
/// Tope al codificar con el procesador y con la tarjeta gráfica.
const MAX_BITRATE: u64 = 16_000_000;
const MAX_BITRATE_GPU: u64 = 40_000_000;
/// Entre fotogramas clave pedidos por el otro PC.
const KEY_EVERY: Duration = Duration::from_millis(400);
/// Con más imágenes que estas sin descomprimir, se salta a un fotograma clave.
const MAX_WAITING: usize = 30;

pub struct Sender {
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    estimate: Arc<AtomicU64>,
    /// Imágenes por segundo que puede con ellas el otro PC.
    max_fps: Arc<AtomicU64>,
    switch: SwitchHandle,
}

impl Sender {
    /// `gpu`: codificar con la tarjeta gráfica si se puede. `pointer_apart`: el otro PC
    /// pinta el puntero por su cuenta y no hace falta en la imagen. `say`: lo que queda en el
    /// registro del otro PC.
    pub fn start(monitor: Monitor, gpu: bool, pointer_apart: Arc<AtomicBool>, out: impl Fn(Vec<u8>, u64) + Send + Clone + 'static, say: impl Fn(&str) + Send + Clone + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(false));
        let estimate = Arc::new(AtomicU64::new(START_BITRATE));
        let max_fps = Arc::new(AtomicU64::new(60));
        let switch: SwitchHandle = Arc::new(std::sync::Mutex::new(None));
        let (s, k, e, f, w) = (stop.clone(), keyframe.clone(), estimate.clone(), max_fps.clone(), switch.clone());
        let current = Arc::new(Mutex::new(monitor));
        let note = say.clone();
        let start = move |tries: u32, beat: Arc<Beat>, stop: Arc<AtomicBool>| {
            let (current, apart, k, e, f, w, out, say) = (current.clone(), pointer_apart.clone(), k.clone(), e.clone(), f.clone(), w.clone(), out.clone(), say.clone());
            std::thread::Builder::new()
                .name("desk-video-out".into())
                .spawn(move || send_loop(&current, gpu && tries == 0, tries < 2, &apart, &stop, &beat, &k, &e, &f, &w, out, say))
                .expect("no se pudo crear el hilo de vídeo");
        };
        std::thread::Builder::new().name("desk-vigia".into()).spawn(move || watch_over(&s, STUCK, start, note)).expect("no se pudo crear el hilo que vigila el vídeo");
        Self { stop, keyframe, estimate, max_fps, switch }
    }

    /// Para cambiar de pantalla desde otro hilo: el bucle de vídeo lo recoge en el
    /// siguiente fotograma, sin parar el envío.
    pub fn switch_handle(&self) -> SwitchHandle {
        self.switch.clone()
    }

    /// Para el hilo de la red: peticiones de fotograma clave y ancho de banda.
    pub fn sink(&self) -> crate::rtc::MediaSink {
        let (keyframe, estimate, max_fps) = (self.keyframe.clone(), self.estimate.clone(), self.max_fps.clone());
        Box::new(move |e| match e {
            RtcEvent::KeyframeRequested => keyframe.store(true, Ordering::Relaxed),
            RtcEvent::Bitrate(bps) => estimate.store(bps, Ordering::Relaxed),
            RtcEvent::MaxFps(fps) => max_fps.store(fps.clamp(5, 60) as u64, Ordering::Relaxed),
            _ => {}
        })
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Sin pasar de un paso al siguiente en este tiempo, el vídeo está atascado.
const STUCK: Duration = Duration::from_secs(3);

/// Vigila el hilo de vídeo hasta que acaba la sesión. Una tarjeta o un driver colgados no
/// se pueden interrumpir: se deja ese hilo y se empieza otro sin lo que lo atascó (primero
/// sin la tarjeta para codificar, luego también sin ella para capturar).
fn watch_over(stop: &AtomicBool, limit: Duration, start: impl Fn(u32, Arc<Beat>, Arc<AtomicBool>), say: impl Fn(&str)) {
    let tell = |note: String| {
        crate::logs::log(&note);
        say(&note);
    };
    let mut tries = 0;
    let (mut beat, mut mine) = (Arc::new(Beat::new()), Arc::new(AtomicBool::new(false)));
    start(tries, beat.clone(), mine.clone());
    let mut input_since: Option<(Instant, &'static str)> = None;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep((limit / 10).min(Duration::from_millis(100)));
        if let (Some(step), true) = (beat.stuck(limit), tries < 2) {
            tries += 1;
            tell(format!("Vídeo: atascado en «{step}», se empieza de nuevo {}", if tries == 1 { "con el procesador" } else { "sin la tarjeta gráfica" }));
            mine.store(true, Ordering::Relaxed);
            (beat, mine) = (Arc::new(Beat::new()), Arc::new(AtomicBool::new(false)));
            start(tries, beat.clone(), mine.clone());
        }
        crate::health::take_notes().iter().for_each(|n| say(n));
        match (crate::health::INPUT.stuck(Duration::from_secs(1)), input_since) {
            (Some(step), None) => {
                input_since = Some((Instant::now(), step));
                tell(format!("Ratón y teclado: atascado en «{step}»"));
            }
            (None, Some((t, step))) => {
                input_since = None;
                tell(format!("Ratón y teclado: sigue, estuvo {:.1} s de más en «{step}»", t.elapsed().as_secs_f32()));
            }
            _ => {}
        }
    }
    mine.store(true, Ordering::Relaxed);
}

/// Fotogramas por segundo según la tasa disponible: con poco ancho de banda se
/// bajan primero los fps (como RustDesk) y la nitidez se mantiene. `cpu_top`: a cuántos
/// llega el procesador ([`Encoding::cpu_top`]).
fn fps_for(bps: u64, gpu: bool, cpu_top: f32) -> f32 {
    match (bps, gpu) {
        (0..1_500_000, false) => 10.0,
        (1_500_000..3_000_000, false) => 15.0,
        (3_000_000..5_000_000, false) => 24.0,
        (0..1_500_000, true) => 20.0,
        (1_500_000..3_000_000, true) => 30.0,
        (_, false) => cpu_top,
        (_, true) => 60.0,
    }
}

/// Lo que se le da a la tarjeta gráfica.
#[cfg(target_os = "linux")]
type CardFrame = Frame;
#[cfg(target_os = "macos")]
type CardFrame = crate::capture::GpuFrame;

/// Codifica lo que llega de la captura con lo que toque, y lo rehace cuando hace falta.
struct Encoding {
    cpu: Option<SoftEncoder>,
    /// Milisegundos que tarda el procesador en una imagen, suavizados.
    cpu_ms: f32,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    gpu: Option<GpuEncoder>,
    /// Fallos de la tarjeta: con 3 se deja de usar en esta sesión.
    gpu_failures: u32,
    changed: Instant,
    /// Cuándo se puede volver a rehacer el de la tarjeta si no obedece, y la espera.
    retry: (Instant, Duration),
    /// Imágenes seguidas sin fallos.
    fine: u32,
}

impl Encoding {
    fn new() -> Self {
        Self {
            cpu: None,
            cpu_ms: 0.0,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            gpu: None,
            gpu_failures: 0,
            changed: Instant::now(),
            retry: (Instant::now(), Duration::from_secs(2)),
            fine: 0,
        }
    }

    /// Imágenes por segundo a las que llega el procesador: con OpenH264, 30. Con el
    /// codificador de Windows, las que hagan falta para no ocuparle más de la mitad del tiempo.
    fn cpu_top(&self) -> f32 {
        match &self.cpu {
            Some(e) if e.fast() && self.cpu_ms > 0.0 => ((500.0 / self.cpu_ms / 5.0).floor() * 5.0).clamp(30.0, 60.0),
            _ => 30.0,
        }
    }

    fn cpu(&mut self, frame: &Frame, target: u32, fps: f32, key: bool) -> anyhow::Result<Vec<u8>> {
        // Se rehace el codificador si cambia el tamaño, o la tasa en más de un 25 %
        // (como mucho cada 2 s, para no oscilar).
        // El de Windows cambia de tasa en marcha y no hace falta.
        if let Some(e) = &mut self.cpu {
            e.retune(target, fps);
        }
        let rebuild = self.cpu.as_ref().is_none_or(|e| {
            let ratio = target as f32 / e.bitrate as f32;
            !e.fits(frame) || (self.changed.elapsed() > Duration::from_secs(2) && (!(0.8..=1.25).contains(&ratio) || e.fps != fps))
        });
        if rebuild {
            let e = SoftEncoder::new(frame.width, frame.height, target, fps)?;
            crate::logs::log(format!("Vídeo: {}x{} a {} kbps y {fps} fps, con el procesador ({})", e.size().0, e.size().1, target / 1000, e.name()));
            self.cpu = Some(e);
            self.cpu_ms = 0.0;
            self.changed = Instant::now();
        }
        let e = self.cpu.as_mut().unwrap();
        if key {
            e.force_keyframe();
        }
        let begin = Instant::now();
        let bits = e.encode(frame);
        let ms = begin.elapsed().as_secs_f32() * 1000.0;
        self.cpu_ms = if self.cpu_ms == 0.0 { ms } else { self.cpu_ms * 0.95 + ms * 0.05 };
        bits
    }

    #[cfg(windows)]
    fn gpu(&mut self, frame: &crate::capture::GpuFrame, target: u32, fps: f32, key: bool) -> anyhow::Result<Vec<Vec<u8>>> {
        const RATE: f32 = 60.0;
        self.cpu = None;
        // El codificador reparte la tasa entre 60 imágenes: si van menos, más para cada una.
        let target = (target as f32 * RATE / fps) as u32;
        let src = (frame.width, frame.height);
        // Rehacerlo cuesta un fotograma clave: cada vez más espaciado.
        let stubborn = Instant::now() > self.retry.0 && self.gpu.as_ref().is_some_and(|e| e.ignores_bitrate());
        if stubborn {
            crate::logs::log("Vídeo: la tarjeta no hace caso al cambio de tasa, se vuelve a abrir");
            self.retry = (Instant::now() + self.retry.1, (self.retry.1 * 3).min(Duration::from_secs(60)));
        }
        if stubborn || self.gpu.as_ref().is_none_or(|e| !e.fits(&frame.device, src)) {
            self.gpu = None;
            let out = crate::codec::out_size(src.0, src.1);
            let t = Instant::now();
            let e = GpuEncoder::new(&frame.device, src, out, target, RATE).inspect_err(|_| self.gpu_failures += 1)?;
            crate::logs::log(format!("Vídeo: {}x{} a {} kbps, con {} (abierto en {} ms)", out.0, out.1, target / 1000, e.name, t.elapsed().as_millis()));
            self.gpu = Some(e);
            self.changed = Instant::now();
        }
        let e = self.gpu.as_mut().unwrap();
        if key {
            e.force_keyframe();
        }
        let ratio = target as f32 / e.bitrate as f32;
        if self.changed.elapsed() > Duration::from_millis(250) && !(0.95..=1.1).contains(&ratio) {
            self.changed = Instant::now();
            e.set_bitrate(target);
        }
        let r = e.encode(&frame.texture);
        if r.is_err() {
            self.gpu = None;
            self.gpu_failures += 1;
            self.fine = 0;
        } else {
            // Un fallo suelto se perdona al rato.
            self.fine += 1;
            if self.fine > 600 {
                self.gpu_failures = 0;
            }
        }
        r
    }

    /// Con la tarjeta gráfica. Si no puede, esta misma imagen la hace el procesador; en Mac,
    /// la siguiente, que ya se captura para él.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn card_or_cpu(&mut self, frame: &CardFrame, target: u32, fps: f32, key: bool) -> anyhow::Result<Vec<u8>> {
        const RATE: u32 = 60;
        // El codificador reparte la tasa entre 60 imágenes: si van menos, más para cada una.
        let card = (target as f32 * RATE as f32 / fps) as u32;
        let r = match self.gpu.as_mut().filter(|e| e.fits(frame)) {
            Some(e) => {
                if key {
                    e.force_keyframe();
                }
                // Si cambiar de tasa le cuesta un fotograma clave, menos a menudo.
                let (wait, fine) = if e.dear { (2000, 0.8..=1.25) } else { (250, 0.95..=1.1) };
                if self.changed.elapsed() > Duration::from_millis(wait) && !fine.contains(&(card as f32 / e.bitrate as f32)) {
                    self.changed = Instant::now();
                    e.set_bitrate(card);
                }
                e.encode(frame)
            }
            None => {
                let t = Instant::now();
                self.gpu = None;
                match GpuEncoder::open(frame, card, RATE) {
                    Ok((e, bits)) => {
                        crate::logs::log(format!("Vídeo: {}x{} a {} kbps, con {} (abierto en {} ms)", e.size().0, e.size().1, card / 1000, e.name, t.elapsed().as_millis()));
                        (self.gpu, self.cpu, self.changed) = (Some(e), None, Instant::now());
                        Ok(bits)
                    }
                    Err(e) => {
                        // Ya se han probado todos.
                        self.gpu_failures = 3;
                        Err(e.context(format!("sin tarjeta tras {} ms", t.elapsed().as_millis())))
                    }
                }
            }
        };
        match r {
            Ok(bits) => {
                // Un fallo suelto se perdona al rato.
                self.fine += 1;
                if self.fine > 600 {
                    self.gpu_failures = 0;
                }
                Ok(bits)
            }
            Err(e) => {
                self.gpu = None;
                self.gpu_failures += 1;
                self.fine = 0;
                #[cfg(target_os = "macos")]
                return Err(e);
                #[cfg(target_os = "linux")]
                {
                    crate::logs::log(format!("Vídeo: esta imagen la hace el procesador: {e:#}"));
                    self.cpu(frame, target.min(MAX_BITRATE as u32), fps.min(30.0), key)
                }
            }
        }
    }
}

/// Lo que se le pide al bucle de vídeo.
#[derive(Clone, Debug, PartialEq)]
pub enum Switch {
    To(Monitor),
    /// No queda ninguna pantalla que se pueda enseñar: no se captura nada.
    Pause,
}

/// Cambio pedido y aún no aplicado por el bucle de vídeo.
pub type SwitchHandle = Arc<std::sync::Mutex<Option<Switch>>>;

/// Si esta imagen se intenta con la tarjeta. `gpu`: lo que dicen los ajustes.
fn wants_card(gpu: bool, pointer_apart: bool, failures: u32) -> bool {
    gpu && (pointer_apart || cfg!(any(target_os = "linux", target_os = "macos"))) && failures < 3
}

#[allow(clippy::too_many_arguments)]
fn send_loop(current: &Mutex<Monitor>, gpu: bool, dxgi: bool, pointer_apart: &AtomicBool, stop: &AtomicBool, beat: &Beat, keyframe: &AtomicBool, estimate: &AtomicU64, max_fps: &AtomicU64, switch: &SwitchHandle, out: impl Fn(Vec<u8>, u64), say: impl Fn(&str)) {
    beat.at("abrir la captura");
    let monitor = current.lock().unwrap().clone();
    let mut cap = Capturer::new(monitor, dxgi);
    let note = format!("Vídeo: captura con {} de {}", cap.backend_name(), cap.monitor().name);
    crate::logs::log(&note);
    say(&note);
    let start = Instant::now();
    let mut enc = Encoding::new();
    // Cuándo toca la siguiente imagen.
    let mut due = Instant::now();
    let mut frames = 0u32;
    let mut bytes = 0usize;
    let mut stats_at = Instant::now();
    let mut encode_time = Duration::ZERO;
    let mut tried = 0u32;
    let mut paused = false;
    let mut on_gpu = false;
    let mut was_apart = pointer_apart.load(Ordering::Relaxed);
    // Clave que pide este bucle (sale ya) y última enviada: las que pide el otro PC van
    // espaciadas, o en una red lenta se juntarían y la atascarían más.
    let mut force = true;
    let mut last_key = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        // Otra pantalla: se cambia solo la captura; el codificador sigue si mide igual,
        // y la primera imagen va como clave para que se vea al momento.
        let asked = switch.lock().unwrap().take();
        match asked {
            Some(Switch::To(m)) => {
                paused = false;
                // Primero se suelta la anterior: Windows solo deja una por pantalla.
                drop(cap);
                beat.at("cambiar de pantalla");
                *current.lock().unwrap() = m.clone();
                cap = Capturer::new(m, dxgi);
                crate::logs::log(format!("Vídeo: ahora se captura {}", cap.monitor().name));
                force = true;
                due = Instant::now();
            }
            Some(Switch::Pause) => {
                paused = true;
                crate::logs::log("Vídeo: en pausa, no queda ninguna pantalla compartida");
            }
            None => {}
        }
        if paused {
            beat.at("en pausa");
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        // La tarjeta no pinta el puntero: solo se usa si el otro PC lo pinta por su cuenta.
        let apart = pointer_apart.load(Ordering::Relaxed);
        // En Linux ya viene dentro, y la captura es la misma para la tarjeta y el procesador.
        let want_gpu = wants_card(gpu, apart, enc.gpu_failures);
        let other_capture = want_gpu != on_gpu && !cfg!(target_os = "linux");
        on_gpu = want_gpu;
        if other_capture || apart != was_apart {
            was_apart = apart;
            // Con una captura nueva llega la imagen entera aunque nada se mueva.
            let m = cap.monitor().clone();
            beat.at("abrir la captura");
            drop(cap);
            cap = Capturer::new(m, dxgi);
            force = true;
        }
        // Primero se espera y luego se captura: la imagen sale recién hecha.
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        beat.at("capturar");
        let key = force || keyframe.load(Ordering::Relaxed) && last_key.elapsed() > KEY_EVERY;
        #[cfg(windows)]
        if key {
            cap.hurry();
        }
        #[cfg(any(windows, target_os = "macos"))]
        let shot = cap.shot(Duration::from_millis(16), on_gpu, !apart);
        #[cfg(target_os = "linux")]
        let shot = cap.next(Duration::from_millis(16)).map(Shot::Mem);
        let Some(shot) = shot else { continue };
        let now = Instant::now();
        // Tasa objetivo: el 85 % de lo estimado, dentro de unos márgenes. Aunque se quiera la
        // tarjeta, la imagen puede llegar por memoria (sin DXGI) y la hace el procesador.
        let gpu_shot = !matches!(shot, Shot::Mem(_)) || cfg!(target_os = "linux") && on_gpu;
        let max = if gpu_shot { MAX_BITRATE_GPU } else { MAX_BITRATE };
        let target = (estimate.load(Ordering::Relaxed) * 85 / 100).clamp(MIN_BITRATE, max) as u32;
        let fps = fps_for(target as u64, gpu_shot, enc.cpu_top()).min(max_fps.load(Ordering::Relaxed) as f32);
        // Sumar sobre la hora prevista, y no sobre la de ahora, mantiene los 60 justos en
        // una pantalla de 60 Hz. Si va atrasado, no se acumula.
        let gap = Duration::from_secs_f32(1.0 / fps);
        due = (due + gap).max(now.checked_sub(gap / 2).unwrap_or(now));
        if key {
            keyframe.store(false, Ordering::Relaxed);
            (force, last_key) = (false, now);
        }
        tried += 1;
        beat.at(if gpu_shot { "codificar con la tarjeta" } else { "codificar con el procesador" });
        let encoded = match shot {
            #[cfg(target_os = "linux")]
            Shot::Mem(f) if on_gpu => enc.card_or_cpu(f, target, fps, key).map(|b| vec![b]),
            Shot::Mem(f) => enc.cpu(f, target, fps, key).map(|b| vec![b]),
            #[cfg(windows)]
            Shot::Gpu(f) => enc.gpu(f, target, fps, key),
            #[cfg(target_os = "macos")]
            Shot::Gpu(f) => enc.card_or_cpu(f, target, fps, key).map(|b| vec![b]),
        };
        encode_time += now.elapsed();
        // Mientras estaba atascado se empezó otro: este ya no manda nada.
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match encoded {
            Ok(images) => {
                let t90 = start.elapsed().as_micros() as u64 * 9 / 100;
                for (i, bits) in images.into_iter().filter(|b| !b.is_empty()).enumerate() {
                    frames += 1;
                    bytes += bits.len();
                    out(bits, t90 + i as u64);
                }
            }
            Err(err) => {
                crate::logs::log(format!("Vídeo: {err:#}"));
                force = true;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if stats_at.elapsed() > Duration::from_secs(10) {
            let secs = stats_at.elapsed().as_secs_f32();
            let per = encode_time.as_secs_f32() * 1000.0 / tried.max(1) as f32;
            // En Linux la tarjeta puede haber fallado y seguir el procesador.
            #[cfg(target_os = "linux")]
            let by_card = gpu_shot && enc.gpu.is_some();
            #[cfg(not(target_os = "linux"))]
            let by_card = gpu_shot;
            let note = format!("Vídeo enviado: {:.0} fps, {} kbps de {} posibles, {per:.1} ms por imagen al codificar ({})", frames as f32 / secs, (bytes as f32 * 8.0 / secs / 1000.0) as u32, target / 1000, if by_card { "tarjeta" } else { "procesador" });
            crate::logs::log(&note);
            say(&note);
            frames = 0;
            bytes = 0;
            tried = 0;
            encode_time = Duration::ZERO;
            stats_at = Instant::now();
        }
    }
}

/// Última imagen decodificada, con un número que sube en cada una.
#[derive(Default)]
pub struct Shown {
    pub seq: u64,
    pub frame: Option<Rgba>,
}

pub struct Viewer {
    tx: MpscSender<Vec<u8>>,
    pub shown: Arc<Mutex<Shown>>,
}

impl Viewer {
    /// `gpu`: descomprimir con la tarjeta gráfica si se puede. `ask_keyframe` pide un
    /// fotograma clave al otro PC, `max_fps` le dice cuántas imágenes por segundo se
    /// pueden descomprimir, y `wake` avisa de que hay imagen nueva.
    pub fn start(gpu: bool, ask_keyframe: impl Fn() + Send + 'static, max_fps: impl Fn(u32) + Send + 'static, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let shown = Arc::new(Mutex::new(Shown::default()));
        let s = shown.clone();
        std::thread::Builder::new()
            .name("desk-video-in".into())
            .spawn(move || decode_loop(gpu, rx, &s, ask_keyframe, max_fps, wake))
            .expect("no se pudo crear el hilo de vídeo");
        Self { tx, shown }
    }

    /// Para el hilo de la red: el vídeo va directo a descomprimirse.
    pub fn sink(&self) -> crate::rtc::MediaSink {
        let tx = self.tx.clone();
        Box::new(move |e| {
            if let RtcEvent::Video(data) = e {
                let _ = tx.send(data);
            }
        })
    }
}

fn decode_loop(gpu: bool, rx: Receiver<Vec<u8>>, shown: &Mutex<Shown>, ask_keyframe: impl Fn(), max_fps: impl Fn(u32), wake: impl Fn()) {
    let mut dec = match Decoder::new(gpu) {
        Ok(d) => d,
        Err(e) => {
            crate::logs::log(format!("Vídeo: sin decodificador: {e:#}"));
            return;
        }
    };
    let mut spare = Rgba { width: 0, height: 0, pixels: Vec::new() };
    let mut last_request = Instant::now();
    let mut last_picture = Instant::now();
    let (mut frames, mut bytes, mut decode_time, mut stats_at) = (0u32, 0usize, Duration::ZERO, Instant::now());
    let mut waiting: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let mut last_shown = Instant::now();
    let mut size = (0, 0);
    // Tras vaciar la cola no vale nada hasta el siguiente fotograma clave.
    let mut skip_to_key = false;
    // Lo que se tarda en descomprimir una que se enseña, y lo último que se le dijo al otro PC.
    let (mut pace, mut told, mut told_at) = (0.0f32, 60u32, Instant::now());
    loop {
        if waiting.is_empty() {
            match rx.recv() {
                Ok(d) => waiting.push_back(d),
                Err(_) => return,
            }
        }
        waiting.extend(rx.try_iter());
        if waiting.len() > MAX_WAITING {
            crate::logs::log("Vídeo: este PC no da abasto, se salta a la imagen más nueva");
            waiting.clear();
            skip_to_key = true;
            ask_keyframe();
            last_request = Instant::now();
            continue;
        }
        let data = waiting.pop_front().unwrap();
        bytes += data.len();
        if skip_to_key {
            if !crate::rtc::has_idr(&data) {
                if last_request.elapsed() > Duration::from_millis(500) {
                    ask_keyframe();
                    last_request = Instant::now();
                }
                continue;
            }
            skip_to_key = false;
        }
        let t0 = Instant::now();
        // Si ya ha llegado otra más nueva, esta no se enseña: así nunca se va por detrás. Pero
        // si siempre hay otra esperando, alguna hay que enseñar.
        let show = waiting.is_empty() || last_shown.elapsed() > Duration::from_millis(100);
        let result = dec.decode(&data, show.then_some(&mut spare));
        decode_time += t0.elapsed();
        if stats_at.elapsed() > Duration::from_secs(10) {
            let secs = stats_at.elapsed().as_secs_f32();
            let per = decode_time.as_secs_f32() * 1000.0 / frames.max(1) as f32;
            crate::logs::log(format!("Vídeo recibido: {:.0} fps, {} kbps, {per:.1} ms por imagen al decodificar", frames as f32 / secs, (bytes as f32 * 8.0 / secs / 1000.0) as u32));
            (frames, bytes, decode_time, stats_at) = (0, 0, Duration::ZERO, Instant::now());
        }
        if matches!(result, Ok(true)) {
            frames += 1;
            last_picture = Instant::now();
            if show {
                last_shown = last_picture;
                if size != (spare.width, spare.height) {
                    size = (spare.width, spare.height);
                    crate::logs::log(format!("Vídeo: llega a {}x{}", size.0, size.1));
                }
                let ms = (last_picture - t0).as_secs_f32() * 1000.0;
                pace = if pace == 0.0 { ms } else { pace * 0.95 + ms * 0.05 };
                let can = ((900.0 / pace.max(1.0)) as u32).clamp(10, 60);
                // Se repite mientras vaya justo, porque ese canal puede perder mensajes.
                let differs = can.abs_diff(told) > told / 8 || (can == 60) != (told == 60);
                if told_at.elapsed() > Duration::from_secs(1) && (differs || told < 60 && told_at.elapsed() > Duration::from_secs(3)) {
                    (told, told_at) = (can, Instant::now());
                    max_fps(can);
                }
                // Se cambia la imagen hecha por la que tenía la interfaz: así no se
                // reserva memoria en cada fotograma.
                let mut s = shown.lock().unwrap();
                s.seq += 1;
                let old = s.frame.replace(std::mem::replace(&mut spare, Rgba { width: 0, height: 0, pixels: Vec::new() }));
                drop(s);
                if let Some(old) = old {
                    spare = old;
                }
                wake();
            }
        } else if (result.is_err() || last_picture.elapsed() > Duration::from_millis(500)) && last_request.elapsed() > Duration::from_millis(300) {
            // Se congela la última buena y se pide un fotograma clave.
            ask_keyframe();
            last_request = Instant::now();
        }
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    /// Una tarjeta colgada no deja la imagen parada para siempre, y se cuenta por qué.
    /// La tarjeta que Windows simula con el procesador cuando no hay otra (o no tiene
    /// controlador): captura, pero no codifica. Hay que acabar en el procesador.
    #[cfg(windows)]
    #[test]
    fn sin_tarjeta_que_codifique_sigue_el_procesador() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice};
        let mut device = None;
        unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None).unwrap() };
        let device = device.unwrap();
        let shot = crate::capture::GpuFrame { width: 1920, height: 1080, texture: crate::gpu_encode::tests::texture(&device), device };
        let mut enc = Encoding::new();
        for n in 1..=3 {
            assert!(enc.gpu(&shot, 8_000_000, 60.0, true).is_err());
            assert_eq!(enc.gpu_failures, n);
        }
        // `send_loop` deja la tarjeta a los tres fallos.
        assert!(crate::rtc::has_idr(&enc.cpu(&latency::scene(0), 8_000_000, 30.0, true).unwrap()));
    }

    #[test]
    fn apagada_no_se_usa_la_tarjeta() {
        for (apart, failures) in [(false, 0), (true, 0), (true, 3)] {
            assert!(!wants_card(false, apart, failures));
        }
        assert!(wants_card(true, true, 0) && !wants_card(true, true, 3));
        assert_eq!(wants_card(true, false, 0), cfg!(any(target_os = "linux", target_os = "macos")));
    }

    #[test]
    fn un_video_atascado_se_empieza_de_nuevo() {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (say, notes) = channel();
        let s = stop.clone();
        let t = std::thread::spawn(move || {
            let start = move |tries: u32, beat: Arc<Beat>, mine: Arc<AtomicBool>| {
                tx.send((tries, mine.clone())).unwrap();
                std::thread::spawn(move || {
                    beat.at("codificar con la tarjeta");
                    while !mine.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                        // Solo el primero se cuelga.
                        if tries > 0 {
                            beat.at("capturar");
                        }
                    }
                });
            };
            watch_over(&s, Duration::from_millis(300), start, move |n| drop(say.send(n.to_string())));
        });
        let (first, old) = rx.recv().unwrap();
        let (second, new) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((first, second), (0, 1));
        assert!(old.load(Ordering::Relaxed) && notes.recv().unwrap().contains("codificar con la tarjeta"));
        assert!(rx.recv_timeout(Duration::from_millis(900)).is_err(), "el segundo iba bien");
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
        assert!(new.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
pub mod latency {
    use super::*;
    use crate::codec::Encoder;
    use crate::identity::Identity;
    use crate::rtc::{Peers, PendingCall, RtcSession, answer};

    /// Una ventana con texto que se desplaza sobre un fondo quieto, a 1920x1080.
    pub fn scene(i: usize) -> Frame {
        let (w, h) = (1920usize, 1080usize);
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let window = (300..1600).contains(&x) && (100..1000).contains(&y);
                let c = if window {
                    // Letras de 5x7 a doble tamaño, siempre las mismas en cada sitio del texto.
                    let ty = y + i * 8;
                    let (cx, line) = (x / 12, ty / 20);
                    let (gx, gy) = ((x % 12) / 2, (ty % 20) / 2);
                    let glyph = (cx * 7919 + line * 104729) % 26;
                    let ink = glyph > 4 && gx < 5 && gy < 7 && (0x5A3C_96E1_D2B7usize >> ((gx * 7 + gy * 3 + glyph * 5) % 47)) & 1 == 1;
                    if ink { [40, 40, 40] } else { [250, 250, 250] }
                } else {
                    [(x / 16) as u8, (y / 8) as u8, 90]
                };
                bgra[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        Frame { width: w, height: h, bgra }
    }

    fn pair() -> (RtcSession, RtcSession) {
        let (helper, helped) = (Identity::ephemeral("111111111"), Identity::ephemeral("222222222"));
        let (call, offer) = PendingCall::offer(Peers { identity: &helper, my_name: "A", remote_code: &helped.code }, false).unwrap();
        let (b, ans) = answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &offer, &helper.pubkey_b64(), false, || {}).unwrap();
        let a = call.complete(&ans, &helped.pubkey_b64(), || {}).unwrap();
        for s in [&a, &b] {
            while s.events.recv_timeout(Duration::from_secs(10)).unwrap() != RtcEvent::Connected {}
        }
        (a, b)
    }

    fn stats(name: &str, v: &mut [f64]) {
        if v.is_empty() {
            return println!("{name}: sin datos");
        }
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
        println!("{name:<34} normal {:>5.1} ms   malo (95 %) {:>5.1} ms   peor {:>5.1} ms", at(0.5), at(0.95), at(1.0));
    }

    /// Cuánto tarda cada tramo, con dos sesiones de verdad en este PC:
    /// `CARGO_PROFILE_DEV_OPT_LEVEL=3 cargo test --bin ReflexDesk mide_el_retardo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn mide_el_retardo() {
        println!("--- Procesador");
        measure(false, || {
            let mut enc = Encoder::new(1920, 1080, 13_600_000, 60.0).unwrap();
            Box::new(move |f, _| enc.encode(f).unwrap())
        });
        println!("--- Procesador, con lo mejor que haya");
        measure(false, || {
            let mut enc = SoftEncoder::new(1920, 1080, 13_600_000, 60.0).unwrap();
            Box::new(move |f, target| {
                enc.retune(target, 60.0);
                enc.encode(f).unwrap()
            })
        });
        #[cfg(windows)]
        for (card, device) in crate::gpu_encode::tests::cards() {
            println!("--- {card}");
            measure(true, move || crate::gpu_encode::tests::from_memory(device));
        }
    }

    /// Codifica una imagen con la tasa que toque.
    pub type Encode = Box<dyn FnMut(&Frame, u32) -> Vec<u8>>;

    fn measure(gpu: bool, make: impl FnOnce() -> Encode + Send + 'static) {
        let (a, b) = pair();
        let scenes: Vec<Frame> = (0..60).map(scene).collect();
        let sink = b.video_sink();
        let estimate = Arc::new(AtomicU64::new(START_BITRATE));
        let e = estimate.clone();
        b.set_media(Box::new(move |ev| {
            if let RtcEvent::Bitrate(bps) = ev {
                e.store(bps, Ordering::Relaxed);
            }
        }));
        let (tx, rx) = channel::<(Instant, Instant)>();
        // La llegada se apunta en el hilo de la red, sin contar lo que tarde el decodificador.
        let (vtx, video) = channel::<(Instant, Vec<u8>)>();
        a.set_media(Box::new(move |ev| {
            if let RtcEvent::Video(data) = ev {
                let _ = vtx.send((Instant::now(), data));
            }
        }));
        let mut dec = Decoder::new(gpu).unwrap();
        let begin = Instant::now();
        let sender = std::thread::spawn(move || {
            let mut enc = make();
            let mut spent = Vec::new();
            for i in 0..240 {
                let due = begin + Duration::from_secs_f64(i as f64 / 60.0);
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                let t0 = Instant::now();
                let bits = enc(&scenes[i % scenes.len()], (estimate.load(Ordering::Relaxed) * 85 / 100) as u32);
                let t1 = Instant::now();
                spent.push((t1 - t0).as_secs_f64() * 1000.0);
                if i % 24 == 0 {
                    println!("imagen {i}: {} KB, caben {} kbps", bits.len() / 1000, estimate.load(Ordering::Relaxed) / 1000);
                }
                if !bits.is_empty() {
                    let _ = tx.send((t0, t1));
                    sink(bits, begin.elapsed().as_micros() as u64 * 9 / 100);
                }
            }
            (spent, b)
        });
        let mut out = Rgba { width: 0, height: 0, pixels: Vec::new() };
        let mut waiting = std::collections::VecDeque::new();
        let mut skipped = 0;
        let (mut net, mut decode, mut before, mut now) = (vec![], vec![], vec![], vec![]);
        // Cuándo se pinta: en el siguiente refresco de una pantalla de 60 Hz.
        let tick = |t: Instant| begin + Duration::from_secs_f64(((t - begin).as_secs_f64() * 60.0).ceil() / 60.0);
        loop {
            // Como `decode_loop`: si hay otra más nueva esperando, esta no se enseña.
            if waiting.is_empty() {
                match video.recv_timeout(Duration::from_secs(2)) {
                    Ok(v) => waiting.push_back(v),
                    Err(_) => break,
                }
            }
            waiting.extend(video.try_iter());
            let (arrived, data) = waiting.pop_front().unwrap();
            let Ok((t0, sent)) = rx.try_recv() else { continue };
            let show = waiting.is_empty();
            let started = Instant::now();
            let _ = dec.decode(&data, show.then_some(&mut out));
            let done = Instant::now();
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            net.push(ms(arrived - sent));
            decode.push(ms(done - started));
            if !show {
                skipped += 1;
                continue;
            }
            // Antes, el vídeo esperaba a que la ventana se pintara para llegar al decodificador.
            before.push(ms(tick(tick(arrived) + (done - arrived)) - t0));
            now.push(ms(tick(done) - t0));
        }
        let (mut enc, _b) = sender.join().unwrap();
        println!("{} de 240 imágenes recibidas, {skipped} saltadas", net.len());
        stats("Codificar", &mut enc);
        stats("Red (en este mismo PC)", &mut net);
        stats("Decodificar", &mut decode);
        stats("Hasta verse, por la interfaz", &mut before);
        stats("Hasta verse, directo", &mut now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Encoder;

    #[test]
    fn si_llegan_mas_de_las_que_se_pueden_descomprimir_no_se_congela() {
        let mut enc = Encoder::new(1920, 1080, 4_000_000, 60.0).unwrap();
        let scenes: Vec<Frame> = (0..4).map(latency::scene).collect();
        let mut all = Vec::new();
        for f in &scenes {
            all.push(enc.encode(f).unwrap());
        }
        let keys = Arc::new(AtomicU64::new(0));
        let k = keys.clone();
        let v = Viewer::start(false, move || { let _ = k.fetch_add(1, Ordering::Relaxed); }, |_| {}, || {});
        let mut sink = v.sink();
        // De golpe, muchas más de las que caben en la cola; luego, el fotograma clave pedido.
        for _ in 0..200 {
            sink(RtcEvent::Video(all[1].clone()));
        }
        let until = Instant::now() + Duration::from_secs(5);
        while keys.load(Ordering::Relaxed) == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(keys.load(Ordering::Relaxed) > 0);
        std::thread::sleep(Duration::from_millis(100));
        sink(RtcEvent::Video(all[0].clone()));
        while v.shown.lock().unwrap().seq == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(v.shown.lock().unwrap().seq > 0);
    }
}
