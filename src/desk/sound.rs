//! Sonido del PC controlado: se captura lo que suena (WASAPI en modo loopback del
//! dispositivo de salida por defecto), se comprime en Opus en bloques de 20 ms y se
//! reproduce en el PC que controla con un búfer de jitter pequeño.
//!
//! Va pensado para un canal de datos WebRTC no fiable y sin orden: cada mensaje es un
//! bloque suelto con su número de secuencia (ver [`encode_packet`]). Si se pierde uno, el
//! decodificador de Opus rellena el hueco; si llega tarde, se descarta.
//!
//! Ancho de banda: Opus estéreo a 96 kbit/s, unos 240 bytes cada 20 ms (12 kB/s). En PCM
//! sin comprimir serían 1536 kbit/s, demasiado para ir junto al vídeo.
//!
//! El códec es `unsafe-libopus`: la libopus 1.3.1 de siempre traducida a Rust, para no
//! necesitar CMake ni compilador de C. Se usa a través de los envoltorios de abajo.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
use anyhow::anyhow;
use anyhow::{Context as _, Result, bail};
#[cfg(not(target_os = "linux"))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::logs::log;

/// Frecuencia de trabajo de todo el módulo (la única que Opus acepta a plena banda).
pub const SAMPLE_RATE: u32 = 48_000;
/// Siempre estéreo por la red.
pub const CHANNELS: usize = 2;
/// Muestras por canal de un bloque de 20 ms.
pub const FRAME_SAMPLES: usize = SAMPLE_RATE as usize / 50;
/// Bits por segundo del Opus: música y voz del PC se oyen bien y ocupa poco.
const BITRATE: i32 = 96_000;
/// Tamaño máximo de un bloque Opus (lo que recomienda libopus).
const MAX_OPUS_BYTES: usize = 4000;

/// Versión del formato de mensaje: primer byte de cada paquete.
const PACKET_VERSION: u8 = 1;
/// Cabecera: versión (1 byte) y número de secuencia (u16 big endian).
const HEADER_LEN: usize = 3;

/// Búfer de jitter que se acumula antes de empezar a sonar.
const JITTER_TARGET: Duration = Duration::from_millis(60);
/// Si se juntan más de esto (la red se atascó y luego llegó todo de golpe), se tira lo
/// viejo y se vuelve a [`JITTER_TARGET`] para no ir con retraso respecto a la imagen.
const JITTER_MAX: Duration = Duration::from_millis(140);
/// Huecos de hasta tantos bloques se rellenan con el ocultamiento de pérdidas de Opus;
/// más grandes se tratan como un corte (el emisor se pausó) y se empieza de cero.
const MAX_CONCEALED: u16 = 5;

/// Espera entre intentos de abrir el dispositivo de audio cuando no hay o ha fallado.
const RETRY: Duration = Duration::from_secs(2);

// -------------------------------------------------------------------------------------
// Formato de mensaje
// -------------------------------------------------------------------------------------

