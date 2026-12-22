//! Lo justo de GStreamer para leer la imagen y el sonido. Se carga al usarlo, así que no
//! hace falta para compilar ni para abrir la app: viene con el escritorio de Ubuntu.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use libloading::Library;

type Ptr = *mut c_void;

#[repr(C)]
struct MapInfo {
    memory: Ptr,
    flags: c_int,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [Ptr; 4],
    reserved: [Ptr; 4],
}

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

struct Api {
    parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut GError) -> Ptr,
    set_state: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    get_by_name: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    object_unref: unsafe extern "C" fn(Ptr),
    mini_unref: unsafe extern "C" fn(Ptr),
    try_pull: unsafe extern "C" fn(Ptr, u64) -> Ptr,
    is_eos: unsafe extern "C" fn(Ptr) -> c_int,
    push: unsafe extern "C" fn(Ptr, Ptr) -> c_int,
    level: unsafe extern "C" fn(Ptr) -> u64,
    buffer_new: unsafe extern "C" fn(Ptr, usize, Ptr) -> Ptr,
    buffer_fill: unsafe extern "C" fn(Ptr, usize, *const u8, usize) -> usize,
    get_bus: unsafe extern "C" fn(Ptr) -> Ptr,
    bus_pop: unsafe extern "C" fn(Ptr, c_int) -> Ptr,
    parse_error: unsafe extern "C" fn(Ptr, *mut *mut GError, *mut *mut c_char),
    sample_buffer: unsafe extern "C" fn(Ptr) -> Ptr,
    sample_caps: unsafe extern "C" fn(Ptr) -> Ptr,
    caps_structure: unsafe extern "C" fn(Ptr, u32) -> Ptr,
    get_int: unsafe extern "C" fn(Ptr, *const c_char, *mut c_int) -> c_int,
    map: unsafe extern "C" fn(Ptr, *mut MapInfo, c_int) -> c_int,
    unmap: unsafe extern "C" fn(Ptr, *mut MapInfo),
    error_free: unsafe extern "C" fn(*mut GError),
    free: unsafe extern "C" fn(Ptr),
}

const STATE_NULL: c_int = 1;
const STATE_PLAYING: c_int = 4;
const MESSAGE_ERROR: c_int = 2;
const MAP_READ: c_int = 1;

fn load() -> Result<Api> {
    unsafe {
        // Las bibliotecas se quedan cargadas hasta que se cierra la app.
        let open = |name: &str| -> Result<&'static Library> { Ok(Box::leak(Box::new(Library::new(name).with_context(|| format!("falta {name}"))?))) };
        let (glib, gst, app) = (open("libglib-2.0.so.0")?, open("libgstreamer-1.0.so.0")?, open("libgstapp-1.0.so.0")?);
        macro_rules! f {
            ($lib:expr, $name:literal) => {
                *$lib.get(concat!($name, "\0").as_bytes())?
            };
        }
        let init: unsafe extern "C" fn(*mut c_int, *mut Ptr, *mut *mut GError) -> c_int = f!(gst, "gst_init_check");
        if init(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            bail!("GStreamer no arranca");
        }
        Ok(Api {
            parse_launch: f!(gst, "gst_parse_launch"),
            set_state: f!(gst, "gst_element_set_state"),
            get_by_name: f!(gst, "gst_bin_get_by_name"),
            object_unref: f!(gst, "gst_object_unref"),
            mini_unref: f!(gst, "gst_mini_object_unref"),
            try_pull: f!(app, "gst_app_sink_try_pull_sample"),
            is_eos: f!(app, "gst_app_sink_is_eos"),
            push: f!(app, "gst_app_src_push_buffer"),
            level: f!(app, "gst_app_src_get_current_level_bytes"),
            buffer_new: f!(gst, "gst_buffer_new_allocate"),
            buffer_fill: f!(gst, "gst_buffer_fill"),
            get_bus: f!(gst, "gst_element_get_bus"),
            bus_pop: f!(gst, "gst_bus_pop_filtered"),
            parse_error: f!(gst, "gst_message_parse_error"),
            sample_buffer: f!(gst, "gst_sample_get_buffer"),
            sample_caps: f!(gst, "gst_sample_get_caps"),
            caps_structure: f!(gst, "gst_caps_get_structure"),
            get_int: f!(gst, "gst_structure_get_int"),
            map: f!(gst, "gst_buffer_map"),
            unmap: f!(gst, "gst_buffer_unmap"),
            error_free: f!(glib, "g_error_free"),
            free: f!(glib, "g_free"),
        })
    }
}

fn api() -> Result<&'static Api> {
    static API: OnceLock<std::result::Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| load().map_err(|e| format!("{e:#}"))).as_ref().map_err(|e| anyhow!("GStreamer: {e}"))
}

