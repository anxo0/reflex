//! Codificar con el procesador.
//!
//! En Windows se usa el codificador H.264 que trae el sistema (Media Foundation), que
//! aprovecha las instrucciones rápidas y varios núcleos: tarda bastante menos que
//! OpenH264, que aquí se compila sin ellas. Entra una imagen y sale una. Si no está
//! (Windows N) o falla, se sigue con OpenH264 (`codec.rs`), que es lo único en Linux.

use anyhow::Result;

use crate::capture::Frame;
use crate::codec::{Encoder, out_size};

pub struct SoftEncoder {
    inner: Inner,
    /// Tamaño de lo capturado y de lo que se envía.
    #[cfg_attr(not(windows), allow(dead_code))]
    src: (usize, usize),
    out: (usize, usize),
    pub bitrate: u32,
    pub fps: f32,
}

enum Inner {
    #[cfg(windows)]
    Windows(mf::MfSoft),
    OpenH264(Box<Encoder>),
}

impl SoftEncoder {
    pub fn new(src_width: usize, src_height: usize, bitrate: u32, fps: f32) -> Result<Self> {
        let src = (src_width, src_height);
        let out = out_size(src_width, src_height);
        Ok(Self { inner: Inner::open(src, bitrate, fps)?, src, out, bitrate, fps })
    }

    pub fn name(&self) -> &'static str {
        match self.inner {
            #[cfg(windows)]
            Inner::Windows(_) => "Windows",
            Inner::OpenH264(_) => "OpenH264",
        }
    }

    /// Si llega a más de 30 imágenes por segundo.
    pub fn fast(&self) -> bool {
        !matches!(self.inner, Inner::OpenH264(_))
    }

    /// Tamaño de la imagen que sale (puede ser menor que la capturada).
    pub fn size(&self) -> (usize, usize) {
        self.out
    }

    /// Si este codificador sirve para imágenes de este tamaño.
    pub fn fits(&self, f: &Frame) -> bool {
        out_size(f.width, f.height) == self.out
    }

    pub fn force_keyframe(&mut self) {
        match &mut self.inner {
            #[cfg(windows)]
            Inner::Windows(m) => m.force_keyframe(),
            Inner::OpenH264(e) => e.force_keyframe(),
        }
    }

    /// Cambia la tasa y las imágenes por segundo sobre la marcha, sin fotograma clave.
    /// `false` si no se puede y hay que hacer otro codificador.
    pub fn retune(&mut self, bitrate: u32, fps: f32) -> bool {
        #[cfg(windows)]
        if let Inner::Windows(m) = &mut self.inner {
            m.retune(bitrate, fps);
            (self.bitrate, self.fps) = (bitrate, fps);
        }
        (self.bitrate, self.fps) == (bitrate, fps)
    }

    /// Codifica una imagen. Devuelve H.264 Annex B (vacío si el control de tasa la saltó).
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        match &mut self.inner {
            #[cfg(windows)]
            Inner::Windows(m) => match m.encode(f) {
                Ok(bits) => Ok(bits),
                Err(e) => {
                    crate::logs::log(format!("Vídeo: falla el codificador de Windows, se pasa a OpenH264: {e:#}"));
                    mf::BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
                    let mut e = Encoder::new(self.src.0, self.src.1, self.bitrate, self.fps)?;
                    let bits = e.encode(f);
                    self.inner = Inner::OpenH264(Box::new(e));
                    bits
                }
            },
            Inner::OpenH264(e) => e.encode(f),
        }
    }
}