/// Empaqueta un bloque codificado para mandarlo por el canal de datos.
pub fn encode_packet(seq: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.push(PACKET_VERSION);
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// Desempaqueta un mensaje del canal: número de secuencia y bloque codificado. `None` si
/// es de otra versión o viene cortado.
pub fn decode_packet(packet: &[u8]) -> Option<(u16, &[u8])> {
    if packet.len() <= HEADER_LEN || packet[0] != PACKET_VERSION {
        return None;
    }
    Some((u16::from_be_bytes([packet[1], packet[2]]), &packet[HEADER_LEN..]))
}

/// Qué hacer con un bloque según su número de secuencia y el que se esperaba.
#[derive(Debug, PartialEq, Eq)]
enum Arrival {
    /// El siguiente que tocaba (o el primero).
    InOrder,
    /// Se han perdido tantos bloques antes de este: se rellenan y luego se decodifica.
    AfterLoss(u16),
    /// Llega tarde o repetido: se descarta.
    Late,
    /// Salto grande: el emisor se cortó o reinició; se empieza de cero.
    Restart,
}

fn classify(expected: Option<u16>, seq: u16) -> Arrival {
    let Some(expected) = expected else { return Arrival::InOrder };
    let diff = seq.wrapping_sub(expected) as i16;
    match diff {
        0 => Arrival::InOrder,
        d if d < 0 && d > -(i16::MAX / 2) => Arrival::Late,
        d if d > 0 && d as u16 <= MAX_CONCEALED => Arrival::AfterLoss(d as u16),
        _ => Arrival::Restart,
    }
}

// -------------------------------------------------------------------------------------
// Opus
// -------------------------------------------------------------------------------------

struct OpusEncoder(*mut unsafe_libopus::OpusEncoder);

// El codificador solo se usa desde un hilo a la vez; se mueve al hilo de captura.
unsafe impl Send for OpusEncoder {}

impl OpusEncoder {
    fn new() -> Result<Self> {
        let mut err = 0;
        let st = unsafe {
            unsafe_libopus::opus_encoder_create(SAMPLE_RATE as i32, CHANNELS as i32, unsafe_libopus::OPUS_APPLICATION_AUDIO, &mut err)
        };
        if st.is_null() || err != unsafe_libopus::OPUS_OK {
            bail!("no se pudo crear el codificador Opus ({err})");
        }
        unsafe {
            unsafe_libopus::opus_encoder_ctl!(st, unsafe_libopus::OPUS_SET_BITRATE_REQUEST, BITRATE);
            unsafe_libopus::opus_encoder_ctl!(st, unsafe_libopus::OPUS_SET_SIGNAL_REQUEST, unsafe_libopus::OPUS_SIGNAL_MUSIC);
        }
        Ok(Self(st))
    }

    /// Codifica un bloque de 20 ms estéreo intercalado ([`FRAME_SAMPLES`] × 2 muestras).
    fn encode(&mut self, pcm: &[f32]) -> Result<Vec<u8>> {
        assert_eq!(pcm.len(), FRAME_SAMPLES * CHANNELS);
        let mut out = vec![0u8; MAX_OPUS_BYTES];
        let n = unsafe { unsafe_libopus::opus_encode_float(self.0, pcm.as_ptr(), FRAME_SAMPLES as i32, out.as_mut_ptr(), out.len() as i32) };
        if n < 0 {
            bail!("error al codificar Opus ({n})");
        }
        out.truncate(n as usize);
        Ok(out)
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        unsafe { unsafe_libopus::opus_encoder_destroy(self.0) }
    }
}

struct OpusDecoder(*mut unsafe_libopus::OpusDecoder);

unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
    fn new() -> Result<Self> {
        let mut err = 0;
        let st = unsafe { unsafe_libopus::opus_decoder_create(SAMPLE_RATE as i32, CHANNELS as i32, &mut err) };
        if st.is_null() || err != unsafe_libopus::OPUS_OK {
            bail!("no se pudo crear el decodificador Opus ({err})");
        }
        Ok(Self(st))
    }

    /// Decodifica un bloque a estéreo intercalado. Con `None` inventa un bloque de 20 ms
    /// para tapar uno perdido (ocultamiento de pérdidas).
    fn decode(&mut self, data: Option<&[u8]>) -> Result<Vec<f32>> {
        // Un paquete Opus dura como mucho 120 ms.
        let max = SAMPLE_RATE as usize / 1000 * 120;
        let mut pcm = vec![0f32; max * CHANNELS];
        let (ptr, len, frames) = match data {
            Some(d) => (d.as_ptr(), d.len() as i32, max as i32),
            None => (std::ptr::null(), 0, FRAME_SAMPLES as i32),
        };
        let n = unsafe { unsafe_libopus::opus_decode_float(self.0, ptr, len, pcm.as_mut_ptr(), frames, 0) };
        if n < 0 {
            bail!("error al decodificar Opus ({n})");
        }
        pcm.truncate(n as usize * CHANNELS);
        Ok(pcm)
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        unsafe { unsafe_libopus::opus_decoder_destroy(self.0) }
    }
}

// -------------------------------------------------------------------------------------
// Remuestreo
// -------------------------------------------------------------------------------------

/// Remuestreo lineal de estéreo (como el de Reflex móvil): suficiente para pasar de
/// 44,1 kHz a 48 kHz o al revés sin que se note, y no añade retraso.
struct Resampler {
    step: f64,
    same: bool,
    /// Posición fraccionaria entre la muestra anterior y la actual.
    t: f64,
    prev: (f32, f32),
}

impl Resampler {
    fn new(in_rate: f64, out_rate: f64) -> Self {
        Self { step: in_rate / out_rate, same: (in_rate - out_rate).abs() < 1.0, t: 0.0, prev: (0.0, 0.0) }
    }

    fn push(&mut self, l: f32, r: f32, out: &mut impl FnMut(f32, f32)) {
        if self.same {
            out(l, r);
        } else {
            while self.t <= 1.0 {
                let t = self.t as f32;
                out(self.prev.0 + (l - self.prev.0) * t, self.prev.1 + (r - self.prev.1) * t);
                self.t += self.step;
            }
            self.t -= 1.0;
        }
        self.prev = (l, r);
    }
}

