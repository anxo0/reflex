//! Decodificador H.264 de Windows (Media Foundation).
//!
//! OpenH264 está pensado para videoconferencia y no decodifica bien todo lo que usa
//! el codificador del iPhone en perfil High: no da error, pero lo que se mueve sale
//! con estelas y copias. El decodificador H.264 que trae Windows es conforme al
//! estándar completo, usa todos los núcleos y es el mismo enfoque de UxPlay y de las
//! apps de Apple (el decodificador del sistema en vez de uno propio). Se pide en
//! modo de baja latencia para que no retenga fotogramas y, si la tarjeta gráfica
//! puede, decodifica ella (Direct3D 11): un Mac manda 4K y por software no da abasto.

use std::mem::ManuallyDrop;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE, SIZE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11Multithread,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFTransform, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFOffset, MFSTARTUP_NOSOCKET, MFStartup,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoArea, MFVideoFormat_H264, MFVideoFormat_I420, MFVideoFormat_IYUV,
    MFVideoFormat_NV12, MFVideoFormat_YV12, MFVideoInterlace_Progressive, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_SA_D3D11_AWARE, MF_VERSION,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::{GUID, Interface as _};

use crate::h264::{Frame, VideoDecoder};

/// CLSID_CMSH264DecoderMFT (no viene en el crate `windows`).
const CLSID_MS_H264_DECODER: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);

/// Estado devuelto cuando Media Foundation falla sin dar imagen (fuera del rango de
/// los estados de OpenH264, para no confundirlo con ellos).
pub const MF_DECODE_ERROR: i64 = 1 << 32;

/// Pone en marcha Media Foundation. Hay que llamarlo antes que a nada suyo: los Windows N
/// no la traen y Reflex Desk la carga al usarla (`build.rs`), así que sin mirarlo se caería.
pub fn start() -> Result<()> {
    let dll: Vec<u16> = "mfplat.dll\0".encode_utf16().collect();
    // `REFLEX_SIN_MF=1`: como si no estuviera, para las pruebas.
    let hidden = cfg!(debug_assertions) && std::env::var_os("REFLEX_SIN_MF").is_some();
    if hidden || unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(dll.as_ptr()) }.is_null() {
        bail!("este Windows no trae Media Foundation");
    }
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.context("Media Foundation no está disponible")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    /// Y, U, V planos (I420 / IYUV).
    I420,
    /// Y, V, U planos.
    Yv12,
    /// Y plano y UV entrelazados.
    Nv12,
}

pub struct MfDecoder {
    mft: IMFTransform,
    /// Dispositivo de la tarjeta gráfica, si decodifica ella. Tiene que vivir tanto
    /// como el decodificador.
    gpu: Option<(ID3D11Device, IMFDXGIDeviceManager)>,
    layout: Layout,
    /// Tamaño del búfer de salida (puede incluir relleno) y paso de línea de luma.
    frame_size: (usize, usize),
    stride: usize,
    /// Zona visible dentro del búfer: (x, y, ancho, alto).
    crop: (usize, usize, usize, usize),
    out_buffer_size: u32,
    provides_samples: bool,
    /// Muestra de salida reutilizada cuando la memoria la pone quien llama.
    out_sample: Option<IMFSample>,
    time: i64,
    /// Última imagen en I420 compacto, a la que apunta el `Frame` devuelto, y su
    /// tamaño (puede no ser el de `crop` si el formato cambió después de copiarla).
    planes: Vec<u8>,
    planes_size: (usize, usize),
    errors: u32,
}

// El decodificador se crea y se usa en el mismo hilo (COM en modo multihilo).
unsafe impl Send for MfDecoder {}

