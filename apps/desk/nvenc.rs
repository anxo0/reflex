//! Codificador de NVIDIA (NVENC) hablando directamente con el controlador, como hacen
//! OBS o Sunshine: el de Media Foundation no arranca en muchos portátiles con dos
//! tarjetas. La DLL viene con el controlador de NVIDIA; si no está, no hay NVENC.

use std::collections::HashMap;
use std::ffi::c_void;

use anyhow::{Context as _, Result, bail};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::core::Interface as _;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

use crate::nvenc_sys::*;

pub struct Nvenc {
    api: NV_ENCODE_API_FUNCTION_LIST,
    enc: *mut c_void,
    config: Box<NV_ENC_CONFIG>,
    init: NV_ENC_INITIALIZE_PARAMS,
    out: NV_ENC_OUTPUT_PTR,
    /// Texturas ya registradas en NVENC (la textura se guarda para que no muera antes).
    inputs: HashMap<usize, (ID3D11Texture2D, NV_ENC_REGISTERED_PTR)>,
    size: (u32, u32),
    fps: u32,
}

fn ok(s: NVENCSTATUS, what: &str) -> Result<()> {
    if s as i32 != 0 {
        bail!("NVENC: {what}: {s:?}");
    }
    Ok(())
}

/// Tabla de funciones de la DLL del controlador.
fn load() -> Result<NV_ENCODE_API_FUNCTION_LIST> {
    unsafe {
        let name: Vec<u16> = "nvEncodeAPI64.dll\0".encode_utf16().collect();
        let lib = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if lib.is_null() {
            bail!("no está el controlador de NVIDIA");
        }
        let f = GetProcAddress(lib, c"NvEncodeAPICreateInstance".as_ptr().cast()).context("la DLL de NVENC no es la esperada")?;
        let create: unsafe extern "C" fn(*mut NV_ENCODE_API_FUNCTION_LIST) -> NVENCSTATUS = std::mem::transmute(f);
        let mut api: NV_ENCODE_API_FUNCTION_LIST = std::mem::zeroed();
        api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        ok(create(&mut api), "controlador demasiado antiguo")?;
        Ok(api)
    }
}

impl Nvenc {
    pub fn new(device: &ID3D11Device, (w, h): (usize, usize), bitrate: u32, fps: f32) -> Result<Self> {
        unsafe {
            let api = load()?;
            let mut open: NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS = std::mem::zeroed();
            open.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
            open.deviceType = NV_ENC_DEVICE_TYPE::NV_ENC_DEVICE_TYPE_DIRECTX;
            open.device = device.as_raw();
            open.apiVersion = NVENCAPI_VERSION;
            let mut enc = std::ptr::null_mut();
            let s = api.nvEncOpenEncodeSessionEx.context("NVENC incompleto")?(&mut open, &mut enc);
            let mut me = Self { api, enc, config: Box::new(std::mem::zeroed()), init: std::mem::zeroed(), out: std::ptr::null_mut(), inputs: HashMap::new(), size: (w as u32, h as u32), fps: fps.round() as u32 };
            // Aunque falle, a veces deja la sesión abierta: `me` la cierra al soltarse.
            ok(s, "abrir la sesión")?;

            let tuning = NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
            let mut preset: Box<NV_ENC_PRESET_CONFIG> = Box::new(std::mem::zeroed());
            preset.version = NV_ENC_PRESET_CONFIG_VER;
            preset.presetCfg.version = NV_ENC_CONFIG_VER;
            ok(me.api.nvEncGetEncodePresetConfigEx.context("NVENC incompleto")?(enc, NV_ENC_CODEC_H264_GUID, NV_ENC_PRESET_P3_GUID, tuning, &mut *preset), "leer los ajustes")?;
            *me.config = preset.presetCfg;
            let c = &mut *me.config;
            c.version = NV_ENC_CONFIG_VER;
            c.profileGUID = NV_ENC_H264_PROFILE_HIGH_GUID;
            // Fotogramas clave solo cuando los pide el otro PC, y sin fotogramas B.
            c.gopLength = u32::MAX;
            c.frameIntervalP = 1;
            c.rcParams.rateControlMode = NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_CBR;
            c.rcParams.set_zeroReorderDelay(1);
            let h264 = &mut c.encodeCodecConfig.h264Config;
            h264.idrPeriod = u32::MAX;
            h264.set_repeatSPSPPS(1);
            me.rate(bitrate);

            let i = &mut me.init;
            i.version = NV_ENC_INITIALIZE_PARAMS_VER;
            i.encodeGUID = NV_ENC_CODEC_H264_GUID;
            i.presetGUID = NV_ENC_PRESET_P3_GUID;
            i.tuningInfo = tuning;
            (i.encodeWidth, i.encodeHeight, i.darWidth, i.darHeight) = (w as u32, h as u32, w as u32, h as u32);
            (i.frameRateNum, i.frameRateDen) = (me.fps, 1);
            i.enablePTD = 1;
            i.encodeConfig = &mut *me.config;
            ok(me.api.nvEncInitializeEncoder.context("NVENC incompleto")?(enc, &mut me.init), "arrancar")?;

            let mut b: NV_ENC_CREATE_BITSTREAM_BUFFER = std::mem::zeroed();
            b.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
            ok(me.api.nvEncCreateBitstreamBuffer.context("NVENC incompleto")?(enc, &mut b), "crear la salida")?;
            me.out = b.bitstreamBuffer;
            Ok(me)
        }
    }

