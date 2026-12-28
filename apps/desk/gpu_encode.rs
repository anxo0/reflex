//! Codificador H.264 de la tarjeta gráfica: NVIDIA con NVENC (`nvenc.rs`), y AMD e Intel
//! por Media Foundation.
//!
//! La imagen no sale de la tarjeta: la textura capturada se pasa a NV12 con el
//! procesador de vídeo de Direct3D y de ahí al codificador. Lo único que llega a la
//! memoria es el H.264. Entra una imagen y sale una, sin que se quede ninguna dentro.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Variant::VARIANT;
use windows::core::Interface as _;

/// Si el codificador no contesta en este tiempo, se da por roto y sigue el procesador.
const STUCK: Duration = Duration::from_millis(500);

pub struct GpuEncoder {
    device: ID3D11Device,
    conv: Converter,
    inner: Inner,
    key: bool,
    pub name: String,
    pub bitrate: u32,
    fps: f32,
    /// Imágenes y bytes desde el último cambio de tasa o fotograma clave.
    since: (u32, usize),
    /// Si se le ha cambiado la tasa desde que se creó, y si la última vez no quiso.
    asked: bool,
    refused: bool,
}

enum Inner {
    Nvenc(crate::nvenc::Nvenc),
    Mf(MfEncoder),
}

impl GpuEncoder {
    /// `src`: tamaño de lo capturado. `out`: tamaño que se envía (lo reduce la tarjeta).
    pub fn new(device: &ID3D11Device, src: (usize, usize), out: (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
        // Los codificadores usan la tarjeta desde sus propios hilos.
        let _ = unsafe { device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true) };
        let nvidia = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? }.VendorId == 0x10de;
        let nvenc = if nvidia {
            crate::nvenc::Nvenc::new(device, out, bitrate, fps).inspect_err(|e| crate::logs::log(format!("Vídeo: {e:#}"))).ok()
        } else {
            None
        };
        let (inner, name) = match nvenc {
            Some(n) => (Inner::Nvenc(n), "NVIDIA NVENC".to_string()),
            None => {
                let m = MfEncoder::new(device, out, bitrate, fps)?;
                let name = m.name.clone();
                (Inner::Mf(m), name)
            }
        };
        let conv = unsafe { Converter::new(device, src, out)? };
        Ok(Self { device: device.clone(), conv, inner, key: true, name, bitrate, fps, since: (0, 0), asked: false, refused: false })
    }

    /// Si sirve para imágenes de esta tarjeta y este tamaño.
    pub fn fits(&self, device: &ID3D11Device, src: (usize, usize)) -> bool {
        self.device == *device && self.conv.src == src
    }

    pub fn force_keyframe(&mut self) {
        self.key = true;
    }

    /// Cambia la tasa sobre la marcha, sin fotograma clave ni corte.
    pub fn set_bitrate(&mut self, bitrate: u32) -> bool {
        let ok = match &mut self.inner {
            Inner::Nvenc(n) => n.set_bitrate(bitrate),
            Inner::Mf(m) => m.set_bitrate(bitrate, bitrate > self.bitrate),
        };
        (self.asked, self.refused) = (true, !ok);
        if ok {
            self.bitrate = bitrate;
            self.since = (0, 0);
        }
        ok
    }

    /// Codifica la textura (BGRA). Devuelve H.264 Annex B: casi siempre una
    /// imagen; ninguna si se queda dentro, y luego las que se deban, en orden.
    pub fn encode(&mut self, texture: &ID3D11Texture2D) -> Result<Vec<Vec<u8>>> {
        let nv12 = unsafe { self.conv.convert(texture) }.context("pasar a NV12")?;
        let key = std::mem::take(&mut self.key);
        let bits = match &mut self.inner {
            Inner::Nvenc(n) => n.encode(&nv12, key).map(|b| vec![b]),
            Inner::Mf(m) => m.encode(&nv12, key),
        }?;
        self.since = if key { (0, 0) } else { (self.since.0 + 1, self.since.1 + bits.iter().map(Vec::len).sum::<usize>()) };
        Ok(bits)
    }

    /// Si no hace caso al cambio de tasa: o lo rechaza, o dice que sí y gasta bastante
    /// más. Recién creado no cuenta: será que la imagen no cabe en menos.
    pub fn ignores_bitrate(&self) -> bool {
        let (n, bytes) = self.since;
        self.refused || self.asked && n >= 20 && bytes as f32 * 8.0 / n as f32 > self.bitrate as f32 / self.fps * 1.5
    }
}

