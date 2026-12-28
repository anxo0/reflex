//! The video stream. Windows asks for samples, and a thread of the stream answers each request when it is time.
// De Lenny (GPL-3.0, https://github.com/spizganed/Lenny), adaptado: ver lib.rs.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_UNEXPECTED, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::core::{GUID, IUnknown, Interface, Ref, Result, implement};

use crate::guard;
use crate::memory::Mapping;
use crate::shared::{self, Format, Target};
use crate::source::{events, media_type};

/// More open requests than this are a mistake of the caller.
const REQUESTS: usize = 64;
/// Samples that apps may hold at the same time.
const SAMPLES: u32 = 10;

#[implement(IMFMediaStream2)]
pub struct Stream {
    descriptor: IMFStreamDescriptor,
    pub attributes: IMFAttributes,
    shared: Arc<Shared>,
    /// SID de quien creó la cámara.
    owner: String,
}

/// What the thread also needs.
struct Shared {
    queue: IMFMediaEventQueue,
    state: Mutex<State>,
    changed: Condvar,
}

// SAFETY: the objects of Media Foundation in here may be used from every thread, and the rest has a lock.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

struct State {
    /// Number of the current run. A thread of another run ends itself.
    run: u64,
    running: bool,
    shutdown: bool,
    format: Format,
    /// The tokens of the requests.
    requests: VecDeque<Option<IUnknown>>,
    /// Windows wants the way back to the source. The shutdown breaks this circle.
    source: Option<IMFMediaSource>,
}

impl Stream {
    pub fn new(descriptor: IMFStreamDescriptor, attributes: IMFAttributes, format: Format, owner: String) -> Result<Self> {
        let state = State {
            run: 0,
            running: false,
            shutdown: false,
            format,
            requests: VecDeque::with_capacity(REQUESTS),
            source: None,
        };
        let queue = unsafe { MFCreateEventQueue()? };
        let shared = Arc::new(Shared { queue, state: Mutex::new(state), changed: Condvar::new() });
        Ok(Self { descriptor, attributes, shared, owner })
    }

    pub fn set_source(&self, source: IMFMediaSource) {
        self.shared.lock().source = Some(source);
    }

    pub fn event(&self, kind: MF_EVENT_TYPE) -> Result<()> {
        let time = PROPVARIANT::from(unsafe { MFGetSystemTime() });
        unsafe { self.shared.queue.QueueEventParamVar(kind.0 as u32, &GUID::zeroed(), S_OK, &time) }
    }

    pub fn start(&self, format: Format) -> Result<()> {
        // The preparation is not under the lock, so a slow start never holds a request.
        let allocator: IMFVideoSampleAllocatorEx = unsafe {
            let mut out = std::ptr::null_mut();
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut out)?;
            IMFVideoSampleAllocatorEx::from_raw(out)
        };
        unsafe { allocator.InitializeSampleAllocator(SAMPLES, &media_type(format)?)? };

        let mut state = self.shared.live()?;
        let run = state.run + 1;
        let worker = Worker { shared: self.shared.clone(), run, format, allocator, owner: self.owner.clone() };
        std::thread::Builder::new().name("reflex-webcam".into()).spawn(move || worker.work())?;
        state.requests.clear();
        (state.run, state.running, state.format) = (run, true, format);
        self.shared.changed.notify_all();
        Ok(())
    }

    /// False if it did not run.
    pub fn stop(&self) -> bool {
        self.shared.lock().stop(&self.shared.changed)
    }

    pub fn shutdown(&self) {
        let source = {
            let mut state = self.shared.lock();
            state.stop(&self.shared.changed);
            state.shutdown = true;
            state.source.take()
        };
        // Not under the lock: it can be the last reference.
        drop(source);
        let _ = unsafe { self.shared.queue.Shutdown() };
    }
}

impl State {
    fn stop(&mut self, changed: &Condvar) -> bool {
        self.run += 1;
        self.requests.clear();
        changed.notify_all();
        std::mem::replace(&mut self.running, false)
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state, or an error after the shutdown.
    fn live(&self) -> Result<MutexGuard<'_, State>> {
        let state = self.lock();
        if state.shutdown { Err(MF_E_SHUTDOWN.into()) } else { Ok(state) }
    }
}

events!(Stream_Impl, this => this.shared.queue);

impl IMFMediaStream_Impl for Stream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        self.shared.live()?.source.clone().ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        drop(self.shared.live()?);
        Ok(self.descriptor.clone())
    }

    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        guard(|| {
            let mut state = self.shared.live()?;
            if !state.running {
                return Err(MF_E_MEDIA_SOURCE_WRONGSTATE.into());
            }
            if state.requests.len() == REQUESTS {
                return Err(MF_E_NOTACCEPTING.into());
            }
            state.requests.push_back(token.cloned());
            self.shared.changed.notify_all();
            Ok(())
        })
    }
}

impl IMFMediaStream2_Impl for Stream_Impl {
    fn SetStreamState(&self, value: MF_STREAM_STATE) -> Result<()> {
        guard(|| {
            let (running, format) = {
                let state = self.shared.live()?;
                (state.running, state.format)
            };
            match value {
                MF_STREAM_STATE_RUNNING if running => Ok(()),
                MF_STREAM_STATE_RUNNING => self.start(format),
                MF_STREAM_STATE_STOPPED => {
                    self.stop();
                    Ok(())
                }
                _ => Err(MF_E_INVALID_STATE_TRANSITION.into()),
            }
        })
    }

    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        let running = self.shared.live()?.running;
        Ok(if running { MF_STREAM_STATE_RUNNING } else { MF_STREAM_STATE_STOPPED })
    }
}