/// Toma el par izquierdo/derecho de una trama de `channels` canales (mono se duplica).
fn stereo_of(frame: &[f32]) -> (f32, f32) {
    match frame {
        [m] => (*m, *m),
        [l, r, ..] => (*l, *r),
        [] => (0.0, 0.0),
    }
}

/// Escribe un par estéreo en una trama de salida de `channels` canales.
fn emit(out: &mut Vec<f32>, channels: usize, l: f32, r: f32) {
    match channels {
        1 => out.push((l + r) * 0.5),
        n => {
            out.push(l);
            out.push(r);
            out.extend(std::iter::repeat_n(0.0, n.saturating_sub(2)));
        }
    }
}

// -------------------------------------------------------------------------------------
// Captura (PC controlado)
// -------------------------------------------------------------------------------------

/// Captura lo que suena en el PC y entrega paquetes listos para el canal de datos
/// (ya pasados por [`encode_packet`]), uno cada 20 ms mientras haya sonido. Cuando no
/// suena nada Windows no entrega audio y tampoco se manda nada.
///
/// Sigue al dispositivo de salida por defecto: si cambia o desaparece, vuelve a abrirlo
/// sola. Se para al soltarla.
pub struct LoopbackCapture {
    shared: Arc<CaptureShared>,
    thread: Option<JoinHandle<()>>,
}

struct CaptureShared {
    enabled: AtomicBool,
    stop: AtomicBool,
}

impl LoopbackCapture {
    /// Arranca la captura en su propio hilo. `on_packet` se llama desde ese hilo.
    pub fn start(on_packet: impl Fn(Vec<u8>) + Send + 'static) -> Result<Self> {
        let encoder = OpusEncoder::new()?;
        let shared = Arc::new(CaptureShared { enabled: AtomicBool::new(true), stop: AtomicBool::new(false) });
        let s = shared.clone();
        let thread = thread::Builder::new()
            .name("desk-sonido-captura".into())
            .spawn(move || capture_thread(&s, encoder, &on_packet))
            .context("no se pudo crear el hilo de captura de sonido")?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Pausa (suelta el dispositivo) o reanuda la captura.
    pub fn set_enabled(&self, enabled: bool) {
        self.shared.enabled.store(enabled, Ordering::Relaxed);
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Relaxed)
    }
}

impl Drop for LoopbackCapture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

#[cfg(not(target_os = "linux"))]
type CaptureStream = cpal::Stream;

/// En Linux la captura y la reproducción van en un hilo, que termina al soltar esto.
#[cfg(target_os = "linux")]
struct ThreadStream(Arc<AtomicBool>);
#[cfg(target_os = "linux")]
type CaptureStream = ThreadStream;
#[cfg(target_os = "linux")]
type OutputStream = ThreadStream;
#[cfg(not(target_os = "linux"))]
type OutputStream = cpal::Stream;

