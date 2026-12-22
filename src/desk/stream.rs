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

use crate::capture::{Capturer, Monitor};
use crate::codec::{Decoder, Encoder, Rgba};

/// Tasa con la que se empieza, antes de que llegue la primera estimación.
const START_BITRATE: u64 = 5_000_000;
const MIN_BITRATE: u64 = 400_000;
const MAX_BITRATE: u64 = 16_000_000;

pub struct Sender {
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    estimate: Arc<AtomicU64>,
    switch: SwitchHandle,
}

impl Sender {
    pub fn start(monitor: Monitor, prefer_dxgi: bool, out: impl Fn(Vec<u8>, u64) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(false));
        let estimate = Arc::new(AtomicU64::new(START_BITRATE));
        let switch: SwitchHandle = Arc::new(std::sync::Mutex::new(None));
        let (s, k, e, w) = (stop.clone(), keyframe.clone(), estimate.clone(), switch.clone());
        std::thread::Builder::new()
            .name("desk-video-out".into())
            .spawn(move || send_loop(monitor, prefer_dxgi, &s, &k, &e, &w, out))
            .expect("no se pudo crear el hilo de vídeo");
        Self { stop, keyframe, estimate, switch }
    }

    /// Para cambiar de pantalla desde otro hilo: el bucle de vídeo lo recoge en el
    /// siguiente fotograma, sin parar el envío.
    pub fn switch_handle(&self) -> SwitchHandle {
        self.switch.clone()
    }

    pub fn request_keyframe(&self) {
        self.keyframe.store(true, Ordering::Relaxed);
    }

    pub fn set_estimate(&self, bps: u64) {
        self.estimate.store(bps, Ordering::Relaxed);
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Fotogramas por segundo según la tasa disponible: con poco ancho de banda se
/// bajan primero los fps (como RustDesk) y la nitidez se mantiene.
fn fps_for(bps: u64) -> f32 {
    match bps {
        0..1_500_000 => 10.0,
        1_500_000..3_000_000 => 15.0,
        3_000_000..5_000_000 => 24.0,
        _ => 30.0,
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

fn send_loop(monitor: Monitor, prefer_dxgi: bool, stop: &AtomicBool, keyframe: &AtomicBool, estimate: &AtomicU64, switch: &SwitchHandle, out: impl Fn(Vec<u8>, u64)) {
    let mut cap = Capturer::new(monitor, prefer_dxgi);
    crate::logs::log(format!("Vídeo: captura con {} de {}", cap.backend_name(), cap.monitor().name));
    let start = Instant::now();
    let mut enc: Option<Encoder> = None;
    let mut last_frame = Instant::now() - Duration::from_secs(1);
    let mut last_reconfig = Instant::now();
    let mut frames = 0u32;
    let mut bytes = 0usize;
    let mut stats_at = Instant::now();
    let mut encode_time = Duration::ZERO;
    let mut tried = 0u32;
    let mut paused = false;
    while !stop.load(Ordering::Relaxed) {
        // Otra pantalla: se cambia solo la captura; el codificador sigue si mide igual,
        // y la primera imagen va como clave para que se vea al momento.
        let asked = switch.lock().unwrap().take();
        match asked {
            Some(Switch::To(m)) => {
                paused = false;
                cap = Capturer::new(m, prefer_dxgi);
                crate::logs::log(format!("Vídeo: ahora se captura {}", cap.monitor().name));
                keyframe.store(true, Ordering::Relaxed);
                last_frame = Instant::now() - Duration::from_secs(1);
            }
            Some(Switch::Pause) => {
                paused = true;
                crate::logs::log("Vídeo: en pausa, no queda ninguna pantalla compartida");
            }
            None => {}
        }
        if paused {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let Some(frame) = cap.next(Duration::from_millis(16)) else { continue };
        // Tasa objetivo: el 85 % de lo estimado, dentro de unos márgenes.
        let target = (estimate.load(Ordering::Relaxed) * 85 / 100).clamp(MIN_BITRATE, MAX_BITRATE) as u32;
        let fps = fps_for(target as u64);
        let gap = Duration::from_secs_f32(1.0 / fps);
        if last_frame.elapsed() < gap {
            std::thread::sleep(gap - last_frame.elapsed());
        }
        // Se rehace el codificador si cambia el tamaño, o la tasa en más de un 25 %
        // (como mucho cada 2 s, para no oscilar).
        let rebuild = match &enc {
            None => true,
            Some(e) => {
                !e.fits(frame)
                    || (last_reconfig.elapsed() > Duration::from_secs(2)
                        && ((target as f32 / e.bitrate as f32) > 1.25 || (target as f32 / e.bitrate as f32) < 0.8 || e.fps != fps))
            }
        };
        if rebuild {
            match Encoder::new(frame.width, frame.height, target, fps) {
                Ok(e) => {
                    crate::logs::log(format!("Vídeo: {}x{} a {} kbps y {fps} fps", e.size().0, e.size().1, target / 1000));
                    enc = Some(e);
                    last_reconfig = Instant::now();
                }
                Err(e) => {
                    crate::logs::log(format!("Vídeo: no se pudo crear el codificador: {e:#}"));
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let e = enc.as_mut().unwrap();
        if keyframe.swap(false, Ordering::Relaxed) {
            e.force_keyframe();
        }
        tried += 1;
        let t0 = Instant::now();
        let encoded = e.encode(frame);
        encode_time += t0.elapsed();
        match encoded {
            Ok(bits) if !bits.is_empty() => {
                frames += 1;
                bytes += bits.len();
                let t90 = start.elapsed().as_micros() as u64 * 9 / 100;
                out(bits, t90);
            }
            Ok(_) => {}
            Err(err) => crate::logs::log(format!("Vídeo: {err:#}")),
        }
        last_frame = Instant::now();
        if stats_at.elapsed() > Duration::from_secs(10) {
            let secs = stats_at.elapsed().as_secs_f32();
            let per = encode_time.as_secs_f32() * 1000.0 / tried.max(1) as f32;
            crate::logs::log(format!("Vídeo enviado: {:.0} fps, {} kbps, {per:.0} ms por imagen al codificar", frames as f32 / secs, (bytes as f32 * 8.0 / secs / 1000.0) as u32));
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
    need_keyframe: Arc<AtomicBool>,
}

impl Viewer {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let shown = Arc::new(Mutex::new(Shown::default()));
        let need_keyframe = Arc::new(AtomicBool::new(false));
        let (s, k) = (shown.clone(), need_keyframe.clone());
        std::thread::Builder::new()
            .name("desk-video-in".into())
            .spawn(move || decode_loop(rx, &s, &k, wake))
            .expect("no se pudo crear el hilo de vídeo");
        Self { tx, shown, need_keyframe }
    }

    pub fn push(&self, data: Vec<u8>) {
        let _ = self.tx.send(data);
    }

    /// Si el decodificador se ha quedado sin referencia y hay que pedir un clave.
    pub fn take_keyframe_request(&self) -> bool {
        self.need_keyframe.swap(false, Ordering::Relaxed)
    }
}

fn decode_loop(rx: Receiver<Vec<u8>>, shown: &Mutex<Shown>, need_keyframe: &AtomicBool, wake: impl Fn()) {
    let mut dec = match Decoder::new() {
        Ok(d) => d,
        Err(e) => {
            crate::logs::log(format!("Vídeo: sin decodificador: {e:#}"));
            return;
        }
    };
    let mut spare = Rgba { width: 0, height: 0, pixels: Vec::new() };
    let mut last_request = Instant::now() - Duration::from_secs(1);
    let (mut frames, mut bytes, mut decode_time, mut stats_at) = (0u32, 0usize, Duration::ZERO, Instant::now());
    while let Ok(data) = rx.recv() {
        bytes += data.len();
        let t0 = Instant::now();
        let result = dec.decode(&data, &mut spare);
        decode_time += t0.elapsed();
        if stats_at.elapsed() > Duration::from_secs(10) {
            let secs = stats_at.elapsed().as_secs_f32();
            let per = decode_time.as_secs_f32() * 1000.0 / frames.max(1) as f32;
            crate::logs::log(format!("Vídeo recibido: {:.0} fps, {} kbps, {per:.0} ms por imagen al decodificar", frames as f32 / secs, (bytes as f32 * 8.0 / secs / 1000.0) as u32));
            (frames, bytes, decode_time, stats_at) = (0, 0, Duration::ZERO, Instant::now());
        }
        match result {
            Ok(true) => {
                frames += 1;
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
            Ok(false) => {}
            Err(_) => {
                // Se congela la última buena y se pide un clave (como mucho dos por segundo).
                if last_request.elapsed() > Duration::from_millis(500) {
                    need_keyframe.store(true, Ordering::Relaxed);
                    last_request = Instant::now();
                    wake();
                }
            }
        }
    }
}