    /// Tasa constante con un margen de dos imágenes: ninguna pesa tanto como para
    /// retrasar a las siguientes en la red.
    fn rate(&mut self, bitrate: u32) {
        let rc = &mut self.config.rcParams;
        (rc.averageBitRate, rc.maxBitRate) = (bitrate, bitrate);
        rc.vbvBufferSize = bitrate / self.fps.max(1) * 2;
        rc.vbvInitialDelay = rc.vbvBufferSize;
    }

    pub fn set_bitrate(&mut self, bitrate: u32) -> bool {
        self.rate(bitrate);
        unsafe {
            let mut r: NV_ENC_RECONFIGURE_PARAMS = std::mem::zeroed();
            r.version = NV_ENC_RECONFIGURE_PARAMS_VER;
            r.reInitEncodeParams = self.init;
            self.api.nvEncReconfigureEncoder.is_some_and(|f| f(self.enc, &mut r) as i32 == 0)
        }
    }

    fn register(&mut self, tex: &ID3D11Texture2D) -> Result<NV_ENC_REGISTERED_PTR> {
        let key = tex.as_raw() as usize;
        if let Some((_, r)) = self.inputs.get(&key) {
            return Ok(*r);
        }
        unsafe {
            let mut r: NV_ENC_REGISTER_RESOURCE = std::mem::zeroed();
            r.version = NV_ENC_REGISTER_RESOURCE_VER;
            r.resourceType = NV_ENC_INPUT_RESOURCE_TYPE::NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
            (r.width, r.height) = self.size;
            r.resourceToRegister = tex.as_raw();
            r.bufferFormat = NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_NV12;
            r.bufferUsage = NV_ENC_BUFFER_USAGE::NV_ENC_INPUT_IMAGE;
            ok(self.api.nvEncRegisterResource.context("NVENC incompleto")?(self.enc, &mut r), "registrar la textura")?;
            self.inputs.insert(key, (tex.clone(), r.registeredResource));
            Ok(r.registeredResource)
        }
    }

    pub fn encode(&mut self, nv12: &ID3D11Texture2D, key: bool) -> Result<Vec<u8>> {
        let reg = self.register(nv12)?;
        unsafe {
            let mut m: NV_ENC_MAP_INPUT_RESOURCE = std::mem::zeroed();
            m.version = NV_ENC_MAP_INPUT_RESOURCE_VER;
            m.registeredResource = reg;
            ok(self.api.nvEncMapInputResource.context("NVENC incompleto")?(self.enc, &mut m), "usar la textura")?;
            let r = self.encode_mapped(&m, key);
            if let Some(f) = self.api.nvEncUnmapInputResource {
                f(self.enc, m.mappedResource);
            }
            r
        }
    }

    unsafe fn encode_mapped(&mut self, m: &NV_ENC_MAP_INPUT_RESOURCE, key: bool) -> Result<Vec<u8>> {
        unsafe {
            let mut p: Box<NV_ENC_PIC_PARAMS> = Box::new(std::mem::MaybeUninit::zeroed().assume_init());
            p.version = NV_ENC_PIC_PARAMS_VER;
            (p.inputWidth, p.inputHeight) = self.size;
            p.inputPitch = self.size.0;
            p.inputBuffer = m.mappedResource;
            p.bufferFmt = m.mappedBufferFmt;
            p.outputBitstream = self.out;
            p.pictureStruct = NV_ENC_PIC_STRUCT::NV_ENC_PIC_STRUCT_FRAME;
            if key {
                p.encodePicFlags = NV_ENC_PIC_FLAGS::NV_ENC_PIC_FLAG_FORCEIDR as u32 | NV_ENC_PIC_FLAGS::NV_ENC_PIC_FLAG_OUTPUT_SPSPPS as u32;
            }
            ok(self.api.nvEncEncodePicture.context("NVENC incompleto")?(self.enc, &mut *p), "codificar")?;
            let mut l: NV_ENC_LOCK_BITSTREAM = std::mem::zeroed();
            l.version = NV_ENC_LOCK_BITSTREAM_VER;
            l.outputBitstream = self.out;
            // Espera aquí a que termine esta imagen.
            ok(self.api.nvEncLockBitstream.context("NVENC incompleto")?(self.enc, &mut l), "recoger la imagen")?;
            let bits = std::slice::from_raw_parts(l.bitstreamBufferPtr as *const u8, l.bitstreamSizeInBytes as usize).to_vec();
            ok(self.api.nvEncUnlockBitstream.context("NVENC incompleto")?(self.enc, self.out), "soltar la imagen")?;
            Ok(bits)
        }
    }
}

impl Drop for Nvenc {
    fn drop(&mut self) {
        if self.enc.is_null() {
            return;
        }
        unsafe {
            if let Some(f) = self.api.nvEncUnregisterResource {
                for (_, r) in self.inputs.values() {
                    f(self.enc, *r);
                }
            }
            if let (Some(f), false) = (self.api.nvEncDestroyBitstreamBuffer, self.out.is_null()) {
                f(self.enc, self.out);
            }
            if let Some(f) = self.api.nvEncDestroyEncoder {
                f(self.enc);
            }
        }
    }
}
