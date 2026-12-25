//! Pantallas del Mac y su captura con ScreenCaptureKit. Las pantallas van en puntos y no en
//! píxeles: es en lo que macOS coloca las pantallas y el puntero, y con Retina un punto son
//! varios píxeles.
//!
//! De aquí sale también el sonido del Mac, que va con el mismo permiso que la pantalla.
//!
//! Para el chip de Apple la imagen llega ya en NV12 y no pasa por el procesador.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_graphics::{CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError, CGGetActiveDisplayList, CGMainDisplayID, kCGColorSpaceSRGB, kCGDisplayStreamYCbCrMatrix_ITU_R_601_4};
use objc2_core_audio_types::{kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMAudioFormatDescriptionGetStreamBasicDescription, CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVReturnSuccess,
};
use objc2_foundation::{NSActivityOptions, NSArray, NSError, NSProcessInfo, ns_string};
use objc2_screen_capture_kit::{SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamErrorCode, SCStreamOutput, SCStreamOutputType};

use super::{Frame, Monitor, Shot};
use crate::logs::log;
use crate::mac::access;

const MAX_DISPLAYS: usize = 16;

/// Ancho máximo de la imagen. Las pantallas Retina pasan de ahí, y macOS las reduce mejor
/// que nosotros.
const MAX_WIDTH: usize = crate::codec::MAX_WIDTH;
/// Lo mismo cuando codifica el procesador, que con más no llega a tiempo.
const MAX_WIDTH_CPU: usize = 1920;

/// Una imagen NV12 (BT.601, rango limitado) en la memoria de la tarjeta gráfica.
pub struct GpuFrame {
    pub image: CFRetained<CVPixelBuffer>,
    pub width: usize,
    pub height: usize,
}
// SAFETY: nadie escribe ya en la imagen, y contar quién la tiene vale desde cualquier hilo.
unsafe impl Send for GpuFrame {}

enum Picture {
    Mem(Frame),
    Card(GpuFrame),
}

impl Picture {
    fn shot(&self) -> Shot<'_> {
        match self {
            Self::Mem(f) => Shot::Mem(f),
            Self::Card(f) => Shot::Gpu(f),
        }
    }
}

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
                name: format!("{NAME}{id}"),
                left: r.origin.x.round() as i32,
                top: r.origin.y.round() as i32,
                width: r.size.width.round() as u32,
                height: r.size.height.round() as u32,
                primary: id == main,
            }
        })
        .collect()
}

const NAME: &str = "pantalla ";

pub fn display_id(m: &Monitor) -> Option<CGDirectDisplayID> {
    m.name.strip_prefix(NAME)?.parse().ok()
}

/// Tamaño de la imagen de una pantalla de `w`x`h` píxeles, con los lados pares (lo exige
/// H.264 4:2:0).
fn image_size(w: usize, h: usize, max: usize) -> (usize, usize) {
    let (w, h) = if w > max { (max, (h * max + w / 2) / w) } else { (w, h) };
    ((w & !1).max(2), (h & !1).max(2))
}

/// Lo que dejan los avisos de macOS, que llegan en otro hilo.
#[derive(Default)]
struct Inbox {
    state: Mutex<State>,
    news: Condvar,
    started: AtomicBool,
    /// Por dónde sale el sonido, si es lo que se captura, y si se ha parado.
    sound: Option<Mutex<SoundOut>>,
    broken: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    frame: Option<Picture>,
    /// La captura se ha parado, y por qué.
    stopped: Option<String>,
}

impl Inbox {
    fn stop(&self, why: String) {
        self.state.lock().unwrap().stopped = Some(why);
        self.broken.store(true, Ordering::Relaxed);
        self.news.notify_all();
    }
}

define_class!(
    // SAFETY: NSObject no pide nada a quien hereda, y no hay `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "ReflexDeskCaptura"]
    #[ivars = Arc<Inbox>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _stream: &SCStream, sample: &CMSampleBuffer, _kind: SCStreamOutputType) {
            if let Some(out) = &self.ivars().sound {
                if let Some(s) = stereo(sample) {
                    out.lock().unwrap().push(s);
                }
                return;
            }
            // Si no ha cambiado nada, llega sin imagen.
            if let Some(f) = frame(sample) {
                self.ivars().state.lock().unwrap().frame = Some(f);
                self.ivars().news.notify_all();
            }
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            if error.code() == SCStreamErrorCode::UserStopped.0 {
                // Lo ha cortado la persona desde la barra de menús: no se vuelve a abrir solo.
                access::set_stopped(true);
            }
            self.ivars().stop(describe(error));
        }
    }
);