struct MfEncoder {
    mft: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: ICodecAPI,
    _manager: IMFDXGIDeviceManager,
    /// SPS y PPS, por si el codificador no los repite en cada fotograma clave.
    header: Vec<u8>,
    /// Imágenes que el codificador admite, y las que tiene listas para recoger.
    ready: u32,
    outs: u32,
    /// Imágenes que han entrado y aún no han salido.
    inside: u32,
    /// Las que se queda dentro por costumbre: a esas no se las espera.
    lag: u32,
    started: bool,
    out_size: u32,
    provides: bool,
    begin: Instant,
    name: String,
}

// Se crea y se usa en el hilo de vídeo.
unsafe impl Send for GpuEncoder {}

impl MfEncoder {
    fn new(device: &ID3D11Device, out: (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                hr.ok()?;
            }
            crate::mf_h264::start()?;
            let mut last = anyhow!("la tarjeta gráfica no tiene codificador H.264");
            for act in encoders(device)? {
                match Self::open(&act, device, out, bitrate, fps) {
                    Ok(e) => return Ok(e),
                    Err(e) => last = e,
                }
                let _ = act.ShutdownObject();
            }
            Err(last)
        }
    }

    unsafe fn open(act: &IMFActivate, device: &ID3D11Device, out: (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
        unsafe {
            let name = friendly_name(act);
            let mft: IMFTransform = act.ActivateObject().with_context(|| format!("no se pudo abrir {name}"))?;
            let attrs = mft.GetAttributes()?;
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("sin gestor de dispositivo")?;
            manager.ResetDevice(device, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).with_context(|| format!("{name} no acepta la tarjeta"))?;

            // Cada marca admite unas cosas: lo que no entienda se queda como estaba.
            let codec: ICodecAPI = mft.cast()?;
            let set = |k: &windows::core::GUID, v: VARIANT| {
                let _ = codec.SetValue(k, &v);
            };
            set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            // Con tasa fija, la de Intel dice que sí a los cambios en marcha y no los hace, y
            // la de AMD rellena hasta gastarla entera. Con tope de pico no, y el tope es igual.
            let mode = |m: eAVEncCommonRateControlMode| codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(m.0 as u32));
            if mode(eAVEncCommonRateControlMode_PeakConstrainedVBR).is_err() {
                let _ = mode(eAVEncCommonRateControlMode_CBR);
            }
            set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bitrate));
            set(&CODECAPI_AVEncCommonMaxBitRate, VARIANT::from(bitrate));
            set(&CODECAPI_AVEncCommonBufferSize, VARIANT::from((bitrate as f32 / fps * 2.0) as u32));
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            // Los fotogramas clave pesan mucho: solo cuando los pide el otro PC.
            set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(36_000u32));

            let pack = |a: usize, b: usize| ((a as u64) << 32) | b as u64;
            let ty = |sub| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pack(out.0, out.1))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.round() as usize, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(t)
            };
            let o = ty(MFVideoFormat_H264)?;
            o.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            mft.SetOutputType(0, &o, 0).with_context(|| format!("{name} no acepta {}x{}", out.0, out.1))?;
            mft.SetInputType(0, &ty(MFVideoFormat_NV12)?, 0).with_context(|| format!("{name} no acepta NV12"))?;

            let info = mft.GetOutputStreamInfo(0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                events: mft.cast()?,
                codec,
                _manager: manager,
                header: Vec::new(),
                ready: 0,
                outs: 0,
                inside: 0,
                lag: 0,
                started: false,
                out_size: info.cbSize,
                provides: info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0,
                begin: Instant::now(),
                name,
                mft,
            })
        }
    }

    fn set_bitrate(&mut self, bitrate: u32, up: bool) -> bool {
        unsafe {
            // La media nunca por encima del máximo, ni un momento.
            let set = |k: &windows::core::GUID| self.codec.SetValue(k, &VARIANT::from(bitrate)).is_ok();
            if up {
                set(&CODECAPI_AVEncCommonMaxBitRate);
            }
            let ok = set(&CODECAPI_AVEncCommonMeanBitRate);
            if !up {
                set(&CODECAPI_AVEncCommonMaxBitRate);
            }
            let _ = self.codec.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from(bitrate / 30));
            ok
        }
    }

    fn encode(&mut self, nv12: &ID3D11Texture2D, key: bool) -> Result<Vec<Vec<u8>>> {
        unsafe {
            let until = Instant::now() + STUCK;
            let mut done = Vec::new();
            // Lo que quedó de antes. Hay codificadores que no piden otra hasta soltarlo.
            while self.wait(Instant::now())? {}
            while self.ready == 0 || self.outs > 0 {
                if self.outs > 0 {
                    done.push(self.output(until)?);
                    continue;
                }
                if !self.wait(until)? {
                    bail!("el codificador no contesta");
                }
            }
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?).context("tamaño del búfer")?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.begin.elapsed().as_nanos() as i64 / 100)?;
            sample.SetSampleDuration(166_667)?;
            if key {
                let _ = self.codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
            self.mft.ProcessInput(0, &sample, 0).context("entrada del codificador")?;
            self.ready -= 1;
            self.inside += 1;
            // Alguna tarjeta se queda una imagen dentro: si ya pide otra, no se la espera.
            // La primera tarda más.
            if self.inside == 1 {
                self.lag = 0;
            }
            let patience = Instant::now() + Duration::from_millis(if self.started { 40 } else { 300 });
            self.started = true;
            while self.inside > self.lag {
                if self.outs > 0 {
                    done.push(self.output(until)?);
                } else if !self.wait(if self.ready > 0 { patience } else { until })? {
                    if self.ready == 0 || self.inside > 3 {
                        bail!("el codificador no contesta");
                    }
                    self.lag = self.inside;
                }
            }
            Ok(done)
        }
    }

    /// Atiende el siguiente aviso del codificador. `false` si no llega ninguno a tiempo.
    unsafe fn wait(&mut self, until: Instant) -> Result<bool> {
        loop {
            match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => {
                    let kind = unsafe { e.GetType()? } as i32;
                    if kind == METransformNeedInput.0 {
                        self.ready += 1;
                        return Ok(true);
                    }
                    if kind == METransformHaveOutput.0 {
                        self.outs += 1;
                        return Ok(true);
                    }
                    if kind == MEError.0 {
                        unsafe { e.GetStatus()? }.ok()?;
                        bail!("el codificador avisó de un fallo");
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= until {
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    unsafe fn output(&mut self, until: Instant) -> Result<Vec<u8>> {
        unsafe {
            for _ in 0..3 {
                self.outs = self.outs.saturating_sub(1);
                let own = if self.provides {
                    None
                } else {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(self.out_size.max(1 << 20))?)?;
                    Some(s)
                };
                let mut odb = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(own), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut odb, &mut status);
                let sample = ManuallyDrop::take(&mut odb[0].pSample);
                drop(ManuallyDrop::take(&mut odb[0].pEvents));
                match r {
                    Ok(()) => {
                        let buffer = sample.context("salida vacía")?.ConvertToContiguousBuffer()?;
                        let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                        buffer.Lock(&mut ptr, None, Some(&mut len))?;
                        let bits = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                        buffer.Unlock()?;
                        self.inside = self.inside.saturating_sub(1);
                        let find = |kind: u8| bits.windows(4).position(|w| w[..3] == [0, 0, 1] && w[3] & 31 == kind);
                        let Some(idr) = find(5) else { return Ok(bits) };
                        if let Some(sps) = find(7).filter(|s| *s < idr) {
                            self.header = [&[0], &bits[sps..idr]].concat();
                            return Ok(bits);
                        }
                        if self.header.is_empty() {
                            let t = self.mft.GetOutputCurrentType(0)?;
                            let n = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).context("fotograma clave sin cabecera")?;
                            self.header.resize(n as usize, 0);
                            t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut self.header, None)?;
                        }
                        return Ok([&self.header[..], &bits[..]].concat());
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        let t = self.mft.GetOutputAvailableType(0, 0)?;
                        self.mft.SetOutputType(0, &t, 0)?;
                        self.header.clear();
                        // La imagen se vuelve a anunciar con el formato nuevo.
                        while self.outs == 0 {
                            if !self.wait(until)? {
                                bail!("el codificador no contesta");
                            }
                        }
                    }
                    Err(e) => return Err(anyhow::Error::from(e).context("salida del codificador")),
                }
            }
            bail!("el codificador cambia de formato sin parar")
        }
    }
}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

