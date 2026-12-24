//! Codificador H.264 del chip de Apple, con VideoToolbox. Ocupa poco el procesador y llega
//! a 60 imágenes por segundo con pantallas grandes, que OpenH264 no.
//!
//! La imagen se pasa a NV12 como en Linux, para que los colores sean los que espera el otro
//! PC. Entra una imagen y sale una; si algo falla, sigue el procesador.

use std::ptr::NonNull;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use block2::RcBlock;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetH264ParameterSetAtIndex, kCMTimeInvalid, kCMVideoCodecType_H264};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVReturnSuccess,
};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty, kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval, kVTCompressionPropertyKey_ProfileLevel,
    kVTCompressionPropertyKey_RealTime, kVTEncodeFrameOptionKey_ForceKeyFrame, kVTProfileLevel_H264_High_AutoLevel,
    kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
};

use crate::capture::Frame;
use crate::codec::out_size;

/// Una imagen que tarda más que esto es que se ha quedado colgado.
const STUCK: Duration = Duration::from_secs(1);

type Answer = Result<(Vec<u8>, bool), i32>;

pub struct GpuEncoder {
    session: Session,
    pub name: &'static str,
    size: (usize, usize),
    pub bitrate: u32,
    fps: u32,
    key: bool,
    /// Cambiar de tasa no le cuesta un fotograma clave.
    pub dear: bool,
    count: i64,
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    half: Vec<u8>,
    nv12: Vec<u8>,
}

struct Session(CFRetained<VTCompressionSession>);
// SAFETY: solo la usa el hilo de vídeo, que es también quien la suelta.
unsafe impl Send for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: es una sesión válida, y espera a lo que esté a medias.
        unsafe { self.0.invalidate() };
    }
}

impl Session {
    fn open((w, h): (usize, usize)) -> Result<Self> {
        // SAFETY: las claves y los tipos son los que documenta Apple.
        unsafe {
            let yes: &CFType = CFBoolean::new(true).as_ref();
            // Sin el reparto de poca espera de Apple: se salta imágenes y OpenH264 las enseña rotas.
            let spec = CFDictionary::<CFString, CFType>::from_slices(&[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder], &[yes]);
            let format = CFNumber::new_i32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange as i32);
            let source = CFDictionary::<CFString, CFType>::from_slices(&[kCVPixelBufferPixelFormatTypeKey], &[format.as_ref()]);
            let mut out = std::ptr::null_mut();
            let code = VTCompressionSession::create(
                None,
                w as i32,
                h as i32,
                kCMVideoCodecType_H264,
                Some(spec.as_opaque()),
                Some(source.as_opaque()),
                None,
                None,
                std::ptr::null_mut(),
                NonNull::from(&mut out),
            );
            let session = NonNull::new(out).filter(|_| code == 0).with_context(|| format!("VideoToolbox no se abre ({code})"))?;
            let s = Self(CFRetained::from_raw(session));
            s.set(kVTCompressionPropertyKey_RealTime, yes)?;
            s.set(kVTCompressionPropertyKey_AllowFrameReordering, CFBoolean::new(false).as_ref())?;
            s.set(kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_High_AutoLevel.as_ref())?;
            // Los fotogramas clave pesan mucho: solo cuando los pide el otro PC.
            s.set(kVTCompressionPropertyKey_MaxKeyFrameInterval, CFNumber::new_i32(i32::MAX).as_ref())?;
            Ok(s)
        }
    }

    fn set(&self, key: &CFString, value: &CFType) -> Result<()> {
        // SAFETY: la sesión es válida.
        match unsafe { VTSessionSetProperty(self.0.as_ref(), key, Some(value)) } {
            0 => Ok(()),
            code => bail!("VideoToolbox no acepta {key} ({code})"),
        }
    }

    fn rate(&self, bitrate: u32, fps: u32) -> Result<()> {
        // SAFETY: son las claves de Apple.
        unsafe {
            self.set(kVTCompressionPropertyKey_ExpectedFrameRate, CFNumber::new_i32(fps as i32).as_ref())?;
            self.set(kVTCompressionPropertyKey_AverageBitRate, CFNumber::new_i32(bitrate as i32).as_ref())?;
            // Sin `DataRateLimits`: con ese tope gasta la cuarta parte y el texto sale borroso.
        }
        Ok(())
    }
}

impl GpuEncoder {
    /// Lo abre y devuelve también la primera imagen ya codificada.
    pub fn open(f: &Frame, bitrate: u32, fps: u32) -> Result<(Self, Vec<u8>)> {
        let size = out_size(f.width, f.height);
        let session = Session::open(size)?;
        session.rate(bitrate, fps)?;
        let (tx, rx) = channel();
        let mut e = Self { session, name: "VideoToolbox", size, bitrate, fps, key: true, dear: false, count: 0, tx, rx, half: Vec::new(), nv12: Vec::new() };
        let bits = e.encode(f)?;
        Ok((e, bits))
    }