impl Output {
    fn new(inbox: Arc<Inbox>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(inbox);
        // SAFETY: es el `init` de NSObject.
        unsafe { msg_send![super(this), init] }
    }
}

fn describe(e: &NSError) -> String {
    format!("{} ({})", e.localizedDescription(), e.code())
}

/// La imagen que llega: la de la tarjeta se queda donde está, la otra se copia a memoria propia.
fn frame(sample: &CMSampleBuffer) -> Option<Picture> {
    // SAFETY: macOS da un búfer válido, que solo se lee mientras está bloqueado.
    unsafe {
        let image = sample.image_buffer()?;
        if CVPixelBufferGetPixelFormatType(&image) == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange {
            let (width, height) = (CVPixelBufferGetWidth(&image), CVPixelBufferGetHeight(&image));
            return Some(Picture::Card(GpuFrame { image, width, height }));
        }
        if CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) != kCVReturnSuccess {
            return None;
        }
        let (width, height, stride) = (CVPixelBufferGetWidth(&image) & !1, CVPixelBufferGetHeight(&image) & !1, CVPixelBufferGetBytesPerRow(&image));
        let base = CVPixelBufferGetBaseAddress(&image) as *const u8;
        let f = (!base.is_null() && width > 0 && height > 0 && stride >= width * 4).then(|| {
            let data = std::slice::from_raw_parts(base, stride * height);
            let mut bgra = Vec::with_capacity(width * height * 4);
            data.chunks_exact(stride).for_each(|row| bgra.extend_from_slice(&row[..width * 4]));
            Picture::Mem(Frame { width, height, bgra })
        });
        CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly);
        f
    }
}

/// Una captura en marcha. Al soltarla se para.
struct Stream {
    stream: Retained<SCStream>,
    inbox: Arc<Inbox>,
    /// El `SCStream` no guarda a quien le avisa.
    _output: Retained<Output>,
    _queue: DispatchRetained<DispatchQueue>,
    _awake: Awake,
    /// La pantalla que se captura, si es imagen, y las ventanas que no salen en ella.
    display: Option<CGDirectDisplayID>,
    hidden: Arc<Mutex<Vec<u32>>>,
    /// Lo último que se pidió quitar, desde cuándo y cuándo se volvió a pedir.
    asked: (Vec<u32>, Instant, Instant),
}

/// Sin esto macOS frena la app cuando su ventana no está delante, que es casi siempre al
/// compartir la pantalla, y todo llega a trompicones.
struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Awake {
    fn new() -> Self {
        let options = NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical;
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, ns_string!("Reflex Desk")))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: es lo que dio `beginActivity`, y se termina una sola vez.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

/// Objetos de macOS que se crean en un hilo y se usan en otro.
struct Shareable<T>(T);
// SAFETY: `SCShareableContent` es de solo lectura.
unsafe impl Send for Shareable<Retained<SCShareableContent>> {}

/// Cuánto se espera a que conteste macOS.
const ANSWER: Duration = Duration::from_secs(5);

/// Una ventana recién creada tarda un poco en salir en la lista de macOS: cada cuánto se vuelve
/// a mirar, y durante cuánto.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
const GIVE_UP: Duration = Duration::from_secs(3);

/// Todo lo de la pantalla `id` menos esas ventanas, y las que se han encontrado.
fn filter_without(content: &SCShareableContent, id: CGDirectDisplayID, hide: &[u32]) -> Option<(Retained<SCContentFilter>, Vec<u32>)> {
    // SAFETY: son objetos de la misma lista, como pide Apple.
    unsafe {
        let display = content.displays().iter().find(|d| d.displayID() == id)?;
        let windows: Vec<_> = content.windows().iter().filter(|w| hide.contains(&w.windowID())).collect();
        let found = windows.iter().map(|w| w.windowID()).collect();
        Some((SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::from_retained_slice(&windows)), found))
    }
}

