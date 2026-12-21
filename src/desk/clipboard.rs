//! Portapapeles compartido entre los dos PC (solo texto Unicode).
//!
//! `ClipboardSync` arranca un hilo con una ventana solo de mensajes (`HWND_MESSAGE`)
//! que escucha `WM_CLIPBOARDUPDATE`. Cuando cambia el texto del portapapeles local
//! llama al callback con el texto (o con un aviso si pasa de 1 MB), y
//! `write_remote` escribe lo que llega del otro PC sin provocar eco.
//!
//! Contra los ecos hay tres defensas:
//! - el número de secuencia (`GetClipboardSequenceNumber`) que deja nuestra propia
//!   escritura se ignora;
//! - lo que escribimos lleva además un formato propio registrado (`ReflexDeskOwner`);
//! - se guarda un hash de lo último enviado o recibido y no se vuelve a mandar.
//!
//! Se respeta a los gestores de contraseñas: si el contenido lleva el formato
//! `ExcludeClipboardContentFromMonitorProcessing`, o `CanIncludeInClipboardHistory`
//! a 0, no se manda nada.
//!
//! # Mensaje de red
//!
//! Va por el canal fiable y ordenado `ctl`. El canal de datos de WebRTC no admite
//! mensajes de más de 64 KB, así que el texto se parte en trozos de como mucho
//! `CHUNK_BYTES` bytes UTF-8 (cortando siempre entre caracteres). Cada trozo es
//! un JSON:
//!
//! ```text
//! {"t":"clip","id":7,"part":0,"parts":3,"text":"..."}
//! ```
//!
//! - `t`: siempre `"clip"`. Los mensajes JSON del canal `ctl` se distinguen por
//!   `t`, así que `"clip"` queda reservado para el portapapeles. Los mensajes
//!   binarios del canal no deben empezar por `{`.
//! - `id`: número del envío (lo lleva quien manda, creciente), para no mezclar
//!   trozos de dos textos.
//! - `part` y `parts`: número del trozo (desde 0) y cuántos hay.
//! - `text`: el trozo de texto.
//!
//! Con `encode` se generan los trozos, con `decode` se lee uno y `Reassembler`
//! junta los trozos hasta tener el texto entero.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener,
    SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WNDCLASSW,
};

/// Texto más grande que se pasa al otro PC (en bytes UTF-8).
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// Tamaño máximo de cada trozo de texto en un mensaje (bytes UTF-8). Aunque todo
/// fueran caracteres de control escapados como `\u0000` (6 bytes cada uno), el
/// mensaje cabe de sobra en los 64 KB del canal de datos.
pub const CHUNK_BYTES: usize = 8 * 1024;

/// Etiqueta de los mensajes de portapapeles en el canal `ctl`.
pub const TAG: &str = "clip";

/// Formato de texto Unicode de Windows (`CF_UNICODETEXT`).
const CF_UNICODETEXT: u32 = 13;

/// Reintentos al abrir el portapapeles si otra aplicación lo tiene abierto.
const OPEN_RETRIES: u32 = 3;
const OPEN_RETRY_WAIT: Duration = Duration::from_millis(50);

/// Lo que avisa `ClipboardSync` cuando cambia el portapapeles local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardEvent {
    /// Texto nuevo que hay que mandar al otro PC.
    Text(String),
    /// El texto copiado pasa de `MAX_TEXT_BYTES`: no se manda y hay que avisar a
    /// quien lo copió («El texto copiado es demasiado grande para pasarlo»).
    TooBig { bytes: usize },
}

/// Por qué no se pudo escribir en el portapapeles lo que llegó del otro PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    /// El permiso de portapapeles está quitado.
    Disabled,
    /// El texto pasa de `MAX_TEXT_BYTES`.
    TooBig,
    /// Otra aplicación tiene el portapapeles abierto (después de los reintentos).
    Busy,
    /// Windows no dejó escribir.
    Failed(String),
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::Disabled => write!(f, "el portapapeles compartido está desactivado"),
            ClipboardError::TooBig => write!(f, "el texto es demasiado grande"),
            ClipboardError::Busy => write!(f, "otra aplicación tiene el portapapeles abierto"),
            ClipboardError::Failed(e) => write!(f, "no se pudo escribir en el portapapeles: {e}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Mensaje de red
// ---------------------------------------------------------------------------

/// Un trozo de texto de portapapeles tal y como va por el canal `ctl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipChunk {
    pub t: String,
    pub id: u32,
    pub part: u32,
    pub parts: u32,
    pub text: String,
}

