//! Decodificador H.264 de la tarjeta gráfica para quien ayuda.
//!
//! Usa el decodificador de Windows como `src/mf_h264.rs`, pero sin sus dos copias: aquí
//! la imagen (NV12) se copia de la textura del decodificador a una que puede leer el
//! procesador, y de ahí pasa directa a RGBA. Pasarla a RGB en la tarjeta con su procesador
//! de vídeo no gana tiempo (hay que traer casi el triple de datos) y mezcla el color de
//! los bordes, que en un texto se nota.

use std::mem::ManuallyDrop;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, SIZE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::{GUID, Interface as _};

use crate::codec::{Rgba, nv12_to_rgba};

/// CLSID_CMSH264DecoderMFT (no viene en el crate `windows`).
const CLSID_MS_H264_DECODER: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);

/// Zona visible dentro de la imagen decodificada, que va en múltiplos de 16 (1080 líneas
/// llegan como 1088).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Crop {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

pub struct GpuDecoder {
    mft: IMFTransform,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Tiene que vivir tanto como el decodificador.
    _manager: IMFDXGIDeviceManager,
    crop: Crop,
    /// Donde se copia la imagen para leerla, y su tamaño.
    staging: Option<(ID3D11Texture2D, (usize, usize))>,
    time: i64,
    pub name: String,
}

// Se crea y se usa en el hilo de vídeo.
unsafe impl Send for GpuDecoder {}