impl Inner {
    fn open(src: (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
        #[cfg(windows)]
        if !mf::BROKEN.load(std::sync::atomic::Ordering::Relaxed) {
            match mf::MfSoft::new(out_size(src.0, src.1), bitrate, fps) {
                Ok(m) => return Ok(Self::Windows(m)),
                Err(e) => {
                    crate::logs::log(format!("Vídeo: sin codificador de Windows, se usa OpenH264: {e:#}"));
                    mf::BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        Ok(Self::OpenH264(Box::new(Encoder::new(src.0, src.1, bitrate, fps)?)))
    }
}

/// El codificador H.264 por software de Windows.
#[cfg(windows)]
mod mf {
    use std::mem::ManuallyDrop;
    use std::sync::atomic::AtomicBool;

    use anyhow::{Context as _, Result, bail};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{GUID, Interface as _};

    use super::{Rate, bgra_to_nv12};
    use crate::capture::Frame;

    /// Si no está o ha fallado: no se vuelve a intentar mientras la app siga abierta.
    pub static BROKEN: AtomicBool = AtomicBool::new(false);

    pub struct MfSoft {
        mft: IMFTransform,
        codec: ICodecAPI,
        size: (usize, usize),
        rate: Rate,
        key: bool,
        /// SPS y PPS, por si no vienen en un fotograma clave.
        header: Vec<u8>,
        out_sample: IMFSample,
        half: Vec<u8>,
        /// Imágenes que han entrado: solo hace falta que el tiempo crezca.
        count: i64,
        #[cfg(test)]
        pub fail: bool,
    }

    // Se crea y se usa en el hilo de vídeo.
    unsafe impl Send for MfSoft {}

    impl MfSoft {
        pub fn new(size: (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                    hr.ok()?;
                }
                crate::mf_h264::start()?;
                let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER).context("no hay codificador H.264 de Windows")?;
                let codec: ICodecAPI = mft.cast()?;
                let set = |k: &GUID, v: VARIANT| codec.SetValue(k, &v);
                set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true)).context("sin baja latencia")?;
                // Su control de tasa tarda segundos en obedecer un corte: la calidad de cada
                // imagen la decide `Rate`.
                set(&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_Quality.0 as u32)).context("sin modo de calidad")?;
                // A medio camino: pesa un tercio menos que lo más rápido y tarda casi igual.
                let _ = set(&CODECAPI_AVEncCommonQualityVsSpeed, VARIANT::from(50u32));
                let _ = set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
                // Los fotogramas clave pesan mucho: solo cuando los pide el otro PC.
                let _ = set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(u32::MAX));

                let pack = |a: usize, b: usize| ((a as u64) << 32) | b as u64;
                let ty = |sub| -> Result<IMFMediaType> {
                    let t = MFCreateMediaType()?;
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pack(size.0, size.1))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pack(60, 1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    Ok(t)
                };
                let o = ty(MFVideoFormat_H264)?;
                // Solo cuentan para el nivel que se anuncia: vale el tope.
                o.SetUINT32(&MF_MT_AVG_BITRATE, 16_000_000)?;
                // Con otro perfil, el decodificador OpenH264 enseña cada imagen con una de
                // retraso (por si hay fotogramas B). Aquí pesa lo mismo.
                o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                mft.SetOutputType(0, &o, 0).with_context(|| format!("no acepta {}x{}", size.0, size.1))?;
                mft.SetInputType(0, &ty(MFVideoFormat_NV12)?, 0).context("no acepta NV12")?;
                let info = mft.GetOutputStreamInfo(0)?;
                let out_sample = MFCreateSample()?;
                out_sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max((size.0 * size.1 * 3 / 2) as u32))?)?;
                let me = Self {
                    mft,
                    codec,
                    size,
                    rate: Rate::new(bitrate, fps),
                    key: true,
                    header: Vec::new(),
                    out_sample,
                    half: Vec::new(),
                    count: 0,
                    #[cfg(test)]
                    fail: false,
                };
                me.set_qp(30)?;
                me.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                me.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                Ok(me)
            }
        }

        fn set_qp(&self, qp: u32) -> Result<()> {
            unsafe { self.codec.SetValue(&CODECAPI_AVEncVideoEncodeQP, &VARIANT::from(qp as u64)).context("no deja fijar la calidad") }
        }

        pub fn force_keyframe(&mut self) {
            self.key = true;
        }

        pub fn retune(&mut self, bitrate: u32, fps: f32) {
            self.rate.set(bitrate, fps);
        }

        pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
            #[cfg(test)]
            if self.fail {
                bail!("fallo de prueba");
            }
            unsafe {
                let nv12 = self.nv12(f)?;
                let key = std::mem::take(&mut self.key);
                let mut bits = self.pass(&nv12, key)?;
                // Si se pasa mucho (otra ventana, por ejemplo) se tira y se hace entera con menos
                // calidad: un fotograma clave no depende de nada anterior, y se afina solo luego.
                for _ in 0..2 {
                    if !self.rate.too_big(bits.len()) {
                        break;
                    }
                    bits = self.pass(&nv12, true)?;
                }
                self.rate.spent(bits.len());
                Ok(bits)
            }
        }

        /// Una imagen nueva cada vez: el codificador puede guardarse la anterior.
        unsafe fn nv12(&mut self, f: &Frame) -> Result<IMFMediaBuffer> {
            unsafe {
                let (w, h) = self.size;
                let len = w * h * 3 / 2;
                let buffer = MFCreateMemoryBuffer(len as u32)?;
                let (src, width) = if f.width / 2 >= w {
                    crate::codec::half(&f.bgra, f.width, f.height, &mut self.half);
                    (&self.half, w)
                } else {
                    (&f.bgra, f.width)
                };
                if src.len() < width * h * 4 {
                    bail!("imagen incompleta");
                }
                let mut ptr = std::ptr::null_mut();
                buffer.Lock(&mut ptr, None, None)?;
                bgra_to_nv12(src, width, self.size, std::slice::from_raw_parts_mut(ptr, len));
                buffer.Unlock()?;
                buffer.SetCurrentLength(len as u32)?;
                Ok(buffer)
            }
        }

        unsafe fn pass(&mut self, nv12: &IMFMediaBuffer, key: bool) -> Result<Vec<u8>> {
            unsafe {
                let qp = self.rate.qp(key);
                self.set_qp(qp)?;
                if key {
                    self.codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)).context("fotograma clave")?;
                }
                let sample = MFCreateSample()?;
                sample.AddBuffer(nv12)?;
                sample.SetSampleTime(self.count * 166_667)?;
                sample.SetSampleDuration(166_667)?;
                self.count += 1;
                self.mft.ProcessInput(0, &sample, 0).context("entrada del codificador")?;
                self.output()
            }
        }

        unsafe fn output(&mut self) -> Result<Vec<u8>> {
            unsafe {
                let buffer = self.out_sample.GetBufferByIndex(0)?;
                buffer.SetCurrentLength(0)?;
                let mut odb = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(Some(self.out_sample.clone())), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut odb, &mut status);
                drop(ManuallyDrop::take(&mut odb[0].pSample));
                drop(ManuallyDrop::take(&mut odb[0].pEvents));
                r.context("salida del codificador")?;
                let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                buffer.Lock(&mut ptr, None, Some(&mut len))?;
                let bits = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                buffer.Unlock()?;
                if bits.is_empty() {
                    bail!("salida vacía");
                }
                // Dentro de una imagen no puede haber otro «0 0 1», y su primer trozo va al
                // principio: basta con mirar ahí.
                let find = |kind: u8| bits[..bits.len().min(4096)].windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == kind);
                if !find(5) || find(7) {
                    return Ok(bits);
                }
                if self.header.is_empty() {
                    let t = self.mft.GetOutputCurrentType(0)?;
                    let n = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).context("fotograma clave sin cabecera")?;
                    self.header.resize(n as usize, 0);
                    t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut self.header, None)?;
                }
                Ok([&self.header[..], &bits[..]].concat())
            }
        }
    }

    impl Drop for MfSoft {
        fn drop(&mut self) {
            unsafe {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            }
        }
    }
}