    /// Tamaño de la imagen que sale (puede ser menor que la capturada).
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    pub fn fits(&self, f: &Frame) -> bool {
        out_size(f.width, f.height) == self.size
    }

    pub fn force_keyframe(&mut self) {
        self.key = true;
    }

    pub fn set_bitrate(&mut self, bitrate: u32) {
        if let Err(e) = self.session.rate(bitrate, self.fps) {
            crate::logs::log(format!("Vídeo: {e:#}"));
        }
        self.bitrate = bitrate;
    }

    /// Codifica una imagen. Devuelve H.264 Annex B (vacío si el control de tasa la saltó).
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        crate::soft_encode::to_nv12(f, self.size, &mut self.half, &mut self.nv12)?;
        let asked = std::mem::take(&mut self.key);
        // Una respuesta que llegó tarde no es la de esta imagen.
        while self.rx.try_recv().is_ok() {}
        // SAFETY: el búfer es de la propia sesión, y lo que se le pasa vive lo que hace falta.
        let code = unsafe {
            let image = self.fill()?;
            let options = CFDictionary::<CFString, CFType>::from_slices(&[kVTEncodeFrameOptionKey_ForceKeyFrame], &[CFBoolean::new(asked).as_ref()]);
            let tx = self.tx.clone();
            let done = RcBlock::new(move |code: i32, _: VTEncodeInfoFlags, sample: *mut CMSampleBuffer| {
                let _ = tx.send(match sample.as_ref() {
                    _ if code != 0 => Err(code),
                    // Saltada para no pasarse de la tasa.
                    None => Ok((Vec::new(), false)),
                    Some(s) => annex_b(s).ok_or(-1),
                });
            });
            let at = CMTime::new(self.count, self.fps as i32);
            self.count += 1;
            self.session.0.encode_frame_with_output_handler(&image, at, kCMTimeInvalid, Some(options.as_opaque()), std::ptr::null_mut(), RcBlock::as_ptr(&done))
        };
        if code != 0 {
            bail!("VideoToolbox no admite la imagen ({code})");
        }
        match self.rx.recv_timeout(STUCK).context("VideoToolbox no contesta")? {
            Err(code) => bail!("VideoToolbox falla ({code})"),
            Ok((_, false)) if asked => bail!("VideoToolbox no hace el fotograma clave"),
            Ok((bits, _)) => Ok(bits),
        }
    }

    /// Copia la imagen NV12 a un búfer de la sesión.
    unsafe fn fill(&self) -> Result<CFRetained<CVPixelBuffer>> {
        let (w, h) = self.size;
        // SAFETY: se escribe solo dentro de cada plano, mientras está bloqueado.
        unsafe {
            let pool = self.session.0.pixel_buffer_pool().context("VideoToolbox no da memoria")?;
            let mut out = std::ptr::null_mut();
            let code = CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut out));
            let image = CFRetained::from_raw(NonNull::new(out).with_context(|| format!("sin memoria para la imagen ({code})"))?);
            if CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags(0)) != kCVReturnSuccess {
                bail!("la memoria de la imagen no se deja usar");
            }
            let (y, uv) = self.nv12.split_at(w * h);
            for (plane, data) in [y, uv].into_iter().enumerate() {
                let (to, stride) = (CVPixelBufferGetBaseAddressOfPlane(&image, plane) as *mut u8, CVPixelBufferGetBytesPerRowOfPlane(&image, plane));
                for (i, row) in data.chunks_exact(w).enumerate() {
                    std::ptr::copy_nonoverlapping(row.as_ptr(), to.add(i * stride), w);
                }
            }
            CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags(0));
            Ok(image)
        }
    }
}

/// De como lo da Apple (cada trozo con su tamaño delante) a Annex B, con SPS y PPS en los
/// fotogramas clave. Dice si lo es.
unsafe fn annex_b(sample: &CMSampleBuffer) -> Option<(Vec<u8>, bool)> {
    // SAFETY: `sample` es válido, y las copias caben en lo que dicen medir.
    unsafe {
        let data = sample.data_buffer()?;
        let mut raw = vec![0u8; data.data_length()];
        if raw.is_empty() || data.copy_data_bytes(0, raw.len(), NonNull::new(raw.as_mut_ptr())?.cast()) != 0 {
            return None;
        }
        let format = sample.format_description()?;
        let mut header = Vec::new();
        for i in 0..2 {
            let (mut p, mut n) = (std::ptr::null(), 0);
            if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(&format, i, &mut p, &mut n, std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                return None;
            }
            header.extend_from_slice(&[0, 0, 0, 1]);
            header.extend_from_slice(std::slice::from_raw_parts(p, n));
        }
        split(&raw, header)
    }
}