/// Parte `text` en mensajes listos para mandar por el canal `ctl`. `id` lo elige
/// quien manda (un contador que crece en cada envío). Un texto vacío se manda en
/// un solo trozo vacío. No comprueba el límite de tamaño: eso lo hace quien llama.
pub fn encode(id: u32, text: &str) -> Vec<Vec<u8>> {
    let pieces = split_utf8(text, CHUNK_BYTES);
    let parts = pieces.len() as u32;
    pieces
        .into_iter()
        .enumerate()
        .map(|(i, piece)| {
            let chunk = ClipChunk { t: TAG.to_string(), id, part: i as u32, parts, text: piece.to_string() };
            serde_json::to_vec(&chunk).expect("un ClipChunk siempre se puede convertir a JSON")
        })
        .collect()
}

/// Lee un mensaje del canal `ctl`. Devuelve `None` si no es de portapapeles (o
/// está mal formado), así quien llama puede probar con otros tipos de mensaje.
pub fn decode(bytes: &[u8]) -> Option<ClipChunk> {
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let chunk: ClipChunk = serde_json::from_slice(bytes).ok()?;
    if chunk.t != TAG || chunk.parts == 0 || chunk.part >= chunk.parts || chunk.text.len() > CHUNK_BYTES {
        return None;
    }
    // Más trozos de los que caben en el límite: no es nuestro o es un abuso.
    if chunk.parts as usize > MAX_TEXT_BYTES / CHUNK_BYTES + 1 {
        return None;
    }
    Some(chunk)
}

/// Junta los trozos que llegan por el canal `ctl` (fiable y ordenado) hasta tener
/// el texto entero.
#[derive(Default)]
pub struct Reassembler {
    id: u32,
    next: u32,
    parts: u32,
    buf: String,
    active: bool,
}

impl Reassembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Añade un trozo. Devuelve el texto completo cuando llega el último. Si un
    /// trozo no encaja (otro `id`, fuera de orden o se pasa de tamaño) se descarta
    /// lo que hubiera a medias.
    pub fn push(&mut self, chunk: ClipChunk) -> Option<String> {
        if chunk.part == 0 {
            self.id = chunk.id;
            self.parts = chunk.parts;
            self.next = 0;
            self.buf.clear();
            self.active = true;
        }
        if !self.active || chunk.id != self.id || chunk.part != self.next || chunk.parts != self.parts {
            self.reset();
            return None;
        }
        if self.buf.len() + chunk.text.len() > MAX_TEXT_BYTES {
            self.reset();
            return None;
        }
        self.buf.push_str(&chunk.text);
        self.next += 1;
        if self.next == self.parts {
            let text = std::mem::take(&mut self.buf);
            self.reset();
            return Some(text);
        }
        None
    }

    fn reset(&mut self) {
        self.active = false;
        self.next = 0;
        self.parts = 0;
        self.buf.clear();
    }
}

/// Parte un texto en trozos de como mucho `max` bytes sin cortar un carácter.
fn split_utf8(text: &str, max: usize) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = rest.len().min(max);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

// ---------------------------------------------------------------------------
// Defensa contra ecos por hash
// ---------------------------------------------------------------------------

fn text_hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Recuerda el hash de lo último enviado o recibido: es lo que ya tienen los dos
/// PC, así que si el portapapeles local vuelve a tener eso no hay que mandarlo.
#[derive(Default)]
pub struct EchoGuard {
    last: Option<u64>,
}

impl EchoGuard {
    /// Cambio local: `true` si hay que mandarlo (y lo apunta como enviado).
    pub fn should_send(&mut self, text: &str) -> bool {
        let h = text_hash(text);
        if self.last == Some(h) {
            return false;
        }
        self.last = Some(h);
        true
    }

    /// Texto que llega del otro PC y se va a escribir.
    pub fn note_received(&mut self, text: &str) {
        self.last = Some(text_hash(text));
    }