/// Reparte la tasa: elige la calidad (QP, menos es mejor) de cada imagen según lo que
/// pesaron las anteriores.
#[cfg(windows)]
struct Rate {
    /// Bytes por segundo, y los que tocan por imagen.
    second: f32,
    each: f32,
    /// Lo gastado de más que falta por devolver.
    debt: f32,
    /// Calidad para la siguiente imagen, y la usada en la última.
    next: f32,
    used: f32,
    key: bool,
    /// Lo que pesaría la pantalla entera con QP 0.
    whole: f32,
}

#[cfg(windows)]
impl Rate {
    /// La primera imagen sale siempre con esta, se pida la que se pida.
    const FIRST: f32 = 26.0;
    const BEST: f32 = 20.0;
    /// Con más, las imágenes normales ya no pesan menos y solo se ven peor.
    const WORST: f32 = 42.0;
    /// Con más, el texto de un fotograma clave no se lee.
    const WORST_KEY: f32 = 40.0;
    /// Segundos de conexión que puede ocupar una imagen sola.
    const LONGEST: f32 = 0.35;
    /// Puntos de QP que dejan en la mitad el peso de una normal y de una clave.
    const HALF: f32 = 6.0;
    const HALF_KEY: f32 = 9.0;

    fn new(bitrate: u32, fps: f32) -> Self {
        let second = bitrate as f32 / 8.0;
        Self { second, each: second / fps, debt: 0.0, next: Self::FIRST, used: Self::FIRST, key: true, whole: 0.0 }
    }

    fn set(&mut self, bitrate: u32, fps: f32) {
        let second = bitrate as f32 / 8.0;
        let each = second / fps;
        // Un corte se nota ya en la siguiente imagen; para subir no hay prisa.
        self.next = (self.next + Self::HALF * (self.each / each).log2().max(0.0)).min(Self::WORST);
        (self.second, self.each) = (second, each);
    }

    /// Calidad con la que la pantalla entera cabe en lo permitido.
    fn whole_qp(&self) -> f32 {
        (Self::HALF_KEY * (self.whole / (self.second * Self::LONGEST)).max(1.0).log2()).clamp(Self::BEST, Self::WORST_KEY)
    }

    fn qp(&mut self, key: bool) -> u32 {
        self.key = key;
        self.used = if self.whole == 0.0 {
            Self::FIRST
        } else if key {
            self.whole_qp().max(self.next).min(Self::WORST_KEY).round()
        } else {
            self.next.round()
        };
        self.used as u32
    }