unsafe fn take_error(api: &Api, e: *mut GError) -> String {
    if e.is_null() {
        return "error desconocido".into();
    }
    unsafe {
        let text = CStr::from_ptr((*e).message).to_string_lossy().into_owned();
        (api.error_free)(e);
        text
    }
}

/// Una tubería con un extremo nuestro llamado `s`: un `appsink` del que se lee o un
/// `appsrc` en el que se escribe.
pub struct Pipeline {
    writes: bool,
    api: &'static Api,
    pipe: Ptr,
    sink: Ptr,
}

// GStreamer admite usar los elementos desde cualquier hilo.
unsafe impl Send for Pipeline {}

impl Pipeline {
    pub fn play(description: &str) -> Result<Self> {
        let api = api()?;
        let text = CString::new(description)?;
        unsafe {
            let mut err = std::ptr::null_mut();
            let pipe = (api.parse_launch)(text.as_ptr(), &mut err);
            if pipe.is_null() {
                bail!("GStreamer: {}", take_error(api, err));
            }
            if !err.is_null() {
                let e = take_error(api, err);
                (api.object_unref)(pipe);
                bail!("GStreamer: {e}");
            }
            let sink = (api.get_by_name)(pipe, c"s".as_ptr());
            let p = Self { writes: description.starts_with("appsrc"), api, pipe, sink };
            if sink.is_null() {
                bail!("GStreamer: la tubería no tiene salida");
            }
            if (api.set_state)(pipe, STATE_PLAYING) == 0 {
                bail!("GStreamer: {}", p.error().unwrap_or_else(|| "no arranca".into()));
            }
            Ok(p)
        }
    }

    /// Si la tubería ha fallado o se ha acabado, por qué.
    pub fn error(&self) -> Option<String> {
        unsafe {
            let bus = (self.api.get_bus)(self.pipe);
            let msg = (self.api.bus_pop)(bus, MESSAGE_ERROR);
            (self.api.object_unref)(bus);
            if !msg.is_null() {
                let (mut e, mut debug) = (std::ptr::null_mut(), std::ptr::null_mut());
                (self.api.parse_error)(msg, &mut e, &mut debug);
                (self.api.free)(debug as Ptr);
                (self.api.mini_unref)(msg);
                return Some(take_error(self.api, e));
            }
            (!self.writes && (self.api.is_eos)(self.sink) != 0).then(|| "se ha acabado".into())
        }
    }

    /// Bytes escritos que aún no ha recogido la tubería.
    pub fn queued(&self) -> usize {
        unsafe { (self.api.level)(self.sink) as usize }
    }

    /// Escribe un bloque, sin esperar. `false` si ya no lo admite.
    pub fn push(&self, data: &[u8]) -> bool {
        unsafe {
            let b = (self.api.buffer_new)(std::ptr::null_mut(), data.len(), std::ptr::null_mut());
            if b.is_null() {
                return false;
            }
            (self.api.buffer_fill)(b, 0, data.as_ptr(), data.len());
            (self.api.push)(self.sink, b) == 0 // se queda con el bloque
        }
    }

    /// Espera hasta `timeout` al siguiente bloque y se lo pasa a `read`, con el ancho y el
    /// alto (cero si es sonido). `None` si no llegó nada.
    pub fn pull<T>(&self, timeout: Duration, read: impl FnOnce(&[u8], usize, usize) -> T) -> Option<T> {
        unsafe {
            let sample = (self.api.try_pull)(self.sink, timeout.as_nanos() as u64);
            if sample.is_null() {
                return None;
            }
            let (mut w, mut h) = (0, 0);
            let caps = (self.api.sample_caps)(sample);
            if !caps.is_null() {
                let s = (self.api.caps_structure)(caps, 0);
                (self.api.get_int)(s, c"width".as_ptr(), &mut w);
                (self.api.get_int)(s, c"height".as_ptr(), &mut h);
            }
            let buffer = (self.api.sample_buffer)(sample);
            let mut info: MapInfo = std::mem::zeroed();
            let mut out = None;
            if !buffer.is_null() && (self.api.map)(buffer, &mut info, MAP_READ) != 0 {
                if !info.data.is_null() {
                    out = Some(read(std::slice::from_raw_parts(info.data, info.size), w.max(0) as usize, h.max(0) as usize));
                }
                (self.api.unmap)(buffer, &mut info);
            }
            (self.api.mini_unref)(sample);
            out
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        unsafe {
            (self.api.set_state)(self.pipe, STATE_NULL);
            if !self.sink.is_null() {
                (self.api.object_unref)(self.sink);
            }
            (self.api.object_unref)(self.pipe);
        }
    }
}