impl MfDecoder {
    /// `hardware`: decodificar en la tarjeta gráfica (falla si no puede).
    pub fn new(hardware: bool) -> Result<Self> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                hr.ok().context("no se pudo iniciar COM")?;
            }
            start()?;
            let mft: IMFTransform =
                CoCreateInstance(&CLSID_MS_H264_DECODER, None, CLSCTX_INPROC_SERVER).context("no hay decodificador H.264 de Windows")?;
            let attrs = mft.GetAttributes()?;
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            let gpu = if hardware {
                if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                    bail!("el decodificador no admite Direct3D 11");
                }
                let gpu = gpu_device()?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.1.as_raw() as usize)
                    .context("la tarjeta gráfica no puede decodificar H.264")?;
                Some(gpu)
            } else {
                None
            };
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &input, 0).context("el decodificador de Windows no acepta H.264")?;

            let mut dec = Self {
                mft,
                gpu,
                layout: Layout::I420,
                frame_size: (0, 0),
                stride: 0,
                crop: (0, 0, 0, 0),
                out_buffer_size: 0,
                provides_samples: false,
                out_sample: None,
                time: 0,
                planes: Vec::new(),
                planes_size: (0, 0),
                errors: 0,
            };
            dec.select_output()?;
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(dec)
        }
    }

    /// Elige el formato de salida (I420 si lo hay) y lee tamaño, paso y recorte.
    unsafe fn select_output(&mut self) -> Result<()> {
        unsafe {
            let mut best: Option<(u8, IMFMediaType, Layout)> = None;
            for i in 0.. {
                let Ok(t) = self.mft.GetOutputAvailableType(0, i) else { break };
                let Ok(sub) = t.GetGUID(&MF_MT_SUBTYPE) else { continue };
                let cand = if sub == MFVideoFormat_I420 {
                    Some((0, Layout::I420))
                } else if sub == MFVideoFormat_IYUV {
                    Some((1, Layout::I420))
                } else if sub == MFVideoFormat_YV12 {
                    Some((2, Layout::Yv12))
                } else if sub == MFVideoFormat_NV12 {
                    Some((3, Layout::Nv12))
                } else {
                    None
                };
                if let Some((rank, layout)) = cand
                    && best.as_ref().is_none_or(|(r, _, _)| rank < *r)
                {
                    best = Some((rank, t, layout));
                }
            }
            let Some((_, t, layout)) = best else { bail!("el decodificador de Windows no ofrece un formato YUV conocido") };
            self.mft.SetOutputType(0, &t, 0)?;
            self.layout = layout;

            let current = self.mft.GetOutputCurrentType(0)?;
            let packed = current.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = ((packed >> 32) as usize, (packed & 0xffff_ffff) as usize);
            self.frame_size = (w, h);
            self.stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| (s as i32).unsigned_abs() as usize).unwrap_or(w).max(w);
            self.crop = (0, 0, w, h);
            let mut area = MFVideoArea { OffsetX: MFOffset::default(), OffsetY: MFOffset::default(), Area: SIZE::default() };
            let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), std::mem::size_of::<MFVideoArea>());
            if current.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
                let (x, y) = (area.OffsetX.value.max(0) as usize, area.OffsetY.value.max(0) as usize);
                let (cw, ch) = (area.Area.cx.max(0) as usize, area.Area.cy.max(0) as usize);
                if cw > 0 && ch > 0 && x + cw <= w && y + ch <= h {
                    self.crop = (x, y, cw, ch);
                }
            }
            let info = self.mft.GetOutputStreamInfo(0)?;
            self.out_buffer_size = info.cbSize;
            self.provides_samples = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
            self.out_sample = None;
            Ok(())
        }
    }

    pub fn is_hardware(&self) -> bool {
        self.gpu.is_some()
    }

    unsafe fn input_sample(&mut self, data: &[u8]) -> Result<IMFSample> {
        unsafe {
            let sample = MFCreateSample()?;
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.time)?;
            self.time += 166_667; // unidades de 100 ns; solo tiene que crecer
            Ok(sample)
        }
    }

    /// Saca todas las imágenes listas. Devuelve si se obtuvo alguna.
    unsafe fn drain(&mut self) -> Result<bool> {
        unsafe {
            let mut got = false;
            loop {
                if !self.provides_samples {
                    match &self.out_sample {
                        // Se reutiliza vacía: con datos de la vez anterior el decodificador falla.
                        Some(s) => s.GetBufferByIndex(0)?.SetCurrentLength(0)?,
                        None => {
                            let s = MFCreateSample()?;
                            s.AddBuffer(&MFCreateMemoryBuffer(self.out_buffer_size.max(1))?)?;
                            self.out_sample = Some(s);
                        }
                    }
                }
                let out = if self.provides_samples { None } else { self.out_sample.clone() };
                let mut odb = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(out), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut odb, &mut status);
                let sample = ManuallyDrop::take(&mut odb[0].pSample);
                drop(ManuallyDrop::take(&mut odb[0].pEvents));
                match r {
                    Ok(()) => {
                        if let Some(s) = sample {
                            self.copy_planes(&s)?;
                            got = true;
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(got),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.select_output()?,
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }

    /// Copia la zona visible a I420 compacto en `self.planes`.
    unsafe fn copy_planes(&mut self, sample: &IMFSample) -> Result<()> {
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            // Con IMF2DBuffer se sabe el paso real de las líneas; si no, el del tipo.
            if let Ok(b2d) = buffer.cast::<IMF2DBuffer>() {
                let mut ptr = std::ptr::null_mut();
                let mut pitch = 0i32;
                b2d.Lock2D(&mut ptr, &mut pitch)?;
                if pitch > 0 {
                    self.stride = pitch as usize;
                    // Un búfer 2D ocupa al menos `pitch` por cada línea de los planos.
                    let r = self.copy_from(std::slice::from_raw_parts(ptr, self.min_len()));
                    b2d.Unlock2D()?;
                    return r;
                }
                b2d.Unlock2D()?;
            }
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(ptr, len as usize);
            let r = self.copy_from(data);
            buffer.Unlock()?;
            r
        }
    }

    /// Bytes que ocupa una imagen con el paso y tamaño actuales.
    fn min_len(&self) -> usize {
        let (stride, fh) = (self.stride, self.frame_size.1);
        match self.layout {
            Layout::I420 | Layout::Yv12 => stride * fh + 2 * (stride / 2) * fh.div_ceil(2),
            Layout::Nv12 => stride * fh + stride * fh.div_ceil(2),
        }
    }

    fn copy_from(&mut self, data: &[u8]) -> Result<()> {
        let (_, fh) = self.frame_size;
        let stride = self.stride;
        let (x, y, w, h) = self.crop;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let luma = stride * fh;
        let needed = self.min_len();
        if data.len() < needed || w == 0 || h == 0 {
            bail!("imagen de {} bytes, se esperaban {needed} ({:?} {}x{fh}, paso {stride})", data.len(), self.layout, self.frame_size.0);
        }
        self.planes.resize(w * h + 2 * cw * ch, 0);
        self.planes_size = (w, h);
        let (yp, rest) = self.planes.split_at_mut(w * h);
        let (up, vp) = rest.split_at_mut(cw * ch);
        for r in 0..h {
            let src = (y + r) * stride + x;
            yp[r * w..(r + 1) * w].copy_from_slice(&data[src..src + w]);
        }
        let (cx, cy) = (x / 2, y / 2);
        match self.layout {
            Layout::I420 | Layout::Yv12 => {
                let cstride = stride / 2;
                let (first, second) = (luma, luma + cstride * fh.div_ceil(2));
                let (u_off, v_off) = if self.layout == Layout::I420 { (first, second) } else { (second, first) };
                for r in 0..ch {
                    let row = (cy + r) * cstride + cx;
                    up[r * cw..(r + 1) * cw].copy_from_slice(&data[u_off + row..u_off + row + cw]);
                    vp[r * cw..(r + 1) * cw].copy_from_slice(&data[v_off + row..v_off + row + cw]);
                }
            }
            Layout::Nv12 => {
                for r in 0..ch {
                    let row = luma + (cy + r) * stride + cx * 2;
                    for c in 0..cw {
                        up[r * cw + c] = data[row + 2 * c];
                        vp[r * cw + c] = data[row + 2 * c + 1];
                    }
                }
            }
        }
        Ok(())
    }

    fn frame(&self) -> Frame<'_> {
        let (w, h) = self.planes_size;
        let cw = w.div_ceil(2);
        let (y, rest) = self.planes.split_at(w * h);
        let (u, v) = rest.split_at(cw * h.div_ceil(2));
        Frame { width: w, height: h, y, u, v, strides: (w, cw, cw) }
    }
}

impl Drop for MfDecoder {
    fn drop(&mut self) {
        // El decodificador suelta el dispositivo antes de que se destruya.
        if self.gpu.is_some() {
            unsafe {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            }
        }
    }
}

/// Dispositivo Direct3D 11 con vídeo y su gestor para Media Foundation.
unsafe fn gpu_device() -> Result<(ID3D11Device, IMFDXGIDeviceManager)> {
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .context("no hay tarjeta gráfica con Direct3D 11 y vídeo")?;
        let device = device.context("Direct3D 11 no devolvió dispositivo")?;
        // Media Foundation lo usa desde sus propios hilos.
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let mut token = 0u32;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.context("Media Foundation no devolvió gestor de dispositivo")?;
        manager.ResetDevice(&device, token)?;
        Ok((device, manager))
    }
}