    /// Si la imagen recién hecha pesa demasiado y como fotograma clave pesaría bastante menos.
    fn too_big(&mut self, bytes: usize) -> bool {
        let bytes = bytes as f32;
        let big = bytes > self.second * Self::LONGEST * 1.4;
        let whole = bytes * (self.used / Self::HALF_KEY).exp2();
        if self.key {
            self.whole = whole;
        } else if big {
            self.whole = self.whole.max(whole);
        }
        big && self.whole / (self.whole_qp() / Self::HALF_KEY).exp2() < bytes * 0.8
    }

    fn spent(&mut self, bytes: usize) {
        let bytes = bytes as f32;
        self.debt = (self.debt + bytes - self.each).clamp(-self.each, self.second / 2.0);
        if self.key {
            // Lo que pesa no dice nada de las siguientes: se parte de su calidad.
            self.next = self.used;
            return;
        }
        let want = (self.each - self.debt / 10.0).max(self.each * 0.4);
        let step = Self::HALF * (bytes.max(100.0) / want).log2();
        self.next = (self.used + (step * 0.6).clamp(-1.5, 6.0)).clamp(Self::BEST, Self::WORST);
    }
}

/// La imagen en NV12, ya reducida a `size` (lo que dice `out_size`).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn to_nv12(f: &Frame, size: (usize, usize), half: &mut Vec<u8>, out: &mut Vec<u8>) -> Result<()> {
    let (w, h) = size;
    let (src, width) = if f.width / 2 >= w {
        crate::codec::half(&f.bgra, f.width, f.height, half);
        (&*half, w)
    } else {
        (&f.bgra, f.width)
    };
    if src.len() < width * h * 4 {
        anyhow::bail!("imagen incompleta");
    }
    out.resize(w * h * 3 / 2, 0);
    bgra_to_nv12(src, width, size, out);
    Ok(())
}

/// BGRA a NV12 (BT.601, rango limitado), con las mismas cuentas que OpenH264.
/// `width`: píxeles por fila de `src`, que puede tener una columna de más.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn bgra_to_nv12(src: &[u8], width: usize, (w, h): (usize, usize), out: &mut [u8]) {
    assert!(w % 2 == 0 && h % 2 == 0 && width >= w && src.len() >= width * h * 4);
    let (luma, chroma) = out.split_at_mut(w * h);
    let row = |y: usize| src[y * width * 4..][..w * 4].as_chunks::<4>().0;
    #[cfg(target_arch = "x86_64")]
    let fast = std::arch::is_x86_feature_detected!("avx2");
    for (i, (y01, uv)) in luma.chunks_exact_mut(2 * w).zip(chroma.chunks_exact_mut(w)).enumerate() {
        let (r0, r1) = (row(2 * i), row(2 * i + 1));
        let (y0, y1) = y01.split_at_mut(w);
        #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
        let mut done = 0;
        #[cfg(target_arch = "x86_64")]
        if fast {
            // SAFETY: el procesador tiene AVX2 y todas las filas miden `w`.
            done = unsafe { avx2::rows(r0, r1, y0, y1, uv) };
        }
        rows(&r0[done..], &r1[done..], &mut y0[done..], &mut y1[done..], &mut uv[done..]);
    }
}

/// Dos filas de píxeles: dos de luz y una de color.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn rows(r0: &[[u8; 4]], r1: &[[u8; 4]], y0: &mut [u8], y1: &mut [u8], uv: &mut [u8]) {
    for (o, [b, g, r, _]) in y0.iter_mut().zip(r0).chain(y1.iter_mut().zip(r1)) {
        *o = ((66 * *r as u32 + 129 * *g as u32 + 25 * *b as u32 + 128 + (16 << 8)) >> 8) as u8;
    }
    for (o, (a, b)) in uv.chunks_exact_mut(2).zip(r0.chunks_exact(2).zip(r1.chunks_exact(2))) {
        let sum = |k: usize| a[0][k] as i32 + a[1][k] as i32 + b[0][k] as i32 + b[1][k] as i32;
        let (b, g, r) = (sum(0), sum(1), sum(2));
        o[0] = ((112 * b - 74 * g - 38 * r + 512 + (128 << 10)) >> 10) as u8;
        o[1] = ((112 * r - 94 * g - 18 * b + 512 + (128 << 10)) >> 10) as u8;
    }
}

#[cfg(all(any(windows, target_os = "linux", target_os = "macos"), target_arch = "x86_64"))]
mod avx2 {
    use std::arch::x86_64::*;

