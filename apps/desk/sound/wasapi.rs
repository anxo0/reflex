//! Salida de sonido de Windows con la cola más corta que se deje. cpal llena siempre el
//! búfer entero (22 ms donde Windows sirve cada 10); aquí se guarda un periodo y un poco
//! más, y si el equipo no llega a tiempo, se alarga. Si algo no cuadra, se usa cpal.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use anyhow::{Context as _, Result, anyhow, bail};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForSingleObject};
use windows::core::{GUID, w};

use crate::logs::log;

/// Con periodos más cortos, un equipo cargado puede no llegar.
const MIN_PERIOD_MS: u32 = 5;
const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// El periodo de Windows: el más corto que admite sin bajar de [`MIN_PERIOD_MS`].
fn pick_period(rate: u32, default: u32, step: u32, min: u32) -> u32 {
    let step = step.max(1);
    (rate * MIN_PERIOD_MS / 1000).max(min).div_ceil(step).saturating_mul(step).min(default)
}

/// Lo que se guarda en la salida: un periodo y cuarto, y más cada vez que se ha vaciado.
fn queue_len(period: u32, empties: u32, buffer: u32) -> u32 {
    (period + period / 4 * (1 + empties)).min(buffer)
}

/// Los hilos del sonido trabajan muy poco, pero no pueden esperar a que acaben los demás.
pub fn hurry() {
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
}

pub struct Output {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// El dispositivo donde suena.
    id: String,
}