impl GpuDecoder {
    /// Con la tarjeta `adapter`, o la principal del PC. Falla si no puede decodificar.
    pub fn new(adapter: Option<&IDXGIAdapter>) -> Result<Self> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                hr.ok().context("no se pudo iniciar COM")?;
            }
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).context("Media Foundation no está disponible")?;

            let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
            let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let mut device = None;
            D3D11CreateDevice(adapter, kind, Default::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)
                .context("no hay tarjeta gráfica con Direct3D 11 y vídeo")?;
            let device: ID3D11Device = device.context("Direct3D 11 no devolvió dispositivo")?;
            // Media Foundation lo usa desde sus propios hilos.
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let context = device.GetImmediateContext()?;
            let card = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.Description;
            let name = String::from_utf16_lossy(&card).trim_end_matches('\0').to_string();

            let mft: IMFTransform =
                CoCreateInstance(&CLSID_MS_H264_DECODER, None, CLSCTX_INPROC_SERVER).context("no hay decodificador H.264 de Windows")?;
            let attrs = mft.GetAttributes()?;
            // Sin esto se guarda imágenes por si vinieran desordenadas.
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                bail!("el decodificador no admite Direct3D 11");
            }
            let (mut token, mut manager) = (0u32, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("Media Foundation no devolvió gestor de dispositivo")?;
            manager.ResetDevice(&device, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .context("la tarjeta gráfica no puede decodificar H.264")?;

            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &input, 0).context("el decodificador de Windows no acepta H.264")?;

            let crop = Crop { x: 0, y: 0, w: 0, h: 0 };
            let mut dec = Self { mft, device, context, _manager: manager, crop, staging: None, time: 0, name };
            dec.select_output()?;
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(dec)
        }
    }

    /// Descomprime una imagen. `Ok(false)` si aún no hay ninguna. Sin `out` no se trae de
    /// la tarjeta: solo se pone al día.
    pub fn decode(&mut self, data: &[u8], out: Option<&mut Rgba>) -> Result<bool> {
        unsafe {
            let input = self.input_sample(data)?;
            let mut last = None;
            if let Err(e) = self.mft.ProcessInput(0, &input, 0) {
                if e.code() != MF_E_NOTACCEPTING {
                    return Err(e).context("entrada del decodificador");
                }
                // Lleno: se vacía y se vuelve a intentar.
                last = self.drain()?;
                self.mft.ProcessInput(0, &input, 0).context("entrada del decodificador")?;
            }
            let Some((sample, crop)) = self.drain()?.or(last) else { return Ok(false) };
            if let Some(out) = out {
                self.read(&sample, crop, out)?;
            }
            Ok(true)
        }
    }

    /// Lee el tamaño y el recorte de la imagen que va a salir.
    unsafe fn select_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i).context("el decodificador no ofrece NV12")?;
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    self.mft.SetOutputType(0, &t, 0)?;
                    break;
                }
            }
            let t = self.mft.GetOutputCurrentType(0)?;
            let packed = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = ((packed >> 32) as usize, (packed & 0xffff_ffff) as usize);
            self.crop = Crop { x: 0, y: 0, w, h };
            let mut area = MFVideoArea { OffsetX: MFOffset::default(), OffsetY: MFOffset::default(), Area: SIZE::default() };
            let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), std::mem::size_of::<MFVideoArea>());
            if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
                let c = Crop {
                    x: area.OffsetX.value.max(0) as usize,
                    y: area.OffsetY.value.max(0) as usize,
                    w: area.Area.cx.max(0) as usize,
                    h: area.Area.cy.max(0) as usize,
                };
                if c.w > 0 && c.h > 0 && c.x + c.w <= w && c.y + c.h <= h {
                    self.crop = c;
                }
            }
            Ok(())
        }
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

    /// Saca lo que haya listo y se queda con lo último, con el recorte que le toca.
    unsafe fn drain(&mut self) -> Result<Option<(IMFSample, Crop)>> {
        let mut last = None;
        loop {
            let mut odb = [MFT_OUTPUT_DATA_BUFFER::default()]; // la textura la pone el decodificador
            let mut status = 0u32;
            let (r, sample) = unsafe {
                let r = self.mft.ProcessOutput(0, &mut odb, &mut status);
                drop(ManuallyDrop::take(&mut odb[0].pEvents));
                (r, ManuallyDrop::take(&mut odb[0].pSample))
            };
            match r {
                Ok(()) => last = sample.map(|s| (s, self.crop)).or(last),
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(last),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => unsafe { self.select_output()? },
                Err(e) => return Err(e).context("salida del decodificador"),
            }
        }
    }

    /// Trae la zona visible a la memoria y la pasa a RGBA.
    unsafe fn read(&mut self, sample: &IMFSample, Crop { x, y, w, h }: Crop, out: &mut Rgba) -> Result<()> {
        unsafe {
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast().context("la imagen no está en la tarjeta")?;
            let mut raw = std::ptr::null_mut();
            buffer.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            let texture = ID3D11Texture2D::from_raw(raw);
            // NV12 solo existe en tamaños pares.
            let (tw, th) = (w.next_multiple_of(2), h.next_multiple_of(2));
            let staging = match &self.staging {
                Some((t, size)) if *size == (tw, th) => t,
                _ => &self.staging.insert((self.staging_texture(tw, th)?, (tw, th))).0,
            };
            let region = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: (x + tw) as u32, bottom: (y + th) as u32, back: 1 };
            self.context.CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, buffer.GetSubresourceIndex()?, Some(&region));

            // Aquí se espera a que la tarjeta termine de decodificar y copiar.
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).context("leer la imagen de la tarjeta")?;
            let pitch = map.RowPitch as usize;
            let good = !map.pData.is_null() && pitch >= tw;
            if good {
                out.width = w;
                out.height = h;
                out.pixels.resize(w * h * 4, 0);
                let (luma, chroma) = std::slice::from_raw_parts(map.pData.cast::<u8>(), pitch * (th + th / 2)).split_at(pitch * th);
                nv12_to_rgba(luma, chroma, (w, h), (pitch, pitch), &mut out.pixels);
            }
            self.context.Unmap(staging, 0);
            if !good {
                bail!("la tarjeta no dio la imagen");
            }
            Ok(())
        }
    }

    unsafe fn staging_texture(&self, w: usize, h: usize) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w as u32,
            Height: h as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut t = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut t)).context("textura para leer la imagen")? };
        t.context("sin textura para leer la imagen")
    }
}