/// The thread of one run.
struct Worker {
    shared: Arc<Shared>,
    run: u64,
    format: Format,
    allocator: IMFVideoSampleAllocatorEx,
    owner: String,
}

// SAFETY: as for `Shared`.
unsafe impl Send for Worker {}

impl Worker {
    fn work(self) {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if let Err(e) = guard(|| self.answer()) {
            let queue = &self.shared.queue;
            let _ = unsafe {
                queue.QueueEventParamVar(MEError.0 as u32, &GUID::zeroed(), e.code(), &PROPVARIANT::default())
            };
        }
        let _ = unsafe { self.allocator.UninitializeSampleAllocator() };
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
    }

    fn answer(&self) -> Result<()> {
        let Format { w, h, fps } = self.format;
        let interval = Duration::from_secs(1) / fps;
        let memory = Mapping::create(&self.owner);
        if let Some(memory) = &memory {
            memory.start(self.format, now());
        }
        let done = self.serve(memory.as_ref(), (w, h), interval);
        // Si ya hay otra vuelta en marcha, la señal de vida es suya.
        if let Some(memory) = memory.filter(|_| !self.shared.lock().running) {
            memory.end();
        }
        done
    }

    fn serve(&self, memory: Option<&Mapping>, (w, h): (u32, u32), interval: Duration) -> Result<()> {
        // La tapa solo se dibuja si hace falta, y una vez.
        let mut lid: Option<Vec<u8>> = None;
        let (mut last, mut sent) = (0, Instant::now() - interval);
        loop {
            {
                let state = self.shared.lock();
                if state.run != self.run {
                    return Ok(());
                }
                if let Some(memory) = memory {
                    memory.alive(now());
                }
                if state.requests.is_empty() {
                    drop(self.shared.changed.wait_timeout(state, Duration::from_millis(250)));
                    continue;
                }
            }
            // Una imagen nueva sale en cuanto llega, sin pasar de lo que pidió el programa. Si se retrasa, se repite la
            // anterior, para que quien mira no se quede esperando.
            let age = sent.elapsed();
            if age < interval * 3 / 4 {
                std::thread::sleep(interval * 3 / 4 - age);
                continue;
            }
            let newest = memory.and_then(|m| m.newest(w, h, now()));
            if age < interval * 3 / 2 && newest.is_some_and(|n| n == last) || newest.is_none() && age < interval {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            let sample = match unsafe { self.allocator.AllocateSample() } {
                Ok(sample) => sample,
                // Las apps tienen todas las imágenes en uso.
                Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let good = self.fill(&sample, |target| match (memory, newest) {
                (Some(memory), Some(n)) => memory.read(n, w, h, target),
                _ => {
                    let (w, h) = (w as usize, h as usize);
                    let lid = lid.get_or_insert_with(|| {
                        let mut lid = vec![0; w * h * 3 / 2];
                        let (y, uv) = lid.split_at_mut(w * h);
                        shared::lid(w, h, y, uv);
                        lid
                    });
                    let (y, uv) = lid.split_at(w * h);
                    for (from, to) in [(y, target.y), (uv, target.uv)] {
                        for (from, to) in from.chunks_exact(w).zip(to.chunks_mut(target.stride)) {
                            to[..w].copy_from_slice(from);
                        }
                    }
                    true
                }
            })?;
            if !good {
                continue; // la app estaba escribiendo ahí: ya hay otra más nueva
            }

            let mut state = self.shared.lock();
            if state.run != self.run {
                return Ok(());
            }
            let Some(token) = state.requests.pop_front() else { continue };
            unsafe {
                sample.SetSampleTime(MFGetSystemTime())?;
                sample.SetSampleDuration((interval.as_nanos() / 100) as i64)?;
                match token {
                    Some(token) => sample.SetUnknown(&MFSampleExtension_Token, &token)?,
                    // La muestra es reutilizada.
                    None => drop(sample.DeleteItem(&MFSampleExtension_Token)),
                }
                self.shared.queue.QueueEventParamUnk(MEMediaSample.0 as u32, &GUID::zeroed(), S_OK, &sample)?;
            }
            last = newest.unwrap_or(0);
            sent = Instant::now();
        }
    }

    /// Deja a `draw` rellenar la imagen de la muestra. Devuelve lo que diga `draw`.
    fn fill(&self, sample: &IMFSample, draw: impl FnOnce(Target) -> bool) -> Result<bool> {
        let (w, h) = (self.format.w as usize, self.format.h as usize);
        unsafe {
            let buffer = sample.GetBufferByIndex(0)?;
            let picture: IMF2DBuffer2 = buffer.cast()?;
            let (mut first, mut start) = (std::ptr::null_mut(), std::ptr::null_mut());
            let (mut pitch, mut length) = (0, 0);
            picture.Lock2DSize(MF2DBuffer_LockFlags_Write, &mut first, &mut pitch, &mut start, &mut length)?;
            let stride = usize::try_from(pitch).unwrap_or(0);
            let room = length as usize - (first as usize).saturating_sub(start as usize).min(length as usize);
            let good = !first.is_null() && stride >= w && stride * h * 3 / 2 <= room;
            let drawn = good && {
                let y = std::slice::from_raw_parts_mut(first, stride * h);
                let uv = std::slice::from_raw_parts_mut(first.add(stride * h), stride * h / 2);
                draw(Target { y, uv, stride })
            };
            picture.Unlock2D()?;
            if !good {
                return Err(E_UNEXPECTED.into());
            }
            buffer.SetCurrentLength(picture.GetContiguousLength()?)?;
            Ok(drawn)
        }
    }
}

/// La hora que comparten la app y la DLL.
fn now() -> u64 {
    unsafe { GetTickCount64() }
}