impl Stream {
    /// Todo lo de una pantalla, sin el marco ni los números, y las ventanas quitadas.
    fn filter(id: CGDirectDisplayID) -> Result<(Retained<SCContentFilter>, Vec<u32>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let got = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: macOS da uno de los dos, válido durante la llamada.
            let r = unsafe { Retained::retain(content).ok_or_else(|| error.as_ref().map_or("sin respuesta".into(), describe)) };
            let _ = tx.send(r.map(Shareable));
        });
        // SAFETY: las llamadas de este bloque siguen lo que documenta Apple, y lo que se
        // les pasa vive tanto como el `Stream`.
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(false, false, &got);
            let content = rx.recv_timeout(ANSWER).context("macOS no dice qué pantallas hay")?.map_err(|e| anyhow!("{e}"))?.0;
            filter_without(&content, id, &crate::overlay::windows()).context("esa pantalla ya no está")
        }
    }

    /// Quita de la imagen el marco y los números que hayan salido desde que empezó.
    fn hide_overlays(&mut self) {
        // Lo que se cambia antes de que empiece se pierde, aunque macOS diga que está hecho.
        let Some(id) = self.display.filter(|_| self.inbox.started.load(Ordering::Acquire)) else { return };
        let want = crate::overlay::windows();
        if want.iter().all(|w| self.hidden.lock().unwrap().contains(w)) {
            return;
        }
        let now = Instant::now();
        if self.asked.0 != want {
            self.asked = (want.clone(), now, now);
        } else if now - self.asked.1 > GIVE_UP || now - self.asked.2 < LOOK_AGAIN {
            return;
        }
        self.asked.2 = now;
        let (stream, hidden) = (self.stream.clone(), self.hidden.clone());
        let got = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
            // SAFETY: macOS da la lista, si la hay, válida durante la llamada.
            let Some((filter, found)) = (unsafe { content.as_ref() }).and_then(|c| filter_without(c, id, &want)) else { return };
            let hidden = hidden.clone();
            let done = RcBlock::new(move |error: *mut NSError| {
                if error.is_null() {
                    *hidden.lock().unwrap() = found.clone();
                }
            });
            // SAFETY: el bloque lo copia macOS.
            unsafe { stream.updateContentFilter_completionHandler(&filter, Some(&done)) };
        });
        // SAFETY: igual.
        unsafe { SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(false, false, &got) };
    }

    fn open(m: &Monitor, card: bool, pointer: bool) -> Result<Self> {
        let id = display_id(m).context("esa pantalla no tiene número")?;
        let (filter, hidden) = Self::filter(id)?;
        // SAFETY: son ajustes con los valores que documenta Apple.
        unsafe {
            let mode = CGDisplayCopyDisplayMode(id);
            let (pw, ph) = (CGDisplayMode::pixel_width(mode.as_deref()), CGDisplayMode::pixel_height(mode.as_deref()));
            let max = if card { MAX_WIDTH } else { MAX_WIDTH_CPU };
            let (w, h) = if pw == 0 || ph == 0 { image_size(m.width as usize, m.height as usize, max) } else { image_size(pw, ph, max) };
            let config = SCStreamConfiguration::new();
            config.setWidth(w);
            config.setHeight(h);
            if card {
                config.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
                // Con los colores que espera el otro PC.
                config.setColorMatrix(kCGDisplayStreamYCbCrMatrix_ITU_R_601_4);
            } else {
                config.setPixelFormat(kCVPixelFormatType_32BGRA);
            }
            config.setMinimumFrameInterval(CMTime::new(1, 60));
            config.setQueueDepth(6);
            config.setShowsCursor(pointer);
            config.setColorSpaceName(kCGColorSpaceSRGB);

            let mut s = Self::start(&filter, &config, SCStreamOutputType::Screen, Arc::new(Inbox::default()))?;
            (s.display, s.hidden) = (Some(id), Arc::new(Mutex::new(hidden)));
            log(format!("Captura: imagen de {w}x{h}, con el puntero {}", if pointer { "dentro" } else { "aparte" }));
            Ok(s)
        }
    }

    fn start(filter: &SCContentFilter, config: &SCStreamConfiguration, kind: SCStreamOutputType, inbox: Arc<Inbox>) -> Result<Self> {
        let output = Output::new(inbox.clone());
        // SAFETY: como arriba.
        unsafe {
            let queue = DispatchQueue::new("io.github.anxo0.ReflexDesk.captura", None);
            let stream = SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), filter, config, Some(ProtocolObject::from_ref(&*output)));
            let sink: &ProtocolObject<dyn SCStreamOutput> = ProtocolObject::from_ref(&*output);
            let mut error: *mut NSError = std::ptr::null_mut();
            let added: bool = msg_send![&*stream, addStreamOutput: sink, type: kind, sampleHandlerQueue: &*queue, error: &mut error];
            if !added {
                bail!("macOS no deja capturar: {}", error.as_ref().map(describe).unwrap_or_default());
            }
            let i = inbox.clone();
            let started = RcBlock::new(move |error: *mut NSError| {
                match error.as_ref() {
                    Some(e) => i.stop(describe(e)),
                    None => i.started.store(true, Ordering::Release),
                }
            });
            stream.startCaptureWithCompletionHandler(Some(&started));
            Ok(Self { stream, inbox, _output: output, _queue: queue, _awake: Awake::new(), display: None, hidden: Default::default(), asked: (Vec::new(), Instant::now(), Instant::now()) })
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Se espera a que pare: después ya no llega ninguna imagen.
        let (tx, rx) = std::sync::mpsc::channel();
        let done = RcBlock::new(move |_: *mut NSError| {
            let _ = tx.send(());
        });
        // SAFETY: el bloque lo copia macOS.
        unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&done)) };
        let _ = rx.recv_timeout(Duration::from_secs(1));
    }
}