impl VideoDecoder for MfDecoder {
    fn decode(&mut self, data: &[u8]) -> (i64, Option<Frame<'_>>) {
        let result = unsafe {
            (|| -> Result<bool> {
                let sample = self.input_sample(data)?;
                let mut got = false;
                if let Err(e) = self.mft.ProcessInput(0, &sample, 0) {
                    if e.code() != MF_E_NOTACCEPTING {
                        return Err(e.into());
                    }
                    // Lleno: se vacía y se vuelve a intentar.
                    got |= self.drain()?;
                    self.mft.ProcessInput(0, &sample, 0)?;
                }
                got |= self.drain()?;
                Ok(got)
            })()
        };
        match result {
            Ok(true) => (0, Some(self.frame())),
            Ok(false) => (0, None),
            Err(e) => {
                self.errors += 1;
                if self.errors <= 3 || self.errors.is_multiple_of(100) {
                    crate::logs::log(format!("Vídeo: el decodificador de Windows falló: {e:#}"));
                }
                (MF_DECODE_ERROR, None)
            }
        }
    }

    fn name(&self) -> &'static str {
        if self.is_hardware() { "Windows (Media Foundation, tarjeta gráfica)" } else { "Windows (Media Foundation, procesador)" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h264::H264Decoder;

    fn planes(f: &Frame) -> (usize, usize, Vec<u8>) {
        let (w, h) = (f.width, f.height);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = Vec::with_capacity(w * h * 3 / 2);
        for r in 0..h {
            out.extend_from_slice(&f.y[r * f.strides.0..r * f.strides.0 + w]);
        }
        for (p, s) in [(f.u, f.strides.1), (f.v, f.strides.2)] {
            for r in 0..ch {
                out.extend_from_slice(&p[r * s..r * s + cw]);
            }
        }
        (w, h, out)
    }

    /// H.264 es exacto al bit: con un flujo conforme, Media Foundation y OpenH264 tienen
    /// que dar las mismas imágenes, también con un ancho que no es múltiplo de 16 (el
    /// iPhone manda 998 o 994) y sin retener fotogramas.
    #[test]
    fn matches_openh264_bit_exact() {
        compare(false);
    }

    /// Igual, decodificando en la tarjeta gráfica (si el equipo no tiene, no se prueba).
    #[test]
    fn matches_openh264_bit_exact_on_gpu() {
        if MfDecoder::new(true).is_err() {
            eprintln!("sin decodificación por tarjeta gráfica en este equipo");
            return;
        }
        compare(true);
    }

    /// El iPhone cambia de tamaño al girar o al poner un vídeo a pantalla completa:
    /// llega una configuración nueva y las imágenes tienen que salir con el tamaño nuevo.
    #[test]
    fn follows_a_size_change() {
        for hardware in [false, true] {
            let Ok(mut mf) = MfDecoder::new(hardware) else { continue };
            for (w, h) in [(498, 1080), (1080, 498), (498, 1080)] {
                let mut encoder = openh264::encoder::Encoder::new().unwrap();
                let mut last = None;
                for i in 0..6usize {
                    let rgb: Vec<u8> = (0..w * h).flat_map(|p| [(p % w + i * 8) as u8, (p / w) as u8, 90]).collect();
                    let yuv = openh264::formats::YUVBuffer::from_rgb8_source(openh264::formats::RgbSliceU8::new(&rgb, (w, h)));
                    let bits = encoder.encode(&yuv).unwrap().to_vec();
                    if let (_, Some(f)) = mf.decode(&bits) {
                        last = Some((f.width, f.height));
                        assert_eq!(f.y.len(), f.width * f.height);
                    }
                }
                assert_eq!(last, Some((w, h)), "{}: tras cambiar a {w}x{h}", mf.name());
            }
        }
    }

    fn compare(hardware: bool) {
        use openh264::encoder::Encoder;
        use openh264::formats::{RgbSliceU8, YUVBuffer};

        let (w, h) = (998, 540);
        let mut encoder = Encoder::new().unwrap();
        let mut mf = MfDecoder::new(hardware).unwrap();
        let mut oh = H264Decoder::new().unwrap();
        let mut compared = 0;
        for i in 0..30 {
            let rgb: Vec<u8> =
                (0..w * h).flat_map(|p| [((p % w) * 3 + i * 9) as u8, ((p / w) * 2 + i * 5) as u8, ((p % w + p / w) ^ (i * 17)) as u8]).collect();
            let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (w, h)));
            let bits = encoder.encode(&yuv).unwrap().to_vec();
            if bits.is_empty() {
                continue; // el control de tasa se saltó este fotograma
            }
            let a = mf.decode(&bits).1.map(|f| planes(&f));
            let b = oh.decode(&bits).1.map(|f| planes(&f));
            let (Some(a), Some(b)) = (a.clone(), b.clone()) else { panic!("fotograma {i}: imagen MF {} OpenH264 {} ({} bytes)", a.is_some(), b.is_some(), bits.len()) };
            assert_eq!((a.0, a.1), (w, h), "tamaño de Media Foundation");
            assert_eq!((a.0, a.1), (b.0, b.1));
            assert!(a.2 == b.2, "fotograma {i}: las imágenes difieren");
            compared += 1;
        }
        assert!(compared >= 20, "solo {compared} fotogramas");
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::h264::H264Decoder;