#[cfg(target_os = "linux")]
impl Drop for ThreadStream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Lo que suena, del monitor de la salida por defecto. El silencio no se manda.
#[cfg(target_os = "linux")]
fn open_capture() -> Result<OpenCapture> {
    let pipe = crate::linux::gst::Pipeline::play(&format!(
        "pulsesrc device=@DEFAULT_MONITOR@ buffer-time=120000 latency-time=20000 ! audioconvert ! audioresample ! audio/x-raw,format=F32LE,layout=interleaved,rate={SAMPLE_RATE},channels={CHANNELS} ! appsink name=s max-buffers=20 drop=true sync=false"
    ))?;
    let (tx, rx) = mpsc::channel();
    let (broken, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (b, s) = (broken.clone(), stop.clone());
    thread::Builder::new().name("desk-sonido-pipewire".into()).spawn(move || {
        while !s.load(Ordering::Relaxed) {
            let data = pipe.pull(Duration::from_millis(200), |d, _, _| d.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<f32>>());
            match data {
                Some(d) if d.iter().any(|v| *v != 0.0) => {
                    if tx.send(d).is_err() {
                        return;
                    }
                }
                Some(_) => {}
                None => {
                    if let Some(e) = pipe.error() {
                        log(format!("Sonido: error en la captura: {e}"));
                        b.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            }
        }
    })?;
    log("Sonido: capturando la salida del PC");
    Ok(OpenCapture { _stream: ThreadStream(stop), rx, broken, resampler: Resampler::new(SAMPLE_RATE as f64, SAMPLE_RATE as f64) })
}

/// Lo que mantiene abierta la captura del dispositivo actual.
struct OpenCapture {
    _stream: CaptureStream,
    rx: Receiver<Vec<f32>>,
    broken: Arc<AtomicBool>,
    resampler: Resampler,
}

fn capture_thread(shared: &CaptureShared, mut encoder: OpusEncoder, on_packet: &dyn Fn(Vec<u8>)) {
    let mut open: Option<OpenCapture> = None;
    let mut acc: Vec<f32> = Vec::with_capacity(FRAME_SAMPLES * CHANNELS * 4);
    let mut seq: u16 = 0;
    let mut next_try = Instant::now();
    let mut last_error = String::new();

    while !shared.stop.load(Ordering::Relaxed) {
        if !shared.enabled.load(Ordering::Relaxed) {
            if open.take().is_some() {
                log("Sonido: captura en pausa");
            }
            acc.clear();
            thread::park_timeout(Duration::from_millis(500));
            continue;
        }

        if open.as_ref().is_some_and(|o| o.broken.load(Ordering::Relaxed)) {
            log("Sonido: el dispositivo de salida ha cambiado o ya no está; se vuelve a abrir");
            open = None;
            acc.clear();
            next_try = Instant::now() + Duration::from_millis(300);
        }

        let Some(cap) = open.as_mut() else {
            let now = Instant::now();
            if now < next_try {
                thread::park_timeout(next_try - now);
                continue;
            }
            match open_capture() {
                Ok(c) => {
                    last_error.clear();
                    open = Some(c);
                }
                Err(e) => {
                    // Sin altavoces o sin permisos: se avisa una vez y se reintenta callado.
                    let msg = format!("{e:#}");
                    if msg != last_error {
                        log(format!("Sonido: no se pudo capturar el audio del PC: {msg}"));
                        last_error = msg;
                    }
                    next_try = Instant::now() + RETRY;
                }
            }
            continue;
        };

        match cap.rx.recv_timeout(Duration::from_millis(200)) {
            Ok(stereo) => {
                for f in stereo.as_chunks::<2>().0 {
                    cap.resampler.push(f[0], f[1], &mut |l, r| {
                        acc.push(l);
                        acc.push(r);
                    });
                }
                while acc.len() >= FRAME_SAMPLES * CHANNELS {
                    match encoder.encode(&acc[..FRAME_SAMPLES * CHANNELS]) {
                        Ok(data) => {
                            on_packet(encode_packet(seq, &data));
                            seq = seq.wrapping_add(1);
                        }
                        Err(e) => log(format!("Sonido: {e:#}")),
                    }
                    acc.drain(..FRAME_SAMPLES * CHANNELS);
                }
            }
            Err(RecvTimeoutError::Timeout) => {} // no suena nada: Windows no entrega audio
            Err(RecvTimeoutError::Disconnected) => cap.broken.store(true, Ordering::Relaxed),
        }
    }
}

/// En Mac el sonido se cogerá con ScreenCaptureKit. No por cpal, que pide otro permiso.
#[cfg(target_os = "macos")]
fn open_capture() -> Result<OpenCapture> {
    bail!("en Mac todavía no se captura el sonido")
}

#[cfg(windows)]
fn open_capture() -> Result<OpenCapture> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| anyhow!("no hay dispositivo de salida de audio"))?;
    let supported = device.default_output_config().context("no se pudo leer el formato de salida")?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let rate = config.sample_rate as f64;
    let (tx, rx) = mpsc::channel();
    let broken = Arc::new(AtomicBool::new(false));

    // En WASAPI, abrir un dispositivo de salida como entrada activa el modo loopback.
    let stream = match format {
        cpal::SampleFormat::F32 => build_capture::<f32>(&device, &config, channels, tx, broken.clone())?,
        cpal::SampleFormat::I16 => build_capture::<i16>(&device, &config, channels, tx, broken.clone())?,
        cpal::SampleFormat::I32 => build_capture::<i32>(&device, &config, channels, tx, broken.clone())?,
        cpal::SampleFormat::U16 => build_capture::<u16>(&device, &config, channels, tx, broken.clone())?,
        other => bail!("formato de audio del PC no soportado: {other:?}"),
    };
    stream.play().context("no se pudo iniciar la captura")?;
    log(format!("Sonido: capturando la salida del PC a {rate} Hz, {channels} canales"));
    Ok(OpenCapture { _stream: stream, rx, broken, resampler: Resampler::new(rate, SAMPLE_RATE as f64) })
}

#[cfg(windows)]
fn build_capture<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    tx: mpsc::Sender<Vec<f32>>,
    broken: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let mut frame = vec![0f32; channels.max(1)];
    let stream = device.build_input_stream(
        *config,
        move |data: &[T], _| {
            let mut stereo = Vec::with_capacity(data.len() / channels.max(1) * 2);
            for chunk in data.chunks_exact(channels.max(1)) {
                for (dst, s) in frame.iter_mut().zip(chunk) {
                    *dst = cpal::Sample::to_sample::<f32>(*s);
                }
                let (l, r) = stereo_of(&frame);
                stereo.push(l);
                stereo.push(r);
            }
            let _ = tx.send(stereo);
        },
        move |e| {
            // Un hueco suelto en el audio no es un fallo: el dispositivo sigue ahí. Con
            // reabrirlo, el sonido se cortaba varias veces por segundo.
            if e.kind() == cpal::ErrorKind::Xrun {
                return;
            }
            log(format!("Sonido: error en la captura: {e}"));
            broken.store(true, Ordering::Relaxed);
        },
        None,
    )?;
    Ok(stream)
}