    /// Olvida lo último (por ejemplo al empezar otra sesión).
    pub fn clear(&mut self) {
        self.last = None;
    }
}

// ---------------------------------------------------------------------------
// Escucha y escritura del portapapeles de Windows
// ---------------------------------------------------------------------------

struct Shared {
    enabled: AtomicBool,
    /// Número de secuencia que dejó nuestra última escritura.
    own_seq: AtomicU32,
    guard: Mutex<EchoGuard>,
    owner_format: u32,
    exclude_format: u32,
    history_format: u32,
    hwnd: AtomicIsize,
}

/// Escucha el portapapeles local y escribe el que llega del otro PC.
pub struct ClipboardSync {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

thread_local! {
    /// Lo que hace la ventana del hilo al recibir `WM_CLIPBOARDUPDATE`.
    static ON_UPDATE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            ON_UPDATE.with(|f| {
                if let Some(f) = f.borrow().as_ref() {
                    f();
                }
            });
            0
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe {
                RemoveClipboardFormatListener(hwnd);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Abre el portapapeles con los reintentos. Hay que cerrarlo con `CloseClipboard`.
fn open_clipboard(hwnd: HWND) -> bool {
    for attempt in 0..=OPEN_RETRIES {
        if unsafe { OpenClipboard(hwnd) } != 0 {
            return true;
        }
        if attempt < OPEN_RETRIES {
            std::thread::sleep(OPEN_RETRY_WAIT);
        }
    }
    false
}

/// Cierra el portapapeles al salir del ámbito, pase lo que pase.
struct OpenGuard;
impl Drop for OpenGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// Lo que se ve en el portapapeles al cambiar.
enum Local {
    /// No hay que hacer nada (es nuestro, es una contraseña, no hay texto...).
    Skip,
    Text(String),
    TooBig(usize),
}

/// Lee el portapapeles (ya abierto) y decide qué hacer.
unsafe fn read_local(shared: &Shared) -> Local {
    unsafe {
        if IsClipboardFormatAvailable(shared.owner_format) != 0 {
            return Local::Skip;
        }
        if shared.exclude_format != 0 && IsClipboardFormatAvailable(shared.exclude_format) != 0 {
            return Local::Skip;
        }
        if shared.history_format != 0 && IsClipboardFormatAvailable(shared.history_format) != 0 {
            // Es un DWORD: 0 quiere decir «no lo guardes ni lo compartas».
            let h = GetClipboardData(shared.history_format);
            if !h.is_null() {
                let p = GlobalLock(h) as *const u32;
                if !p.is_null() {
                    let allowed = GlobalSize(h) < 4 || p.read_unaligned() != 0;
                    GlobalUnlock(h);
                    if !allowed {
                        return Local::Skip;
                    }
                }
            }
        }
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return Local::Skip;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            return Local::Skip;
        }
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return Local::Skip;
        }
        let units = GlobalSize(h) / 2;
        let slice = std::slice::from_raw_parts(p, units);
        let len = slice.iter().position(|&c| c == 0).unwrap_or(units);
        // Cada unidad UTF-16 ocupa al menos un byte en UTF-8: si ya hay más
        // unidades que el límite, ni se convierte.
        let result = if len > MAX_TEXT_BYTES {
            Local::TooBig(len)
        } else {
            let text = String::from_utf16_lossy(&slice[..len]);
            if text.len() > MAX_TEXT_BYTES { Local::TooBig(text.len()) } else { Local::Text(text) }
        };
        GlobalUnlock(h);
        result
    }
}

/// Copia `bytes` en memoria global movible para `SetClipboardData`.
unsafe fn global_copy(bytes: &[u8]) -> Option<HANDLE> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if h.is_null() {
            return None;
        }
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            GlobalFree(h);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(h);
        Some(h)
    }
}

/// Pone `bytes` en el portapapeles abierto con el formato dado.
unsafe fn set_data(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Some(h) = global_copy(bytes) else { return false };
        if SetClipboardData(format, h).is_null() {
            // Si falla, la memoria sigue siendo nuestra.
            GlobalFree(h);
            return false;
        }
        true
    }
}