    /// `cargo test --release bench_mf -- --ignored --nocapture` (con `BENCH_SIZE=4k`, a 3840x2160)
    #[test]
    #[ignore]
    fn bench_mf() {
        use openh264::encoder::{Encoder, EncoderConfig};
        use openh264::formats::{RgbSliceU8, YUVBuffer};
        let (w, h) = match std::env::var("BENCH_SIZE").as_deref() {
            Ok("4k") => (3840, 2160),
            _ => (998, 2160),
        };
        let cfg = EncoderConfig::new().bitrate(openh264::encoder::BitRate::from_bps(15_000_000));
        let mut encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), cfg).unwrap();
        let mut frames = Vec::new();
        for i in 0..90usize {
            let rgb: Vec<u8> = (0..w * h).flat_map(|p| { let (x, y) = (p % w, p / w); [(x / 2 + i * 6) as u8, (y / 8 + i * 3) as u8, if (x / 64 + (y + i * 20) / 64) % 2 == 0 { 40 } else { 200 }] }).collect();
            let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (w, h)));
            let bits = encoder.encode(&yuv).unwrap().to_vec();
            if !bits.is_empty() {
                frames.push(bits);
            }
        }
        let mut times = Vec::new();
        for hw in [false, true] {
            let Ok(mut mf) = MfDecoder::new(hw) else { continue };
            let t = std::time::Instant::now();
            let n = frames.iter().filter(|f| mf.decode(f).1.is_some()).count();
            times.push(format!("{} {:.2} ms/fot ({n})", mf.name(), t.elapsed().as_secs_f64() * 1000.0 / frames.len() as f64));
        }
        let mut oh = H264Decoder::new().unwrap();
        let t = std::time::Instant::now();
        let m = frames.iter().filter(|f| oh.decode(f).1.is_some()).count();
        let b = t.elapsed().as_secs_f64() * 1000.0 / frames.len() as f64;
        let mb: usize = frames.iter().map(Vec::len).sum();
        eprintln!("{} fotogramas, {:.1} MB: {}, OpenH264 {b:.2} ms/fot ({m})", frames.len(), mb as f64 / 1e6, times.join(", "));
    }
}