// -------------------------------------------------------------------------------------
// Reproducción (PC que controla)
// -------------------------------------------------------------------------------------

/// Reproduce en el dispositivo de salida por defecto los paquetes que manda
/// [`LoopbackCapture`]. Decodifica en su propio hilo; `push` no bloquea.
pub struct SoundPlayer {
    tx: Option<SyncSender<Vec<u8>>>,
    shared: Arc<PlayerShared>,
    thread: Option<JoinHandle<()>>,
}

struct PlayerShared {
    muted: AtomicBool,
    jitter: Mutex<Jitter>,
}

impl SoundPlayer {
    pub fn start() -> Result<Self> {
        let decoder = OpusDecoder::new()?;
        let shared = Arc::new(PlayerShared { muted: AtomicBool::new(false), jitter: Mutex::new(Jitter::new(SAMPLE_RATE as f64, CHANNELS)) });
        // Unos 1,3 s de bloques: si el hilo se atasca, lo que sobra se tira en `push`.
        let (tx, rx) = mpsc::sync_channel(64);
        let s = shared.clone();
        let thread = thread::Builder::new()
            .name("desk-sonido-reproduccion".into())
            .spawn(move || player_thread(&s, decoder, rx))
            .context("no se pudo crear el hilo de reproducción de sonido")?;
        Ok(Self { tx: Some(tx), shared, thread: Some(thread) })
    }

    /// Entrega un mensaje recibido por el canal de datos (tal cual llegó).
    pub fn push(&self, packet: &[u8]) {
        if let Some(tx) = &self.tx {
            // Si el hilo va atascado, el bloque se pierde y el decodificador tapa el hueco.
            let _ = tx.try_send(packet.to_vec());
        }
    }

    /// Silencia (o no) el sonido remoto. Al silenciar se vacía el búfer para que al
    /// volver no suene nada viejo.
    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
        if muted {
            self.shared.jitter.lock().unwrap().clear();
        }
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }
}