/// Codificadores H.264 de la misma tarjeta que captura: así la imagen no cambia de tarjeta.
unsafe fn encoders(device: &ID3D11Device) -> Result<Vec<IMFActivate>> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let dll: Vec<u16> = "mfplat.dll\0".encode_utf16().collect();
    // Los Windows 10 anteriores a la 1607 no la tienen, y al cargarse al usarla se caería.
    if unsafe { GetProcAddress(GetModuleHandleW(dll.as_ptr()), c"MFTEnum2".as_ptr().cast()) }.is_none() {
        bail!("este Windows es demasiado antiguo para codificar con la tarjeta");
    }
    unsafe {
        let luid = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.context("sin atributos")?;
        attrs.SetBlob(&MFT_ENUM_ADAPTER_LUID, std::slice::from_raw_parts((&raw const luid).cast::<u8>(), std::mem::size_of_val(&luid)))?;
        let (i, o) = (
            MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 },
            MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 },
        );
        let (mut list, mut n) = (std::ptr::null_mut(), 0u32);
        MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&i), Some(&o), &attrs, &mut list, &mut n)?;
        let out = (0..n as usize).filter_map(|k| (*list.add(k)).take()).collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(out)
    }
}

unsafe fn friendly_name(act: &IMFActivate) -> String {
    let mut buf = [0u16; 128];
    let mut n = 0u32;
    match unsafe { act.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut n)) } {
        Ok(()) => String::from_utf16_lossy(&buf[..n as usize]),
        Err(_) => "codificador de la tarjeta".into(),
    }
}