fn on_clipboard_update(shared: &Shared, callback: &(dyn Fn(ClipboardEvent) + Send)) {
    if !shared.enabled.load(Ordering::SeqCst) {
        return;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    if seq != 0 && seq == shared.own_seq.load(Ordering::SeqCst) {
        return;
    }
    let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
    if !open_clipboard(hwnd) {
        crate::logs::log("Portapapeles: otra aplicación lo tiene abierto, no se pudo leer");
        return;
    }
    let local = {
        let _close = OpenGuard;
        unsafe { read_local(shared) }
    };
    match local {
        Local::Skip => {}
        Local::TooBig(bytes) => callback(ClipboardEvent::TooBig { bytes }),
        Local::Text(text) => {
            let send = shared.guard.lock().map(|mut g| g.should_send(&text)).unwrap_or(true);
            if send {
                callback(ClipboardEvent::Text(text));
            }
        }
    }
}

impl ClipboardSync {
    /// Arranca el hilo que escucha el portapapeles. `callback` se llama desde ese
    /// hilo, así que debe ser rápido (por ejemplo, mandar al hilo de red). Empieza
    /// activado si `enabled` es `true`.
    pub fn start<F>(enabled: bool, callback: F) -> Result<Self, String>
    where
        F: Fn(ClipboardEvent) + Send + 'static,
    {
        let shared = Arc::new(Shared {
            enabled: AtomicBool::new(enabled),
            own_seq: AtomicU32::new(0),
            guard: Mutex::new(EchoGuard::default()),
            owner_format: unsafe { RegisterClipboardFormatW(wide("ReflexDeskOwner").as_ptr()) },
            exclude_format: unsafe {
                RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr())
            },
            history_format: unsafe { RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr()) },
            hwnd: AtomicIsize::new(0),
        });
        if shared.owner_format == 0 {
            return Err("no se pudo registrar el formato ReflexDeskOwner".into());
        }

        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("desk-clipboard".into())
            .spawn(move || {
                let shared = thread_shared;
                let class = wide("ReflexDeskClipboard");
                unsafe {
                    let instance = GetModuleHandleW(std::ptr::null());
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(wndproc),
                        hInstance: instance,
                        lpszClassName: class.as_ptr(),
                        ..Default::default()
                    };
                    // Si ya estaba registrada (otra sesión antes) falla, y no pasa nada.
                    RegisterClassW(&wc);
                    let hwnd = CreateWindowExW(
                        0,
                        class.as_ptr(),
                        class.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        std::ptr::null_mut(),
                        instance,
                        std::ptr::null(),
                    );
                    if hwnd.is_null() {
                        let _ = tx.send(Err("no se pudo crear la ventana del portapapeles".into()));
                        return;
                    }
                    if AddClipboardFormatListener(hwnd) == 0 {
                        DestroyWindow(hwnd);
                        let _ = tx.send(Err("no se pudo escuchar el portapapeles".into()));
                        return;
                    }
                    shared.hwnd.store(hwnd as isize, Ordering::SeqCst);
                    let handler_shared = shared.clone();
                    ON_UPDATE.with(|f| {
                        *f.borrow_mut() = Some(Box::new(move || on_clipboard_update(&handler_shared, &callback)));
                    });
                    let _ = tx.send(Ok(()));

                    let mut msg: MSG = std::mem::zeroed();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&msg);
                    }
                    ON_UPDATE.with(|f| *f.borrow_mut() = None);
                    shared.hwnd.store(0, Ordering::SeqCst);
                }
            })
            .map_err(|e| format!("no se pudo arrancar el hilo del portapapeles: {e}"))?;

        match rx.recv() {
            Ok(Ok(())) => Ok(Self { shared, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err("el hilo del portapapeles terminó sin avisar".into())
            }
        }
    }

    /// Activa o quita el permiso de portapapeles. Quitado, ni se manda ni se escribe.
    pub fn set_enabled(&self, enabled: bool) {
        self.shared.enabled.store(enabled, Ordering::SeqCst);
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::SeqCst)
    }

    /// Olvida el hash de lo último enviado o recibido.
    pub fn reset_echo(&self) {
        if let Ok(mut g) = self.shared.guard.lock() {
            g.clear();
        }
    }

    /// Escribe en el portapapeles local el texto que llegó del otro PC, marcado
    /// para que no vuelva como eco. Bloquea como mucho unos 150 ms si otra
    /// aplicación tiene el portapapeles abierto.
    pub fn write_remote(&self, text: &str) -> Result<(), ClipboardError> {
        if !self.is_enabled() {
            return Err(ClipboardError::Disabled);
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err(ClipboardError::TooBig);
        }
        let hwnd = self.shared.hwnd.load(Ordering::SeqCst) as HWND;
        if hwnd.is_null() {
            return Err(ClipboardError::Failed("el hilo del portapapeles no está en marcha".into()));
        }
        // Se apunta antes de escribir: el aviso de cambio puede llegar enseguida.
        if let Ok(mut g) = self.shared.guard.lock() {
            g.note_received(text);
        }
        if !open_clipboard(hwnd) {
            return Err(ClipboardError::Busy);
        }
        let ok = {
            let _close = OpenGuard;
            unsafe {
                if EmptyClipboard() == 0 {
                    false
                } else {
                    let utf16: Vec<u8> = text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
                    let ok = set_data(CF_UNICODETEXT, &utf16);
                    // La marca va aunque falle el texto: así nunca se reenvía.
                    set_data(self.shared.owner_format, &[1]);
                    ok
                }
            }
        };
        // Después de cerrar ya no cambia más por nuestra culpa.
        self.shared.own_seq.store(unsafe { GetClipboardSequenceNumber() }, Ordering::SeqCst);
        if ok { Ok(()) } else { Err(ClipboardError::Failed("SetClipboardData falló".into())) }
    }
}