impl Drop for SoundPlayer {
    fn drop(&mut self) {
        self.tx = None; // el hilo ve el canal cerrado y termina
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct OpenOutput {
    _stream: OutputStream,
    broken: Arc<AtomicBool>,
    channels: usize,
    resampler: Resampler,
}

fn player_thread(shared: &Arc<PlayerShared>, mut decoder: OpusDecoder, rx: Receiver<Vec<u8>>) {
    let mut out: Option<OpenOutput> = None;
    let mut expected: Option<u16> = None;
    let mut next_try = Instant::now();
    let mut last_error = String::new();
    let mut scratch: Vec<f32> = Vec::new();

    loop {
        if out.as_ref().is_some_and(|o| o.broken.load(Ordering::Relaxed)) {
            log("Sonido: la salida de audio ha cambiado o ya no está; se vuelve a abrir");
            out = None;
            next_try = Instant::now() + Duration::from_millis(300);
        }
        if out.is_none() && Instant::now() >= next_try {
            match open_output(shared) {
                Ok(o) => {
                    last_error.clear();
                    out = Some(o);
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    if msg != last_error {
                        log(format!("Sonido: no se pudo abrir la salida de audio: {msg}"));
                        last_error = msg;
                    }
                    next_try = Instant::now() + RETRY;
                }
            }
        }

        let packet = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(p) => p,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let Some((seq, data)) = decode_packet(&packet) else { continue };

        let mut pcm = Vec::new();
        match classify(expected, seq) {
            Arrival::Late => continue,
            Arrival::InOrder => {}
            Arrival::AfterLoss(n) => {
                for _ in 0..n {
                    if let Ok(p) = decoder.decode(None) {
                        pcm.extend(p);
                    }
                }
            }
            Arrival::Restart => {
                if let Ok(d) = OpusDecoder::new() {
                    decoder = d;
                }
            }
        }
        expected = Some(seq.wrapping_add(1));
        match decoder.decode(Some(data)) {
            Ok(p) => pcm.extend(p),
            Err(e) => {
                log(format!("Sonido: {e:#}"));
                continue;
            }
        }

        let Some(o) = out.as_mut() else { continue };
        if shared.muted.load(Ordering::Relaxed) {
            continue;
        }
        scratch.clear();
        let channels = o.channels;
        for f in pcm.as_chunks::<2>().0 {
            o.resampler.push(f[0], f[1], &mut |l, r| emit(&mut scratch, channels, l, r));
        }
        shared.jitter.lock().unwrap().push(&scratch);
    }
}

/// En Linux suena por GStreamer: el hilo va al ritmo de la salida, mirando cuánto le queda
/// por recoger. No se queda esperando dentro: si la salida falla, se nota y se reabre.
#[cfg(target_os = "linux")]
fn open_output(shared: &Arc<PlayerShared>) -> Result<OpenOutput> {
    // La salida recoge a tirones de 30 a 50 ms: con menos de 100 ms de margen se corta.
    const BLOCK: usize = SAMPLE_RATE as usize / 100 * CHANNELS; // 10 ms
    let pipe = crate::linux::gst::Pipeline::play(&format!(
        "appsrc name=s format=time block=false max-bytes=0 caps=audio/x-raw,format=F32LE,layout=interleaved,rate={SAMPLE_RATE},channels={CHANNELS} ! audioconvert ! audioresample ! pulsesink buffer-time=120000 latency-time=20000 sync=false"
    ))?;
    *shared.jitter.lock().unwrap() = Jitter::new(SAMPLE_RATE as f64, CHANNELS);
    let (broken, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (b, st, sh) = (broken.clone(), stop.clone(), shared.clone());
    thread::Builder::new().name("desk-sonido-salida".into()).spawn(move || {
        let mut block = [0f32; BLOCK];
        while !st.load(Ordering::Relaxed) {
            if sh.muted.load(Ordering::Relaxed) {
                block.fill(0.0);
            } else {
                sh.jitter.lock().unwrap().fill(&mut block);
            }
            let bytes: Vec<u8> = block.iter().flat_map(|v| v.to_le_bytes()).collect();
            let mut error = pipe.error();
            while error.is_none() && pipe.queued() >= BLOCK * 4 * 2 && !st.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(3));
                error = pipe.error();
            }
            let error = error.or_else(|| (!pipe.push(&bytes)).then(|| "la salida se ha cerrado".into()));
            if let Some(e) = error {
                log(format!("Sonido: error en la reproducción: {e}"));
                b.store(true, Ordering::Relaxed);
                return;
            }
        }
    })?;
    log(format!("Sonido: reproduciendo a {SAMPLE_RATE} Hz, {CHANNELS} canales"));
    Ok(OpenOutput { _stream: ThreadStream(stop), broken, channels: CHANNELS, resampler: Resampler::new(SAMPLE_RATE as f64, SAMPLE_RATE as f64) })
}

#[cfg(not(target_os = "linux"))]
fn open_output(shared: &Arc<PlayerShared>) -> Result<OpenOutput> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| anyhow!("no hay salida de audio en el PC"))?;
    let supported = device.default_output_config().context("no se pudo leer la configuración de audio")?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate as f64;
    let channels = config.channels as usize;
    *shared.jitter.lock().unwrap() = Jitter::new(rate, channels);
    let broken = Arc::new(AtomicBool::new(false));

    let stream = match format {
        cpal::SampleFormat::F32 => build_output::<f32>(&device, &config, shared.clone(), broken.clone())?,
        cpal::SampleFormat::I16 => build_output::<i16>(&device, &config, shared.clone(), broken.clone())?,
        cpal::SampleFormat::U16 => build_output::<u16>(&device, &config, shared.clone(), broken.clone())?,
        cpal::SampleFormat::I32 => build_output::<i32>(&device, &config, shared.clone(), broken.clone())?,
        other => bail!("formato de audio del PC no soportado: {other:?}"),
    };
    stream.play().context("no se pudo iniciar la reproducción")?;
    log(format!("Sonido: reproduciendo a {rate} Hz, {channels} canales"));
    Ok(OpenOutput { _stream: stream, broken, channels, resampler: Resampler::new(SAMPLE_RATE as f64, rate) })
}