/// BGRA a NV12 (y al tamaño que se envía) en la tarjeta.
struct Converter {
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    items: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    /// Varias salidas por turnos: el codificador puede estar aún leyendo la anterior.
    outs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
    src: (usize, usize),
}

impl Converter {
    unsafe fn new(device: &ID3D11Device, src: (usize, usize), out: (usize, usize)) -> Result<Self> {
        unsafe {
            let video: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = device.GetImmediateContext()?.cast()?;
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: src.0 as u32,
                InputHeight: src.1 as u32,
                OutputFrameRate: rate,
                OutputWidth: out.0 as u32,
                OutputHeight: out.1 as u32,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let items = video.CreateVideoProcessorEnumerator(&desc)?;
            let processor = video.CreateVideoProcessor(&items, 0)?;
            context.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            // Entra RGB completo y sale BT.601 de rango limitado, que es lo que espera el otro PC.
            context.VideoProcessorSetStreamColorSpace(&processor, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
            context.VideoProcessorSetOutputColorSpace(&processor, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 });
            let td = D3D11_TEXTURE2D_DESC {
                Width: out.0 as u32,
                Height: out.1 as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut outs = Vec::new();
            for _ in 0..6 {
                let mut t = None;
                device.CreateTexture2D(&td, None, Some(&mut t))?;
                let t = t.context("sin textura NV12")?;
                let vd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
                let mut v = None;
                video.CreateVideoProcessorOutputView(&t, &items, &vd, Some(&mut v))?;
                outs.push((t, v.context("sin vista de salida")?));
            }
            Ok(Self { video, context, items, processor, outs, next: 0, src })
        }
    }

    unsafe fn convert(&mut self, texture: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        unsafe {
            let vd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            let mut view = None;
            self.video.CreateVideoProcessorInputView(texture, &self.items, &vd, Some(&mut view))?;
            self.next = (self.next + 1) % self.outs.len();
            let (tex, out) = &self.outs[self.next];
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(view), ..Default::default() };
            let r = self.context.VideoProcessorBlt(&self.processor, out, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            r?;
            Ok(tex.clone())
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::h264::VideoDecoder;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

    /// Las tarjetas de este PC, sin repetir.
    pub fn cards() -> Vec<(String, ID3D11Device)> {
        let mut out: Vec<(String, ID3D11Device)> = Vec::new();
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                a += 1;
                let card = String::from_utf16_lossy(&adapter.GetDesc1().unwrap().Description).trim_end_matches('\0').to_string();
                let mut dev = None;
                let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
                let _ = D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, Default::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None);
                if let Some(d) = dev.filter(|_| out.iter().all(|(c, _)| *c != card)) {
                    out.push((card, d));
                }
            }
        }
        out
    }