impl Drop for GpuDecoder {
    fn drop(&mut self) {
        // El decodificador suelta la tarjeta antes de que se destruya.
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Decoder, yuv420_to_rgba};
    use crate::h264::{H264Decoder, VideoDecoder};
    use std::time::{Duration, Instant};

    fn empty() -> Rgba {
        Rgba { width: 0, height: 0, pixels: Vec::new() }
    }

    fn adapters() -> Vec<(String, IDXGIAdapter)> {
        crate::gpu_encode::tests::cards().into_iter().map(|(n, d)| (n, unsafe { d.cast::<IDXGIDevice>().unwrap().GetAdapter().unwrap() })).collect()
    }

    /// Una imagen de prueba de cualquier tamaño, codificada por procesador.
    fn small(enc: &mut crate::codec::Encoder, (w, h): (usize, usize), i: usize) -> Vec<u8> {
        let bgra = (0..w * h).flat_map(|p| [(p % w + i * 8) as u8, (p / w * 2) as u8, ((p % w) ^ (p / w)) as u8, 255]).collect();
        enc.encode(&crate::capture::Frame { width: w, height: h, bgra }).unwrap()
    }

    /// Cada imagen que entra sale, igual que la de OpenH264, también al cambiar de tamaño.
    #[test]
    fn sigue_un_cambio_de_tamano() {
        let Ok(mut gpu) = GpuDecoder::new(None) else {
            eprintln!("sin decodificación por tarjeta gráfica en este equipo");
            return;
        };
        for size in [(1920, 1080), (1366, 768), (498, 1080), (1920, 1080)] {
            let mut enc = crate::codec::Encoder::new(size.0, size.1, 8_000_000, 60.0).unwrap();
            let mut soft = H264Decoder::new().unwrap();
            let (mut a, mut b, mut seen) = (empty(), vec![0; size.0 * size.1 * 4], 0);
            for i in 0..6 {
                let bits = small(&mut enc, size, i);
                if bits.is_empty() {
                    continue; // el control de tasa se la saltó
                }
                // Una de cada tres solo se pone al día, como cuando va con retraso.
                let show = i % 3 != 1;
                assert!(gpu.decode(&bits, show.then_some(&mut a)).unwrap(), "imagen {i} de {size:?}");
                let f = soft.decode(&bits).1.unwrap();
                if show {
                    yuv420_to_rgba(f.y, f.u, f.v, size, f.strides, &mut b);
                    assert_eq!((a.width, a.height), size);
                    assert!(a.pixels == b, "imagen {i} de {size:?}");
                    seen += 1;
                }
            }
            assert!(seen >= 2, "{size:?}: solo {seen}");
        }
    }

    /// Con datos rotos da error o se queda sin imagen, y con un fotograma clave se recupera.
    #[test]
    fn se_recupera_de_datos_rotos() {
        let Ok(mut gpu) = GpuDecoder::new(None) else { return };
        let size = (640, 480);
        let mut enc = crate::codec::Encoder::new(size.0, size.1, 4_000_000, 60.0).unwrap();
        let mut out = empty();
        assert!(gpu.decode(&small(&mut enc, size, 0), Some(&mut out)).unwrap());
        let _ = gpu.decode(&[0, 0, 0, 1, 0x65, 1, 2, 3, 4, 5, 6, 7, 8], Some(&mut out));
        let _ = gpu.decode(&[7; 300], Some(&mut out));
        let mut enc = crate::codec::Encoder::new(size.0, size.1, 4_000_000, 60.0).unwrap();
        let ok = (0..5).filter(|i| gpu.decode(&small(&mut enc, size, *i), Some(&mut out)).unwrap_or(false)).count();
        assert!(ok >= 3, "{ok}");
    }