/// Un silencio más corto que esto sí se manda: un hueco en medio parecería un corte de la red.
const QUIET: Duration = Duration::from_millis(300);

/// Por dónde sale el sonido, y cuándo sonó algo por última vez.
struct SoundOut {
    tx: Sender<Vec<f32>>,
    heard: Option<Instant>,
}

impl SoundOut {
    fn push(&mut self, data: Vec<f32>) {
        if data.iter().any(|v| *v != 0.0) {
            self.heard = Some(Instant::now());
        }
        if self.heard.is_some_and(|t| t.elapsed() < QUIET) {
            let _ = self.tx.send(data);
        }
    }
}

/// Lo que suena en el Mac, sin lo que suena en Reflex Desk: si no, al ayudar a otro Mac
/// volvería su propio sonido.
pub struct SoundStream(#[allow(dead_code)] Stream);

impl SoundStream {
    /// Por `tx` sale en estéreo intercalado; en silencio no sale nada. `broken`: se ha parado y
    /// hay que volver a abrirlo.
    pub fn open(rate: u32, tx: Sender<Vec<f32>>, broken: Arc<AtomicBool>) -> Result<Self> {
        if access::stopped() {
            bail!("se ha dejado de compartir desde la barra de menús");
        }
        if !access::screen() {
            bail!("falta el permiso de Grabación de pantalla");
        }
        let (filter, _) = Stream::filter(CGMainDisplayID())?;
        let inbox = Inbox { sound: Some(Mutex::new(SoundOut { tx, heard: None })), broken, ..Default::default() };
        // SAFETY: son ajustes con los valores que documenta Apple.
        let config = unsafe {
            let c = SCStreamConfiguration::new();
            c.setCapturesAudio(true);
            c.setExcludesCurrentProcessAudio(true);
            c.setSampleRate(rate as isize);
            c.setChannelCount(2);
            // La imagen no se usa: lo más pequeña y espaciada posible.
            c.setWidth(2);
            c.setHeight(2);
            c.setMinimumFrameInterval(CMTime::new(60, 1));
            c
        };
        Ok(Self(Stream::start(&filter, &config, SCStreamOutputType::Audio, Arc::new(inbox))?))
    }
}

/// El sonido de `sample` en estéreo intercalado.
fn stereo(sample: &CMSampleBuffer) -> Option<Vec<f32>> {
    // SAFETY: macOS da un búfer válido, y se copia lo que dice medir.
    unsafe {
        let format = sample.format_description()?;
        let f = CMAudioFormatDescriptionGetStreamBasicDescription(&format).as_ref()?;
        let (flags, channels) = (f.mFormatFlags, f.mChannelsPerFrame as usize);
        if flags & kAudioFormatFlagIsFloat == 0 || f.mBitsPerChannel != 32 || channels == 0 {
            return None;
        }
        let data = sample.data_buffer()?;
        let mut raw = vec![0f32; data.data_length() / 4];
        if raw.is_empty() || data.copy_data_bytes(0, raw.len() * 4, std::ptr::NonNull::new(raw.as_mut_ptr())?.cast()) != 0 {
            return None;
        }
        Some(interleaved(&raw, channels, flags & kAudioFormatFlagIsNonInterleaved != 0))
    }
}

/// `apart`: primero todo el canal izquierdo y luego todo el derecho.
fn interleaved(raw: &[f32], channels: usize, apart: bool) -> Vec<f32> {
    let n = raw.len() / channels;
    let right = channels.min(2) - 1;
    let at = |i: usize, c: usize| if apart { raw[c * n + i] } else { raw[i * channels + c] };
    (0..n).flat_map(|i| [at(i, 0), at(i, right)]).collect()
}

pub struct Capturer {
    monitor: Monitor,
    stream: Option<Stream>,
    next_try: Instant,
    last: Option<Picture>,
    last_sent: Instant,
    /// El último fallo apuntado: con el Mac bloqueado se repite cada segundo.
    failed: String,
}

impl Capturer {
    pub fn new(monitor: Monitor, _prefer_fast: bool) -> Self {
        Self { monitor, stream: None, next_try: Instant::now(), last: None, last_sent: Instant::now(), failed: String::new() }
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub fn backend_name(&self) -> &'static str {
        "ScreenCaptureKit"
    }

    /// `card`: para el chip de Apple; `pointer`: con el puntero pintado. No cambian mientras
    /// dure la captura.
    ///
    /// Espera hasta `timeout` a una imagen nueva. `None` si no cambió nada; aun así, una
    /// vez por segundo repite la última, para que el otro lado sepa que seguimos.
    pub fn shot(&mut self, timeout: Duration, card: bool, pointer: bool) -> Option<Shot<'_>> {
        if access::stopped() {
            (self.stream, self.last) = (None, None);
        } else if self.stream.is_none() && Instant::now() >= self.next_try {
            // Sin el permiso no se llama a nada: macOS sacaría su aviso una y otra vez.
            self.next_try = Instant::now() + Duration::from_secs(1);
            if access::screen() {
                match Stream::open(&self.monitor, card, pointer) {
                    Ok(s) => (self.stream, self.failed) = (Some(s), String::new()),
                    Err(e) => {
                        let e = format!("Captura: {e:#}");
                        if e != self.failed {
                            log(&e);
                            self.failed = e;
                        }
                    }
                }
            }
        }
        if let Some(s) = &mut self.stream {
            s.hide_overlays();
        }
        let Some(s) = &self.stream else {
            std::thread::sleep(timeout);
            return None;
        };
        let state = s.inbox.state.lock().unwrap();
        let (mut state, _) = s.inbox.news.wait_timeout_while(state, timeout, |s| s.frame.is_none() && s.stopped.is_none()).unwrap();
        if let Some(f) = state.frame.take() {
            drop(state);
            self.last = Some(f);
            self.last_sent = Instant::now();
            return self.last.as_ref().map(Picture::shot);
        }
        if let Some(why) = state.stopped.take() {
            drop(state);
            log(format!("Captura: se ha parado: {why}"));
            self.stream = None;
            self.next_try = Instant::now() + Duration::from_secs(1);
            return None;
        }
        drop(state);
        if self.last.is_some() && self.last_sent.elapsed() >= Duration::from_secs(1) {
            self.last_sent = Instant::now();
            return self.last.as_ref().map(Picture::shot);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn como_mucho_una_pantalla_principal() {
        // En una máquina sin pantalla la lista puede venir vacía.
        let list = monitors();
        assert!(list.iter().filter(|m| m.primary).count() <= 1);
        assert!(list.iter().all(|m| m.width > 0 && m.height > 0 && display_id(m).is_some()));
    }

    #[test]
    fn el_sonido_sale_intercalado() {
        assert_eq!(interleaved(&[1.0, 2.0, 3.0, -1.0, -2.0, -3.0], 2, true), [1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);
        assert_eq!(interleaved(&[1.0, -1.0, 2.0, -2.0], 2, false), [1.0, -1.0, 2.0, -2.0]);
        assert_eq!(interleaved(&[1.0, 2.0], 1, true), [1.0, 1.0, 2.0, 2.0]);
    }

    #[test]
    fn la_imagen_cabe_y_tiene_los_lados_pares() {
        assert_eq!(image_size(3456, 2234, MAX_WIDTH), (2560, 1654));
        assert_eq!(image_size(1920, 1080, MAX_WIDTH), (1920, 1080));
        assert_eq!(image_size(1367, 769, MAX_WIDTH_CPU), (1366, 768));
    }
}