    /// Como `rows`, de 32 en 32 píxeles. Devuelve cuántos ha hecho.
    #[target_feature(enable = "avx2")]
    pub unsafe fn rows(r0: &[[u8; 4]], r1: &[[u8; 4]], y0: &mut [u8], y1: &mut [u8], uv: &mut [u8]) -> usize {
        let n = r0.len() & !31;
        let low = _mm256_set1_epi32(0x00ff00ff);
        // Pares (azul, rojo) y (verde, nada) de 16 bits.
        let pair = |a: i16, b: i16| _mm256_set1_epi32((a as u16 as i32) | (b as i32) << 16);
        let (y_br, y_g, y_add) = (pair(25, 66), pair(129, 0), _mm256_set1_epi32(128 + (16 << 8)));
        let (u_br, u_g) = (pair(112, -38), pair(-74, 0));
        let (v_br, v_g) = (pair(-18, 112), pair(-94, 0));
        let c_add = _mm256_set1_epi32(512 + (128 << 10));
        let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        let mix = |br, g, kb, kg, add| _mm256_add_epi32(_mm256_add_epi32(_mm256_madd_epi16(br, kb), _mm256_madd_epi16(g, kg)), add);
        for x in (0..n).step_by(32) {
            // SAFETY: `x + 32 <= n`, y todas las filas miden al menos `n` píxeles.
            unsafe {
                let mut sums = [(_mm256_setzero_si256(), _mm256_setzero_si256()); 4];
                for (src, out) in [(r0, &mut *y0), (r1, &mut *y1)] {
                    let mut y = [_mm256_setzero_si256(); 4];
                    for k in 0..4 {
                        let p = _mm256_loadu_si256(src.as_ptr().add(x + 8 * k).cast());
                        let (br, g) = (_mm256_and_si256(p, low), _mm256_and_si256(_mm256_srli_epi32::<8>(p), low));
                        sums[k] = (_mm256_add_epi32(sums[k].0, br), _mm256_add_epi32(sums[k].1, g));
                        y[k] = _mm256_srli_epi32::<8>(mix(br, g, y_br, y_g, y_add));
                    }
                    let y = _mm256_packus_epi16(_mm256_packs_epi32(y[0], y[1]), _mm256_packs_epi32(y[2], y[3]));
                    _mm256_storeu_si256(out.as_mut_ptr().add(x).cast(), _mm256_permutevar8x32_epi32(y, order));
                }
                let mut c = [_mm256_setzero_si256(); 2];
                for k in 0..2 {
                    let join = |a, b| _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_hadd_epi32(a, b));
                    let (br, g) = (join(sums[2 * k].0, sums[2 * k + 1].0), join(sums[2 * k].1, sums[2 * k + 1].1));
                    let u = _mm256_srai_epi32::<10>(mix(br, g, u_br, u_g, c_add));
                    let v = _mm256_srai_epi32::<10>(mix(br, g, v_br, v_g, c_add));
                    c[k] = _mm256_or_si256(u, _mm256_slli_epi32::<8>(v));
                }
                let c = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packus_epi32(c[0], c[1]));
                _mm256_storeu_si256(uv.as_mut_ptr().add(x).cast(), c);
            }
        }
        n
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::codec::yuv420_to_rgba;
    use crate::h264::{H264Decoder, VideoDecoder};
    use crate::stream::latency::scene;
    use std::time::Instant;

    /// Segundos de procesador gastados por este programa.
    fn cpu_secs() -> f64 {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut a, mut b, mut k, mut u) = (z, z, z, z);
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
        let s = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
        s(k) + s(u)
    }

    /// Imagen quieta en la que solo se escribe: cambia una letra cada vez.
    fn still(i: usize) -> Frame {
        let mut f = scene(0);
        for n in 0..=i {
            for y in 0..14 {
                for x in 0..8 {
                    let o = ((500 + y) * 1920 + 400 + n * 10 + x) * 4;
                    f.bgra[o..o + 3].fill(if (x + y + n) % 3 == 0 { 250 } else { 30 });
                }
            }
        }
        f
    }

    /// Como un juego: toda la pantalla se mueve, con grano.
    fn game(i: usize, grain: u32) -> Frame {
        let mut bgra = vec![255u8; 1920 * 1080 * 4];
        let mut seed = 12345u32 + i as u32 * 77;
        let wave: Vec<f32> = (0..4096).map(|a| (a as f32 * std::f32::consts::TAU / 4096.0).sin()).collect();
        let s = |a: usize| wave[a % 4096];
        for y in 0..1080 {
            for x in 0..1920 {
                let (px, py) = (x + i * 13, y + i * 5);
                let v = 40.0 * s(px * 9 + py * 4) + 30.0 * s(px * 60) * s(py * 47) + 15.0 * s(px * 310 + py * 170);
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = ((seed >> 24) % grain) as f32;
                let o = (y * 1920 + x) * 4;
                bgra[o] = (110.0 + v * 0.7 + n + 25.0 * s(py * 6)) as u8;
                bgra[o + 1] = (120.0 + v + n) as u8;
                bgra[o + 2] = (115.0 + v * 0.8 + n + 25.0 * s(px * 5)) as u8;
            }
        }
        Frame { width: 1920, height: 1080, bgra }
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let e: u64 = a.iter().zip(b).map(|(a, b)| (*a as i64 - *b as i64).pow(2) as u64).sum();
        10.0 * (255.0f64 * 255.0 / (e as f64 / a.len() as f64).max(1e-3)).log10()
    }

    /// Ida y vuelta, para que no haya saltos.
    fn there_and_back(s: &[Frame], i: usize) -> &Frame {
        let k = i % (s.len() * 2 - 2);
        &s[if k < s.len() { k } else { 2 * s.len() - 2 - k }]
    }

    type Enc = Box<dyn FnMut(&Frame) -> Vec<u8>>;

    fn measure(name: &str, scenes: &[Frame], n: usize, mut enc: Enc) {
        let mut dec = H264Decoder::new().unwrap();
        let (mut ms, mut bytes, mut first, mut q, mut shown, mut cpu) = (vec![], 0, 0, vec![], None, 0.0);
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        for i in 0..n {
            let s = there_and_back(scenes, i);
            let c = cpu_secs();
            let t = Instant::now();
            let bits = enc(s);
            let took = t.elapsed().as_secs_f64() * 1000.0;
            cpu += cpu_secs() - c;
            if i == 0 { first = bits.len() } else { bytes += bits.len() }
            if !bits.is_empty() {
                ms.push(took);
                if let (_, Some(f)) = dec.decode(&bits) {
                    shown = Some((0..1080).flat_map(|r| f.y[r * f.strides.0..][..1920].iter().copied()).collect::<Vec<u8>>());
                }
            }
            if i % 4 == 0 {
                bgra_to_nv12(&s.bgra, 1920, (1920, 1080), &mut nv);
                q.push(shown.as_ref().map_or(0.0, |y| psnr(y, &nv[..1920 * 1080])));
            }
        }
        let done = ms.len();
        ms.sort_by(f64::total_cmp);
        let min = q.iter().skip(2).copied().fold(f64::MAX, f64::min);
        println!("{name:<44} {:>5.1} ms (95 % {:>5.1}, min {:>5.1}) cpu {:>5.1} ms  {done}/{n}  1a {:>4} KB, resto {:>6.1} KB  PSNR {:.1} (min {min:.1})",
            ms[done / 2], ms[done * 95 / 100], ms[0], cpu * 1000.0 / n as f64, first / 1000, bytes as f64 / 1000.0 / (n - 1) as f64, q.iter().sum::<f64>() / q.len() as f64);
    }

    fn windows(bps: u32, fps: f32) -> Enc {
        let mut m = mf::MfSoft::new((1920, 1080), bps, fps).unwrap();
        Box::new(move |f| m.encode(f).unwrap())
    }

    fn open(bps: u32, fps: f32) -> Enc {
        let mut e = Encoder::new(1920, 1080, bps, fps).unwrap();
        Box::new(move |f| e.encode(f).unwrap())
    }

    fn all_scenes() -> [(&'static str, Vec<Frame>); 4] {
        [
            ("texto que se mueve", (0..16).map(scene).collect()),
            ("casi quieto", (0..16).map(still).collect()),
            ("juego", (0..16).map(|i| game(i, 9)).collect()),
            ("juego con grano", (0..16).map(|i| game(i, 30)).collect()),
        ]
    }

    /// Deja al programa solo con unos cuantos núcleos: `NUCLEOS=4`.
    fn cores() {
        if let Ok(n) = std::env::var("NUCLEOS") {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessAffinityMask};
            unsafe { SetProcessAffinityMask(GetCurrentProcess(), (1 << n.parse::<u32>().unwrap()) - 1) };
            println!("con {n} procesadores");
        }
    }

    /// `KBPS=8000 SIN=1 NUCLEOS=4`: tasa, sin OpenH264 y con menos procesadores.
    #[test]
    #[ignore]
    fn compara() {
        cores();
        let bps = std::env::var("KBPS").map_or(8_000_000, |v| v.parse::<u32>().unwrap() * 1000);
        for (name, s) in all_scenes() {
            println!("--- {name}, {} kbps", bps / 1000);
            if std::env::var("SIN").is_err() {
                measure("OpenH264", &s, 20, open(bps, 30.0));
            }
            measure("Windows", &s, 60, windows(bps, 30.0));
        }
    }

    fn luma_psnr(f: &crate::h264::Frame, s: &Frame, nv: &mut [u8]) -> f64 {
        bgra_to_nv12(&s.bgra, 1920, (1920, 1080), nv);
        let y: Vec<u8> = (0..1080).flat_map(|r| f.y[r * f.strides.0..][..1920].iter().copied()).collect();
        psnr(&y, &nv[..1920 * 1080])
    }

    /// Si un corte de tasa se obedece, con una imagen que gasta todo lo que le den.
    #[test]
    #[ignore]
    fn tasa() {
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        for (name, hard) in all_scenes() {
            println!("{name}");
            let mut m = mf::MfSoft::new((1920, 1080), 8_000_000, 30.0).unwrap();
            let mut dec = H264Decoder::new().unwrap();
            for bps in [8_000_000u32, 1_000_000, 4_000_000, 500_000, 12_000_000] {
                m.retune(bps, 30.0);
                let (mut a, mut b, mut q, mut key, mut most) = (0, 0, 0.0, 0, 0);
                for i in 0..60 {
                    if i == 50 {
                        m.force_keyframe();
                    }
                    let s = there_and_back(&hard, i);
                    let bits = m.encode(s).unwrap();
                    if i < 10 { a += bits.len() } else if i < 50 { b += bits.len() } else if i == 50 { key = bits.len() }
                    if i != 50 { most = most.max(bits.len()) }
                    if let (_, Some(f)) = dec.decode(&bits) && i == 49 {
                        q = luma_psnr(&f, s, &mut nv);
                    }
                }
                println!("  pedidos {:>5} kbps: las 10 primeras {:>6} kbps, luego {:>6} kbps, la mayor {} KB, PSNR {q:.1}, clave {} KB", bps / 1000, a * 24 / 1000, b * 6 / 1000, most / 1000, key / 1000);
            }
        }
    }

    /// El codificador de Windows, si este PC lo tiene.
    fn have(size: (usize, usize)) -> Option<mf::MfSoft> {
        mf::MfSoft::new(size, 8_000_000, 30.0).inspect_err(|e| println!("sin codificador de Windows: {e:#}")).ok()
    }

    #[test]
    fn colores_como_openh264() {
        use openh264::formats::{BgraSliceU8, YUVBuffer, YUVSource as _};
        // 70 de ancho: 64 van con AVX2 y el resto sin él.
        let (w, h) = (70, 6);
        let bgra: Vec<u8> = (0..w * h * 4).map(|i| (i * i * 31 + i * 7) as u8).chain([0; 16]).collect();
        let mut out = vec![0u8; w * h * 3 / 2];
        bgra_to_nv12(&bgra, w, (w, h), &mut out);
        let mut plain = vec![0u8; w * h * 3 / 2];
        let (l, c) = plain.split_at_mut(w * h);
        for i in 0..h / 2 {
            let row = |y: usize| bgra[y * w * 4..][..w * 4].as_chunks::<4>().0;
            let (y0, y1) = l[2 * i * w..][..2 * w].split_at_mut(w);
            rows(row(2 * i), row(2 * i + 1), y0, y1, &mut c[i * w..][..w]);
        }
        assert!(out == plain, "AVX2 no da lo mismo");
        let mut yuv = YUVBuffer::new(w, h);
        yuv.read_bgra8(BgraSliceU8::new(&bgra[..w * h * 4], (w, h)));
        let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
        assert!(out.iter().zip(yuv.y()).all(|(a, b)| near(*a, *b)));
        for i in 0..w * h / 4 {
            assert!(near(out[w * h + 2 * i], yuv.u()[i]) && near(out[w * h + 2 * i + 1], yuv.v()[i]), "color {i}");
        }
    }

    /// Cada imagen sale ya, es la suya y con sus colores, con los dos decodificadores.
    #[test]
    fn se_ve_cada_imagen() {
        let Some(mut m) = have((1920, 1080)) else { return };
        let mut soft = H264Decoder::new().unwrap();
        let mut hard = crate::mf_h264::MfDecoder::new(false).unwrap();
        let mut px = vec![0u8; 1920 * 1080 * 4];
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        for i in 0..24 {
            let s = if i < 12 { scene(i) } else { game(i, 9) };
            if i == 6 {
                m.force_keyframe();
            }
            let bits = m.encode(&s).unwrap();
            let has = |kind: u8| bits.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == kind);
            // La 12 es otra pantalla: puede ir entera o no.
            assert!(i == 12 || has(5) == (i == 0 || i == 6), "imagen {i}");
            assert!(!has(5) || has(7) && has(8), "clave {i} sin cabecera");
            for (name, f) in [("OpenH264", soft.decode(&bits).1), ("Windows", VideoDecoder::decode(&mut hard, &bits).1)] {
                let f = f.unwrap_or_else(|| panic!("{name}: no sale la imagen {i}"));
                assert_eq!((f.width, f.height), (1920, 1080));
                let q = luma_psnr(&f, &s, &mut nv);
                assert!(q > 32.0, "{name}, imagen {i}: {q}");
                yuv420_to_rgba(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut px);
                // Media de un trozo del fondo.
                let mean = |v: &[u8], k: usize| (0..32 * 32).map(|p| v[((500 + p / 32) * 1920 + 100 + p % 32) * 4 + k] as i32).sum::<i32>() / 1024;
                for k in 0..3 {
                    assert!((mean(&px, k) - mean(&s.bgra, 2 - k)).abs() < 6, "{name}, imagen {i}: color");
                }
            }
        }
    }

    #[test]
    fn otros_tamanos() {
        for (w, h) in [(3840, 2160), (1365, 767), (2560, 1440), (1080, 1920), (800, 600)] {
            let out = out_size(w, h);
            let Some(mut m) = have(out) else { return };
            let bgra = (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 128, 255]).collect();
            let bits = m.encode(&Frame { width: w, height: h, bgra }).unwrap();
            let mut dec = H264Decoder::new().unwrap();
            let f = dec.decode(&bits).1.unwrap();
            assert_eq!((f.width, f.height), out);
            let mut px = vec![0u8; out.0 * out.1 * 4];
            yuv420_to_rgba(f.y, f.u, f.v, out, f.strides, &mut px);
            for (x, y) in [(out.0 / 4, out.1 / 3), (out.0 * 3 / 4, out.1 - 3)] {
                let p = &px[(y * out.0 + x) * 4..];
                let ok = |a: u8, b: usize| (a as i32 - b as i32).abs() < 8;
                assert!(ok(p[0], 128) && ok(p[1], y * 255 / out.1) && ok(p[2], x * 255 / out.0), "{w}x{h}: {:?}", &p[..3]);
            }
        }
    }

    #[test]
    fn un_corte_de_tasa_se_obedece() {
        let Some(mut m) = have((1920, 1080)) else { return };
        let s: Vec<_> = (0..6).map(|i| game(i, 30)).collect();
        let mut sent = |bps: u32| {
            m.retune(bps, 30.0);
            (0..15).map(|i| m.encode(there_and_back(&s, i)).unwrap().len()).skip(5).sum::<usize>() * 8 * 3
        };
        sent(8_000_000);
        let (cut, back) = (sent(2_000_000), sent(10_000_000));
        assert!(cut < 2_600_000 && back > cut, "{cut} y {back}");
    }

    #[test]
    fn si_falla_sigue_openh264() {
        if have((1920, 1080)).is_none() {
            return;
        }
        let f = scene(0);
        let mut e = SoftEncoder::new(1920, 1080, 8_000_000, 30.0).unwrap();
        assert!(e.fast() && e.retune(4_000_000, 60.0) && !e.encode(&f).unwrap().is_empty());
        if let Inner::Windows(m) = &mut e.inner {
            m.fail = true;
        }
        // La misma imagen sale, entera, con el otro, y ya no se vuelve a intentar.
        assert!(crate::rtc::has_idr(&e.encode(&f).unwrap()));
        assert!(!e.fast() && !e.retune(2_000_000, 30.0));
        assert!(!SoftEncoder::new(1920, 1080, 8_000_000, 30.0).unwrap().fast());
        mf::BROKEN.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Lo que cuesta cada parte, y con pantallas más grandes.
    #[test]
    #[ignore]
    fn partes() {
        cores();
        let med = |mut f: Box<dyn FnMut(usize)>| {
            let mut v: Vec<f64> = (0..40).map(|i| { let t = Instant::now(); f(i); t.elapsed().as_secs_f64() * 1000.0 }).collect();
            v.sort_by(f64::total_cmp);
            format!("{:.2} ms (95 % {:.2}, mín {:.2})", v[20], v[38], v[0])
        };
        let one = scene(0);
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        println!("a NV12, 1080p: {}", med(Box::new(move |_| bgra_to_nv12(&one.bgra, 1920, (1920, 1080), &mut nv))));
        for (w, h) in [(1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            // La escena repetida hasta llenar la pantalla.
            let s: Vec<Frame> = (0..8).map(|i| {
                let f = game(i, 9);
                let bgra = (0..h).flat_map(|y| (0..w).flat_map(|x| f.bgra[(y % 1080 * 1920 + x % 1920) * 4..][..4].to_vec()).collect::<Vec<u8>>()).collect();
                Frame { width: w, height: h, bgra }
            }).collect();
            let mut e = SoftEncoder::new(w, h, 12_000_000, 60.0).unwrap();
            let c = cpu_secs();
            let r = med(Box::new(move |i| drop(e.encode(there_and_back(&s, i)).unwrap())));
            println!("{w}x{h}: {r}, cpu {:.0} ms", (cpu_secs() - c) * 1000.0 / 40.0);
        }
    }
}