    /// Lo que codifica cada tarjeta, decodificado en cada tarjeta, es igual a lo de OpenH264.
    #[test]
    #[ignore]
    fn colores_en_todas_las_tarjetas() {
        let scenes: Vec<_> = (0..20).map(crate::stream::latency::scene).collect();
        for (who, dev) in crate::gpu_encode::tests::cards() {
            let mut enc = crate::gpu_encode::tests::from_memory(dev);
            let bits: Vec<_> = scenes.iter().map(|s| enc(s, 13_600_000)).collect();
            for (card, ad) in adapters() {
                let mut gpu = GpuDecoder::new(Some(&ad)).unwrap();
                let mut soft = H264Decoder::without_delay().unwrap();
                let (mut a, mut b, mut worst) = (empty(), vec![0; 1920 * 1080 * 4], 0);
                for x in &bits {
                    assert!(gpu.decode(x, Some(&mut a)).unwrap());
                    let f = soft.decode(x).1.expect("OpenH264 se guarda imágenes");
                    crate::codec::tests::rgba_de_referencia(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut b);
                    assert_eq!((a.width, a.height, a.pixels.len()), (1920, 1080, b.len()));
                    worst = a.pixels.iter().zip(&b).map(|(p, q)| p.abs_diff(*q)).max().unwrap().max(worst);
                }
                println!("codifica {who}, decodifica {card}: diferencia máxima {worst}");
                assert_eq!(worst, 0);
            }
        }
    }

    /// Antes y después, a 60 por segundo y con el mismo vídeo. Tres vueltas intercaladas,
    /// para que un mal rato del PC no caiga siempre en el mismo.
    #[test]
    #[ignore]
    fn mide_decodificar() {
        let scenes: Vec<_> = (0..60).map(crate::stream::latency::scene).collect();
        let (_, dev) = crate::gpu_encode::tests::cards().into_iter().next().unwrap();
        let mut enc = crate::gpu_encode::tests::from_memory(dev);
        let bits: Vec<_> = (0..130).map(|i| enc(&scenes[i % 60], 13_600_000)).collect();
        println!("tarjeta por defecto: {}", GpuDecoder::new(None).unwrap().name);
        let mut runs: Vec<(String, Box<dyn FnMut(&[u8], &mut Rgba)>, Vec<f64>)> = Vec::new();
        let olds: [(&str, Box<dyn VideoDecoder>); 2] =
            [("antes, tarjeta (mf_h264)", Box::new(crate::mf_h264::MfDecoder::new(true).unwrap())), ("antes, OpenH264", Box::new(H264Decoder::new().unwrap()))];
        for (name, mut d) in olds {
            let f = move |b: &[u8], out: &mut Rgba| {
                if let Some(f) = d.decode(b).1 {
                    out.pixels.resize(f.width * f.height * 4, 0);
                    crate::codec::tests::rgba_de_referencia(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut out.pixels);
                }
            };
            runs.push((name.into(), Box::new(f), vec![]));
        }
        for gpu in [true, false] {
            let mut d = Decoder::new(gpu).unwrap();
            runs.push((format!("ahora, Decoder::new({gpu})"), Box::new(move |b, out| assert!(d.decode(b, Some(out)).is_ok())), vec![]));
        }
        for (card, ad) in adapters() {
            let mut d = GpuDecoder::new(Some(&ad)).unwrap();
            runs.push((format!("ahora, {card}"), Box::new(move |b, out| assert!(d.decode(b, Some(out)).is_ok())), vec![]));
        }
        let mut out = empty();
        for _ in 0..3 {
            for (_, f, ms) in &mut runs {
                let begin = Instant::now();
                for (i, b) in bits.iter().enumerate() {
                    std::thread::sleep((begin + Duration::from_secs_f64(i as f64 / 60.0)).saturating_duration_since(Instant::now()));
                    let t = Instant::now();
                    f(b, &mut out);
                    // Las primeras no cuentan: la tarjeta estaba parada.
                    if i >= 10 {
                        ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    }
                }
            }
        }
        for (name, _, ms) in &mut runs {
            ms.sort_by(f64::total_cmp);
            println!("{name:<48} {:>5.1} ms   95 % {:>5.1} ms   peor {:>5.1} ms", ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1]);
        }
    }
}