#[cfg(not(target_os = "linux"))]
fn build_output<T>(device: &cpal::Device, config: &cpal::StreamConfig, shared: Arc<PlayerShared>, broken: Arc<AtomicBool>) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let stream = device.build_output_stream(
        *config,
        move |data: &mut [T], _| {
            if shared.muted.load(Ordering::Relaxed) {
                data.fill(T::from_sample(0.0f32));
                return;
            }
            shared.jitter.lock().unwrap().fill(data);
        },
        move |e| {
            // Un hueco suelto en el audio no es un fallo: el dispositivo sigue ahí. Con
            // reabrirlo, el sonido se cortaba varias veces por segundo.
            if e.kind() == cpal::ErrorKind::Xrun {
                return;
            }
            log(format!("Sonido: error en la reproducción: {e}"));
            broken.store(true, Ordering::Relaxed);
        },
        None,
    )?;
    Ok(stream)
}

/// Búfer de jitter en muestras intercaladas ya al formato de la salida.
///
/// No suena hasta juntar [`JITTER_TARGET`]; si se vacía, se calla y vuelve a esperar a
/// juntarlo; si pasa de [`JITTER_MAX`], tira lo más viejo hasta volver al objetivo.
struct Jitter {
    buf: VecDeque<f32>,
    channels: usize,
    target: usize,
    max: usize,
    playing: bool,
}

impl Jitter {
    fn new(rate: f64, channels: usize) -> Self {
        let samples = |d: Duration| (rate * d.as_secs_f64()) as usize * channels;
        Self { buf: VecDeque::new(), channels, target: samples(JITTER_TARGET), max: samples(JITTER_MAX), playing: false }
    }

    fn push(&mut self, samples: &[f32]) {
        self.buf.extend(samples);
        if self.buf.len() > self.max {
            let excess = self.buf.len() - self.target;
            let excess = excess - excess % self.channels;
            self.buf.drain(..excess);
        }
    }

    fn fill<T: cpal::Sample + cpal::FromSample<f32>>(&mut self, out: &mut [T]) {
        if !self.playing && self.buf.len() >= self.target {
            self.playing = true;
        }
        for s in out.iter_mut() {
            let v = if self.playing { self.buf.pop_front() } else { None };
            *s = T::from_sample(v.unwrap_or(0.0));
        }
        if self.playing && self.buf.is_empty() {
            self.playing = false;
        }
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.playing = false;
    }
}

/// Tono de 440 Hz y medidor de lo que llega, para probar el sonido sin altavoces.
#[cfg(test)]
pub struct Meter {
    enc: OpusEncoder,
    dec: OpusDecoder,
    sent: u32,
    pub blocks: u32,
    pub peak: f32,
}

#[cfg(test)]
impl Meter {
    pub fn new() -> Self {
        Self { enc: OpusEncoder::new().unwrap(), dec: OpusDecoder::new().unwrap(), sent: 0, blocks: 0, peak: 0.0 }
    }