fn split(mut raw: &[u8], header: Vec<u8>) -> Option<(Vec<u8>, bool)> {
    let (mut body, mut key) = (Vec::with_capacity(raw.len() + 64), false);
    while !raw.is_empty() {
        let (size, rest) = raw.split_first_chunk::<4>()?;
        let nal = rest.get(..u32::from_be_bytes(*size) as usize)?;
        key |= nal.first()? & 31 == 5;
        body.extend_from_slice(&[0, 0, 0, 1]);
        body.extend_from_slice(nal);
        raw = &rest[nal.len()..];
    }
    Some(if key { ([header, body].concat(), true) } else { (body, false) })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn trozos_a_annex_b() {
        let raw = [0, 0, 0, 2, 0x65, 9, 0, 0, 0, 1, 0x65];
        assert_eq!(split(&raw, vec![7, 8]), Some((vec![7, 8, 0, 0, 0, 1, 0x65, 9, 0, 0, 0, 1, 0x65], true)));
        assert_eq!(split(&raw[6..], vec![7]), Some((vec![7, 0, 0, 0, 1, 0x65], true)));
        assert_eq!(split(&[0, 0, 0, 1, 0x41], vec![7, 8]), Some((vec![0, 0, 0, 1, 0x41], false)));
        assert_eq!(split(&[0, 0, 0, 9, 0x41], vec![]), None);
    }

    /// Una página de texto que se desplaza. `PAGINA`: una imagen de 2560 de ancho o más.
    fn page((w, h): (usize, usize), i: usize) -> Frame {
        let all = image::open(std::env::var("PAGINA").unwrap()).unwrap().to_rgba8();
        let row = |y: usize| &all.as_raw()[y * all.width() as usize * 4..][..w * 4];
        let bgra = (0..h).flat_map(|y| row(y + i * 6).as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255])).collect();
        Frame { width: w, height: h, bgra }
    }

    /// Cuánto se parece lo que se ve a lo que había, en dB (más es mejor).
    fn likeness(f: &Frame, seen: &crate::codec::Rgba) -> f64 {
        let sum: f64 = f.bgra.chunks_exact(4).zip(seen.pixels.chunks_exact(4)).map(|(a, b)| (a[1] as f64 - b[1] as f64).powi(2)).sum();
        10.0 * (255.0f64.powi(2) / (sum / (f.width * f.height) as f64).max(0.001)).log10()
    }

    /// `PAGINA=texto.png CARGO_PROFILE_DEV_OPT_LEVEL=3 cargo test --bin ReflexDesk chip_de_apple -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn chip_de_apple() {
        let size = (2560, 1654);
        let frames: Vec<_> = (0..30).map(|i| page(size, i)).collect();
        let mut seen = crate::codec::Rgba { width: 0, height: 0, pixels: Vec::new() };
        for kbps in [3_000, 8_000, 40_000] {
            let mut dec = crate::codec::Decoder::new(false).unwrap();
            let t = Instant::now();
            let (mut e, first) = GpuEncoder::open(&frames[0], 10_000_000, 60).unwrap();
            print!("abierto en {} ms; ", t.elapsed().as_millis());
            assert!(dec.decode(&first, Some(&mut seen)).unwrap(), "la primera se ve ya");
            e.set_bitrate(kbps * 1000);
            let (mut bytes, mut took, mut empty, mut worst) = (0, Duration::ZERO, 0, f64::MAX);
            for i in 0..240 {
                if i == 60 {
                    e.force_keyframe();
                }
                let f = &frames[(i + 1) % 30];
                let t = Instant::now();
                let bits = e.encode(f).unwrap();
                took += t.elapsed();
                bytes += if i >= 120 { bits.len() } else { 0 };
                if bits.is_empty() {
                    empty += 1;
                    continue;
                }
                assert!(dec.decode(&bits, Some(&mut seen)).unwrap(), "se ve cada imagen sin esperar a otra");
                worst = if i > 20 { worst.min(likeness(f, &seen)) } else { worst };
            }
            print!("{kbps} kbps: salen {:.0}, {:.1} ms por imagen, {empty} saltadas, la peor {worst:.1} dB; ", bytes as f32 * 8.0 * 60.0 / 120.0 / 1000.0, took.as_secs_f32() * 1000.0 / 240.0);
            for _ in 0..30 {
                let bits = e.encode(&frames[0]).unwrap();
                if !bits.is_empty() {
                    dec.decode(&bits, Some(&mut seen)).unwrap();
                }
            }
            println!("quieta {:.1} dB", likeness(&frames[0], &seen));
            assert!(likeness(&frames[0], &seen) > if kbps < 8_000 { 25.0 } else { 35.0 });
        }
        // El mismo contenido con el procesador, para comparar.
        let mut dec = crate::codec::Decoder::new(false).unwrap();
        let mut e = crate::codec::Encoder::new(size.0, size.1, 8_500_000, 30.0).unwrap();
        let t = Instant::now();
        for i in 0..60 {
            let bits = e.encode(&frames[if i < 30 { i } else { 0 }]).unwrap();
            if !bits.is_empty() {
                dec.decode(&bits, Some(&mut seen)).unwrap();
            }
        }
        println!("OpenH264 a 8500 kbps: {:.1} ms por imagen con la de decodificar, quieta {:.1} dB", t.elapsed().as_secs_f32() * 1000.0 / 60.0, likeness(&frames[0], &seen));
    }
}
