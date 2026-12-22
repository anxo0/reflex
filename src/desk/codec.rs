//! Codificar y decodificar la imagen (fases 5 y 7 del plan).
//!
//! De momento todo va con OpenH264 por procesador, que funciona en cualquier PC: en el
//! que comparte, en modo «contenido de pantalla» y sin fotogramas B; en el que ayuda,
//! con el decodificador de Reflex (`src/h264.rs`), que oculta los errores en vez de
//! congelar la imagen. El codificador por tarjeta gráfica (Media Foundation) llegará
//! como mejora, con este de respaldo.

use anyhow::{Result, anyhow};
use openh264::OpenH264API;
use openh264::encoder::{BitRate, EncoderConfig, FrameRate, RateControlMode, UsageType};
use openh264::formats::{BgraSliceU8, YUVBuffer};

use crate::capture::Frame;
use crate::h264::H264Decoder;

/// Ancho máximo que se envía. Las pantallas 2K (2560) van enteras; por encima (4K) se
/// reduce a la mitad: con OpenH264 por software no llegaría a 30 fps.
pub const MAX_WIDTH: usize = 2560;

pub struct Encoder {
    enc: openh264::encoder::Encoder,
    yuv: YUVBuffer,
    width: usize,
    height: usize,
    pub bitrate: u32,
    pub fps: f32,
    scaled: Vec<u8>,
}

impl Encoder {
    pub fn new(src_width: usize, src_height: usize, bitrate: u32, fps: f32) -> Result<Self> {
        let (width, height) = out_size(src_width, src_height);
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps))
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .skip_frames(true)
            // Varios hilos: con uno solo, una pantalla grande no llega a 30 fps.
            .num_threads(std::thread::available_parallelism().map(|n| n.get().min(4) as u16).unwrap_or(2));
        let enc = openh264::encoder::Encoder::with_api_config(OpenH264API::from_source(), config).map_err(|e| anyhow!("OpenH264: {e}"))?;
        Ok(Self { enc, yuv: YUVBuffer::new(width, height), width, height, bitrate, fps, scaled: Vec::new() })
    }

    /// Tamaño de la imagen que sale (puede ser menor que la capturada).
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Si este codificador sirve para imágenes de este tamaño.
    pub fn fits(&self, f: &Frame) -> bool {
        out_size(f.width, f.height) == (self.width, self.height)
    }

    pub fn force_keyframe(&mut self) {
        self.enc.force_intra_frame();
    }

    /// Codifica una imagen. Devuelve H.264 Annex B (vacío si el control de tasa la saltó).
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        if (f.width, f.height) == (self.width, self.height) {
            self.yuv.read_bgra8(BgraSliceU8::new(&f.bgra, (f.width, f.height)));
        } else {
            half(&f.bgra, f.width, f.height, &mut self.scaled);
            self.yuv.read_bgra8(BgraSliceU8::new(&self.scaled, (self.width, self.height)));
        }
        Ok(self.enc.encode(&self.yuv).map_err(|e| anyhow!("OpenH264: {e}"))?.to_vec())
    }
}

fn out_size(w: usize, h: usize) -> (usize, usize) {
    if w > MAX_WIDTH { ((w / 2) & !1, (h / 2) & !1) } else { (w & !1, h & !1) }
}

/// Reduce a la mitad promediando cada bloque de 2x2 (el texto aguanta mejor que
/// saltándose píxeles).
fn half(src: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    let (ow, oh) = ((w / 2) & !1, (h / 2) & !1);
    out.resize(ow * oh * 4, 0);
    for y in 0..oh {
        let r0 = &src[(2 * y) * w * 4..];
        let r1 = &src[(2 * y + 1) * w * 4..];
        let o = &mut out[y * ow * 4..(y + 1) * ow * 4];
        for x in 0..ow {
            for k in 0..4 {
                let s = r0[8 * x + k] as u16 + r0[8 * x + 4 + k] as u16 + r1[8 * x + k] as u16 + r1[8 * x + 4 + k] as u16;
                o[4 * x + k] = (s / 4) as u8;
            }
        }
    }
}

/// Imagen decodificada lista para la textura.
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

pub struct Decoder {
    dec: H264Decoder,
}

impl Decoder {
    pub fn new() -> Result<Self> {
        Ok(Self { dec: H264Decoder::new()? })
    }

    /// Decodifica un fotograma. `Ok(None)` si aún no hay imagen; `Err` si faltan
    /// datos de referencia y conviene pedir un fotograma clave.
    pub fn decode(&mut self, data: &[u8], out: &mut Rgba) -> Result<bool> {
        let (state, frame) = self.dec.decode(data);
        match frame {
            Some(f) => {
                out.width = f.width;
                out.height = f.height;
                out.pixels.resize(f.width * f.height * 4, 0);
                yuv420_to_rgba(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut out.pixels);
                Ok(true)
            }
            None if state != 0 => Err(anyhow!("decodificador: estado {state:#x}")),
            None => Ok(false),
        }
    }
}

/// YUV 4:2:0 (BT.601, rango limitado) a RGBA, con enteros.
pub fn yuv420_to_rgba(y: &[u8], u: &[u8], v: &[u8], (w, h): (usize, usize), (ys, us, vs): (usize, usize, usize), out: &mut [u8]) {
    for row in 0..h {
        let yr = &y[row * ys..row * ys + w];
        let ur = &u[(row / 2) * us..];
        let vr = &v[(row / 2) * vs..];
        let o = &mut out[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let c = (yr[col] as i32 - 16) * 298;
            let d = ur[col / 2] as i32 - 128;
            let e = vr[col / 2] as i32 - 128;
            let r = (c + 409 * e + 128) >> 8;
            let g = (c - 100 * d - 208 * e + 128) >> 8;
            let b = (c + 516 * d + 128) >> 8;
            o[4 * col] = r.clamp(0, 255) as u8;
            o[4 * col + 1] = g.clamp(0, 255) as u8;
            o[4 * col + 2] = b.clamp(0, 255) as u8;
            o[4 * col + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codifica_y_decodifica() {
        let (w, h) = (320, 240);
        let mut bgra = vec![0u8; w * h * 4];
        for (i, p) in bgra.chunks_mut(4).enumerate() {
            let (x, y) = (i % w, i / w);
            p.copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
        }
        let frame = Frame { width: w, height: h, bgra };
        let mut enc = Encoder::new(w, h, 1_000_000, 30.0).unwrap();
        let mut dec = Decoder::new().unwrap();
        let mut out = Rgba { width: 0, height: 0, pixels: Vec::new() };
        let mut shown = false;
        for _ in 0..5 {
            let bits = enc.encode(&frame).unwrap();
            if !bits.is_empty() && dec.decode(&bits, &mut out).unwrap() {
                shown = true;
            }
        }
        assert!(shown);
        assert_eq!((out.width, out.height), (w, h));
        // El píxel (160, 120) era B=160, G=120, R=128: sale en RGBA parecido.
        let i = (120 * w + 160) * 4;
        let p = &out.pixels[i..i + 4];
        assert!((p[0] as i32 - 128).abs() < 12 && (p[1] as i32 - 120).abs() < 12 && (p[2] as i32 - 160).abs() < 12, "{p:?}");
    }

    #[test]
    fn reduce_4k_a_la_mitad() {
        assert_eq!(out_size(3840, 2160), (1920, 1080));
        assert_eq!(out_size(1920, 1080), (1920, 1080));
        assert_eq!(out_size(1365, 767), (1364, 766));
    }
}