impl Drop for ClipboardSync {
    fn drop(&mut self) {
        let hwnd = self.shared.hwnd.load(Ordering::SeqCst) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(text: &str) -> String {
        let mut r = Reassembler::new();
        let mut out = None;
        for msg in encode(5, text) {
            assert!(msg.len() < 64 * 1024, "cada mensaje cabe en el canal de datos");
            let chunk = decode(&msg).expect("es un mensaje de portapapeles");
            assert_eq!(chunk.id, 5);
            assert!(out.is_none(), "el texto sale solo con el último trozo");
            out = r.push(chunk);
        }
        out.expect("texto completo")
    }

    #[test]
    fn codifica_y_decodifica_texto_corto() {
        let msgs = encode(1, "Hola, ¿qué tal? ñ €");
        assert_eq!(msgs.len(), 1);
        let json: serde_json::Value = serde_json::from_slice(&msgs[0]).unwrap();
        assert_eq!(json["t"], "clip");
        assert_eq!(roundtrip("Hola, ¿qué tal? ñ €"), "Hola, ¿qué tal? ñ €");
    }

    #[test]
    fn codifica_texto_vacio_y_emojis() {
        assert_eq!(roundtrip(""), "");
        assert_eq!(roundtrip("😀👍🏽 «comillas»\r\nlínea 2\t\u{0}"), "😀👍🏽 «comillas»\r\nlínea 2\t\u{0}");
    }

    #[test]
    fn parte_textos_grandes_sin_cortar_caracteres() {
        // Caracteres de 4 bytes para que los cortes caigan en mitad de alguno.
        let text: String = "a😀é".repeat(50_000);
        assert!(text.len() > CHUNK_BYTES * 10);
        let msgs = encode(9, &text);
        assert!(msgs.len() > 10);
        assert_eq!(roundtrip(&text), text);
    }

    #[test]
    fn el_texto_de_1_mb_justo_cabe() {
        let text = "x".repeat(MAX_TEXT_BYTES);
        assert_eq!(roundtrip(&text), text);
    }

    #[test]
    fn caracteres_de_control_no_pasan_de_64_kb() {
        let text = "\u{1}".repeat(CHUNK_BYTES * 2);
        for msg in encode(1, &text) {
            assert!(msg.len() < 64 * 1024);
        }
        assert_eq!(roundtrip(&text), text);
    }

    #[test]
    fn decode_ignora_otros_mensajes() {
        assert!(decode(b"hola").is_none());
        assert!(decode(b"").is_none());
        assert!(decode(br#"{"t":"key","code":30}"#).is_none());
        assert!(decode(br#"{"t":"clip","id":1,"part":1,"parts":1,"text":"x"}"#).is_none());
        assert!(decode(br#"{"t":"clip","id":1,"part":0,"parts":0,"text":"x"}"#).is_none());
        assert!(decode(br#"{"t":"clip","id":1,"part":0,"parts":100000,"text":"x"}"#).is_none());
        assert!(decode(br#"{"t":"clip","id":1,"part":0,"parts":1,"text":"x"}"#).is_some());
    }

    #[test]
    fn reassembler_descarta_trozos_mezclados() {
        let a = encode(1, &"a".repeat(CHUNK_BYTES * 2 + 1));
        let b = encode(2, "b");
        let mut r = Reassembler::new();
        assert_eq!(r.push(decode(&a[0]).unwrap()), None);
        // Llega otro envío entero a mitad: gana el nuevo.
        assert_eq!(r.push(decode(&b[0]).unwrap()), Some("b".to_string()));
        // El resto del primero ya no encaja.
        assert_eq!(r.push(decode(&a[1]).unwrap()), None);
        assert_eq!(r.push(decode(&a[2]).unwrap()), None);
    }

    #[test]
    fn reassembler_no_pasa_del_limite() {
        let mut r = Reassembler::new();
        let parts = (MAX_TEXT_BYTES / CHUNK_BYTES + 1) as u32;
        let piece = "x".repeat(CHUNK_BYTES);
        let mut out = None;
        for part in 0..parts {
            let msg = serde_json::to_vec(&ClipChunk { t: TAG.into(), id: 3, part, parts, text: piece.clone() }).unwrap();
            out = r.push(decode(&msg).unwrap());
        }
        assert_eq!(out, None, "más de 1 MB no se acepta");
    }

    #[test]
    fn echo_guard_no_reenvia_lo_recibido() {
        let mut g = EchoGuard::default();
        g.note_received("del otro PC");
        assert!(!g.should_send("del otro PC"));
        assert!(g.should_send("nuevo"));
        // Lo que acabamos de mandar tampoco se manda dos veces.
        assert!(!g.should_send("nuevo"));
        assert!(g.should_send("del otro PC"));
        g.clear();
        assert!(g.should_send("del otro PC"));
    }

    /// Escribe y lee el portapapeles de verdad. Pisa el portapapeles del usuario,
    /// así que solo se ejecuta a mano: `cargo test --bin ReflexDesk -- --ignored portapapeles_real`.
    #[test]
    #[ignore]
    fn portapapeles_real() {
        let (tx, rx) = mpsc::channel();
        let sync = ClipboardSync::start(true, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();

        // Lo que llega del otro PC no vuelve como eco.
        let text = "Reflex Desk: ñ, «acentos» y 😀";
        sync.write_remote(text).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "no debe haber eco");

        // Y se puede leer con acentos y emojis.
        let hwnd = sync.shared.hwnd.load(Ordering::SeqCst) as HWND;
        assert!(open_clipboard(hwnd));
        let read = {
            let _close = OpenGuard;
            let mut shared_copy = Shared {
                enabled: AtomicBool::new(true),
                own_seq: AtomicU32::new(0),
                guard: Mutex::new(EchoGuard::default()),
                owner_format: 0,
                exclude_format: sync.shared.exclude_format,
                history_format: sync.shared.history_format,
                hwnd: AtomicIsize::new(0),
            };
            // Sin la marca propia para poder leerlo.
            shared_copy.owner_format = u32::MAX;
            unsafe { read_local(&shared_copy) }
        };
        assert!(matches!(read, Local::Text(ref t) if t == text));

        // Una copia local (sin la marca propia) sí se avisa.
        let local = "Copiado aquí: ¿vale? 👍";
        assert!(open_clipboard(hwnd));
        {
            let _close = OpenGuard;
            unsafe {
                assert!(EmptyClipboard() != 0);
                let utf16: Vec<u8> = local.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
                assert!(set_data(CF_UNICODETEXT, &utf16));
            }
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), ClipboardEvent::Text(local.to_string()));

        // Con el permiso quitado no escribe.
        sync.set_enabled(false);
        assert_eq!(sync.write_remote("x"), Err(ClipboardError::Disabled));
    }
}