    /// El siguiente bloque de 20 ms del tono.
    pub fn tone(&mut self) -> Vec<u8> {
        let first = self.sent as usize * FRAME_SAMPLES;
        let pcm: Vec<f32> = (0..FRAME_SAMPLES).flat_map(|i| [((first + i) as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 0.3; 2]).collect();
        self.sent += 1;
        encode_packet(self.sent as u16, &self.enc.encode(&pcm).unwrap())
    }

    pub fn hear(&mut self, packet: &[u8]) -> bool {
        let Some((_, block)) = decode_packet(packet) else { return false };
        let pcm = self.dec.decode(Some(block)).unwrap();
        self.blocks += 1;
        self.peak = pcm.iter().fold(self.peak, |m, v| m.max(v.abs()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_round_trip() {
        let p = encode_packet(0xBEEF, &[1, 2, 3]);
        assert_eq!(p, vec![PACKET_VERSION, 0xBE, 0xEF, 1, 2, 3]);
        assert_eq!(decode_packet(&p), Some((0xBEEF, &[1u8, 2, 3][..])));
    }

    #[test]
    fn packet_rejects_bad_input() {
        assert_eq!(decode_packet(&[]), None);
        assert_eq!(decode_packet(&[PACKET_VERSION, 0, 1]), None); // sin datos
        assert_eq!(decode_packet(&[PACKET_VERSION + 1, 0, 1, 9]), None); // otra versión
    }

    #[test]
    fn sequence_classification() {
        assert_eq!(classify(None, 7), Arrival::InOrder);
        assert_eq!(classify(Some(7), 7), Arrival::InOrder);
        assert_eq!(classify(Some(7), 9), Arrival::AfterLoss(2));
        assert_eq!(classify(Some(7), 6), Arrival::Late);
        assert_eq!(classify(Some(7), 7 + MAX_CONCEALED + 1), Arrival::Restart);
        // Vuelta del contador.
        assert_eq!(classify(Some(0), 0), Arrival::InOrder);
        assert_eq!(classify(Some(u16::MAX), 0), Arrival::AfterLoss(1));
        assert_eq!(classify(Some(0), u16::MAX), Arrival::Late);
        assert_eq!(classify(Some(u16::MAX - 1), 1), Arrival::AfterLoss(3));
        // Un número muy lejano no es «tarde»: es un reinicio del emisor.
        assert_eq!(classify(Some(0), 0x8000), Arrival::Restart);
    }

    fn sine(frames: usize, start: usize) -> Vec<f32> {
        (start..start + frames)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 0.5;
                [v, v]
            })
            .collect()
    }

    /// Toca un pitido 8 segundos al ritmo real, para grabarlo por fuera y buscar cortes.
    #[test]
    #[ignore]
    fn suena_sin_cortes() {
        let player = SoundPlayer::start().unwrap();
        let mut m = Meter::new();
        let start = Instant::now();
        for i in 0..400 {
            thread::sleep((Duration::from_millis(20) * i).saturating_sub(start.elapsed()));
            player.push(&m.tone());
        }
    }

    #[test]
    fn opus_round_trip() {
        let mut enc = OpusEncoder::new().unwrap();
        let mut dec = OpusDecoder::new().unwrap();
        let mut energy = 0.0f32;
        let mut total = 0;
        for k in 0..10 {
            let data = enc.encode(&sine(FRAME_SAMPLES, k * FRAME_SAMPLES)).unwrap();
            assert!(!data.is_empty() && data.len() < 1000, "tamaño {}", data.len());
            let pcm = dec.decode(Some(&data)).unwrap();
            assert_eq!(pcm.len(), FRAME_SAMPLES * CHANNELS);
            total += pcm.len();
            if k >= 5 {
                energy += pcm.iter().map(|s| s * s).sum::<f32>();
            }
        }
        assert_eq!(total, 10 * FRAME_SAMPLES * CHANNELS);
        // Seno de amplitud 0,5: potencia media 0,125 por muestra.
        let mean = energy / (5 * FRAME_SAMPLES * CHANNELS) as f32;
        assert!((0.08..0.17).contains(&mean), "potencia {mean}");
        // Ocultamiento de un bloque perdido.
        assert_eq!(dec.decode(None).unwrap().len(), FRAME_SAMPLES * CHANNELS);
    }

    #[test]
    fn resampler_keeps_length_ratio() {
        let mut same = Resampler::new(48_000.0, 48_000.0);
        let mut n = 0;
        for _ in 0..480 {
            same.push(0.1, 0.2, &mut |_, _| n += 1);
        }
        assert_eq!(n, 480);

        let mut up = Resampler::new(44_100.0, 48_000.0);
        let mut n = 0;
        for _ in 0..44_100 {
            up.push(0.0, 0.0, &mut |_, _| n += 1);
        }
        assert!((47_990..=48_010).contains(&n), "{n}");
    }

    #[test]
    fn channel_mapping() {
        assert_eq!(stereo_of(&[0.5]), (0.5, 0.5));
        assert_eq!(stereo_of(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]), (0.1, 0.2));
        let mut v = Vec::new();
        emit(&mut v, 1, 0.2, 0.4);
        emit(&mut v, 6, 0.1, 0.2);
        assert!((v[0] - 0.3).abs() < 1e-6);
        assert_eq!(&v[1..], &[0.1, 0.2, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn jitter_waits_then_plays_and_trims() {
        // 1 kHz mono para que las cuentas sean fáciles: objetivo 60, máximo 140 muestras.
        let mut j = Jitter::new(1000.0, 1);
        let mut out = [0f32; 10];
        j.push(&[1.0; 50]);
        j.fill(&mut out);
        assert_eq!(out, [0.0; 10], "aún no llega al objetivo");
        j.push(&[1.0; 20]);
        j.fill(&mut out);
        assert_eq!(out, [1.0; 10]);
        assert_eq!(j.buf.len(), 60);
        // Llega todo de golpe: se recorta al objetivo.
        j.push(&[2.0; 100]);
        assert_eq!(j.buf.len(), 60);
        assert!(j.buf.iter().all(|&s| s == 2.0));
        // Se vacía: vuelve a esperar.
        let mut big = [0f32; 70];
        j.fill(&mut big);
        assert!(!j.playing);
        j.push(&[3.0; 10]);
        j.fill(&mut out);
        assert_eq!(out, [0.0; 10]);
    }

    #[test]
    fn jitter_trim_keeps_frames_aligned() {
        let mut j = Jitter::new(1000.0, 2);
        j.push(&[0.0; 300]);
        assert_eq!(j.buf.len(), 120);
        j.push(&[0.0; 161]); // queda una muestra suelta: lo que se tira son tramas enteras
        assert_eq!(j.buf.len(), 121);
    }
}