impl Output {
    /// Abre la salida por defecto y llama a `fill` con cada trozo que haya que sonar, en
    /// tramas de `channels`. Devuelve también la frecuencia y los canales.
    pub fn start(fill: impl FnMut(&mut [f32], u32, usize) + Send + 'static, broken: Arc<AtomicBool>) -> Result<(Self, u32, usize)> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let s = stop.clone();
        let thread = thread::Builder::new().name("desk-sonido-salida".into()).spawn(move || {
            let mut fill = fill;
            let ready = unsafe { Device::open() }.map(|d| {
                let _ = tx.send(Ok((d.id.clone(), d.rate, d.channels, d.period)));
                d
            });
            match ready {
                Ok(d) => {
                    if let Err(e) = unsafe { d.run(&s, &mut fill) } {
                        log(format!("Sonido: error en la reproducción: {e:#}"));
                        broken.store(true, Ordering::Relaxed);
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })?;
        let (id, rate, channels, period) = rx.recv().map_err(|_| anyhow!("el hilo de la salida no arranca"))??;
        log(format!("Sonido: salida cada {:.1} ms", period as f64 * 1000.0 / rate as f64));
        Ok((Self { stop, thread: Some(thread), id }, rate, channels))
    }

    /// `true` si la salida por defecto ya es otra. Tarda alrededor de un milisegundo.
    pub fn moved(&self) -> bool {
        unsafe { default_device() }.map_or(true, |(_, id)| id != self.id)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe fn default_device() -> Result<(IMMDevice, String)> {
    unsafe {
        // Si el hilo ya lo tenía en otro modo, también vale.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = e.GetDefaultAudioEndpoint(eRender, eConsole).context("no hay salida de audio en el PC")?;
        let id = device.GetId()?;
        let text = id.to_string();
        CoTaskMemFree(Some(id.0 as _));
        Ok((device, text?))
    }
}

struct Device {
    id: String,
    client: IAudioClient3,
    render: IAudioRenderClient,
    event: Event,
    rate: u32,
    channels: usize,
    period: u32,
    buffer: u32,
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Format(*mut WAVEFORMATEX);
impl Drop for Format {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as _)) }
    }
}

impl Device {
    unsafe fn open() -> Result<Self> {
        unsafe {
            let (device, id) = default_device()?;
            let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
            let format = Format(client.GetMixFormat()?);
            let f = format.0.read_unaligned();
            let (tag, bits, extra) = (f.wFormatTag, f.wBitsPerSample, f.cbSize);
            // El tipo de muestra va a 24 bytes del principio en el formato ampliado.
            let float = tag == 3 || (tag == 0xFFFE && extra >= 22 && (format.0 as *const u8).add(24).cast::<GUID>().read_unaligned() == FLOAT);
            let (rate, channels) = (f.nSamplesPerSec, f.nChannels as usize);
            if !float || bits != 32 || channels == 0 {
                bail!("formato de mezcla inesperado ({tag}, {bits} bits)");
            }
            let (mut default, mut step, mut min, mut max) = (0, 0, 0, 0);
            client.GetSharedModeEnginePeriod(format.0, &mut default, &mut step, &mut min, &mut max)?;
            let period = pick_period(rate, default, step, min);
            client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, format.0, None)?;
            let event = Event(CreateEventW(None, false, false, None)?);
            client.SetEventHandle(event.0)?;
            let buffer = client.GetBufferSize()?;
            let render = client.GetService()?;
            Ok(Self { id, client, render, event, rate, channels, period, buffer })
        }
    }

    unsafe fn run(&self, stop: &AtomicBool, fill: &mut impl FnMut(&mut [f32], u32, usize)) -> Result<()> {
        unsafe {
            let mut task = 0;
            let boost = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task).ok();
            let result = self.serve(stop, fill);
            let _ = self.client.Stop();
            if let Some(h) = boost {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
            result
        }
    }

    unsafe fn serve(&self, stop: &AtomicBool, fill: &mut impl FnMut(&mut [f32], u32, usize)) -> Result<()> {
        let (mut empties, mut started, mut missed) = (0, false, 0);
        while !stop.load(Ordering::Relaxed) {
            unsafe {
                let queued = self.client.GetCurrentPadding()?;
                if started && queued == 0 && empties < 4 {
                    empties += 1;
                }
                let n = queue_len(self.period, empties, self.buffer).saturating_sub(queued);
                if n > 0 {
                    let p = self.render.GetBuffer(n)?;
                    let out = std::slice::from_raw_parts_mut(p.cast::<f32>(), n as usize * self.channels);
                    fill(out, self.rate, self.channels);
                    self.render.ReleaseBuffer(n, 0)?;
                }
                if !started {
                    self.client.Start()?;
                    started = true;
                }
                // Sin avisos durante un rato: el dispositivo ya no responde.
                missed = if WaitForSingleObject(self.event.0, 200) == WAIT_OBJECT_0 { 0 } else { missed + 1 };
            }
            if missed > 10 {
                bail!("el dispositivo no pide sonido");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodo_y_cola() {
        assert_eq!(pick_period(48_000, 480, 480, 480), 480, "solo admite 10 ms");
        assert_eq!(pick_period(48_000, 480, 128, 128), 256);
        assert_eq!(pick_period(44_100, 441, 32, 128), 224);
        assert_eq!(pick_period(48_000, 480, 0, 0), 240);
        assert_eq!(queue_len(480, 0, 1056), 600);
        assert_eq!(queue_len(480, 4, 1056), 1056);
    }

    /// Mide la salida de este equipo con silencio: cuánto guarda y si llega a vaciarse.
    #[test]
    #[ignore]
    fn mide_la_salida_en_silencio() {
        let d = unsafe { Device::open() }.unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let timer = thread::spawn(move || {
            thread::sleep(std::time::Duration::from_secs(20));
            s.store(true, Ordering::Relaxed);
        });
        let (mut n, mut most, mut late, mut last) = (0u32, 0f64, 0, std::time::Instant::now());
        let clock: IAudioClock = unsafe { d.client.GetService() }.unwrap();
        let freq = unsafe { clock.GetFrequency() }.unwrap() as f64;
        let (mut written, mut ahead) = (0f64, 0f64);
        unsafe {
            d.run(&stop, &mut |out: &mut [f32], rate, channels| {
                out.fill(0.0);
                let gap = last.elapsed().as_secs_f64() * 1000.0;
                last = std::time::Instant::now();
                if n > 5 {
                    most = most.max(gap);
                    late += (gap > d.period as f64 * 1250.0 / rate as f64) as u32;
                }
                n += 1;
                written += (out.len() / channels) as f64 / rate as f64;
                let mut pos = 0;
                let _ = clock.GetPosition(&mut pos, None);
                ahead += written - pos as f64 / freq;
            })
        }
        .unwrap();
        timer.join().unwrap();
        println!("periodo {} de {} Hz, búfer {}, {n} avisos, el más tardío {most:.1} ms, tarde {late}, escrito por delante de lo sonado {:.1} ms", d.period, d.rate, d.buffer, ahead / n as f64 * 1000.0);
    }
}