    pub fn texture(dev: &ID3D11Device) -> ID3D11Texture2D {
        let td = D3D11_TEXTURE2D_DESC {
            Width: 1920,
            Height: 1080,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        unsafe { dev.CreateTexture2D(&td, None, Some(&mut tex)).unwrap() };
        tex.unwrap()
    }

    /// Codifica imágenes de memoria con la tarjeta (en la app ya están en ella).
    pub fn from_memory(dev: ID3D11Device) -> crate::stream::latency::Encode {
        let mut e = GpuEncoder::new(&dev, (1920, 1080), (1920, 1080), 13_600_000, 60.0).unwrap();
        let tex = texture(&dev);
        Box::new(move |f, target| {
            if !(0.95..=1.1).contains(&(target as f32 / e.bitrate as f32)) {
                assert!(e.set_bitrate(target), "la tarjeta no deja cambiar la tasa");
            }
            unsafe { dev.GetImmediateContext().unwrap().UpdateSubresource(&tex, 0, None, f.bgra.as_ptr().cast(), 1920 * 4, 0) };
            e.encode(&tex).unwrap().concat()
        })
    }

    /// Prueba todas las tarjetas del PC: que lo codificado se ve bien, y cuánto tarda.
    #[test]
    #[ignore]
    fn todas_las_tarjetas() {
        let scenes: Vec<_> = (0..30).map(crate::stream::latency::scene).collect();
        unsafe {
            for (card, dev) in cards() {
                let mut e = match GpuEncoder::new(&dev, (1920, 1080), (1920, 1080), 13_600_000, 60.0) {
                    Ok(e) => e,
                    Err(e) => {
                        println!("{card}: {e:#}");
                        continue;
                    }
                };
                let tex = texture(&dev);
                let cx = dev.GetImmediateContext().unwrap();
                let mut soft = crate::h264::H264Decoder::new().unwrap();
                let mut hard = crate::mf_h264::MfDecoder::new(true).unwrap();
                let (mut ms, mut dms, mut bytes, mut seen, mut hseen, mut worst) = (vec![], vec![], 0, 0, 0, 0i32);
                for i in 0..120 {
                    let s = &scenes[i % 30];
                    cx.UpdateSubresource(&tex, 0, None, s.bgra.as_ptr().cast(), 1920 * 4, 0);
                    let t = Instant::now();
                    let bits = e.encode(&tex).unwrap_or_else(|err| panic!("{card} / {}, imagen {i}: {err:#}", e.name)).concat();
                    ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    bytes += bits.len();
                    if let (_, Some(f)) = soft.decode(&bits) {
                        seen += 1;
                        // Un punto del fondo, fuera de la ventana: el color tiene que ser el suyo.
                        let (x, y) = (100usize, 540usize);
                        let mut px = vec![0u8; 1920 * 1080 * 4];
                        crate::codec::yuv420_to_rgba(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut px);
                        let (o, q) = ((y * 1920 + x) * 4, &s.bgra);
                        worst = worst.max((px[o] as i32 - q[o + 2] as i32).abs()).max((px[o + 1] as i32 - q[o + 1] as i32).abs()).max((px[o + 2] as i32 - q[o] as i32).abs());
                    }
                    let t = Instant::now();
                    hseen += VideoDecoder::decode(&mut hard, &bits).1.is_some() as u32;
                    dms.push(t.elapsed().as_secs_f64() * 1000.0);
                    std::thread::sleep(Duration::from_millis(8));
                }
                ms.sort_by(f64::total_cmp);
                dms.sort_by(f64::total_cmp);
                println!("{card} ({}): codificar {:.1} ms (95 % {:.1}), decodificar {:.1} ms (95 % {:.1}), {} KB por imagen, vistas {seen} y {hseen} de 120, error de color {worst}", e.name, ms[60], ms[114], dms[60], dms[114], bytes / 120_000);
                assert!(seen >= 119 && hseen >= 118 && worst < 12);
            }
        }
    }

    /// Entrar y salir varias veces sin cerrar la app, alternando ver y enseñar.
    #[test]
    #[ignore]
    fn se_abre_y_se_cierra_varias_veces() {
        for turn in 1..=5 {
            println!("vuelta {turn}");
            todas_las_tarjetas();
        }
    }

    /// Si al bajar la tasa en marcha la imagen pesa menos.
    #[test]
    #[ignore]
    fn obedecen_la_tasa() {
        let scenes: Vec<_> = (0..30).map(crate::stream::latency::scene).collect();
        for (card, dev) in cards() {
            let Ok(mut e) = GpuEncoder::new(&dev, (1920, 1080), (1920, 1080), 13_600_000, 60.0) else { continue };
            let tex = texture(&dev);
            for bitrate in [13_600_000, 2_000_000, 8_000_000] {
                let ok = e.set_bitrate(bitrate);
                let mut n = 0;
                for i in 0..60 {
                    unsafe { dev.GetImmediateContext().unwrap().UpdateSubresource(&tex, 0, None, scenes[i % 30].bgra.as_ptr().cast(), 1920 * 4, 0) };
                    let len = e.encode(&tex).unwrap().concat().len();
                    n += if i >= 30 { len } else { 0 };
                }
                println!("{card}: pedidos {} kbps ({ok}), da {} kbps, terca: {}", bitrate / 1000, n * 8 * 2 / 1000, e.ignores_bitrate());
            }
        }
    }
}
