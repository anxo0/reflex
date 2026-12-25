//! Portapapeles compartido entre los dos PC (solo texto Unicode). Aquí está lo común:
//! el mensaje de red y la defensa contra ecos. `ClipboardSync`, que escucha y escribe
//! el portapapeles de verdad, va en el archivo de cada sistema.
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

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::ClipboardSync;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::{ClipboardSync, asks_every_time};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::ClipboardSync;

/// Texto más grande que se pasa al otro PC (en bytes UTF-8).
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// Tamaño máximo de cada trozo de texto en un mensaje (bytes UTF-8). Aunque todo
/// fueran caracteres de control escapados como `\u0000` (6 bytes cada uno), el
/// mensaje cabe de sobra en los 64 KB del canal de datos.
pub const CHUNK_BYTES: usize = 8 * 1024;

/// Etiqueta de los mensajes de portapapeles en el canal `ctl`.
pub const TAG: &str = "clip";

/// Lo que avisa `ClipboardSync` cuando cambia el portapapeles local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardEvent {
    /// Texto nuevo que hay que mandar al otro PC.
    Text(String),
    /// El texto copiado pasa de `MAX_TEXT_BYTES`: no se manda y hay que avisar a
    /// quien lo copió («El texto copiado es demasiado grande para pasarlo»).
    TooBig { bytes: usize },
    /// macOS no deja leer lo que se copia: hay que avisar de dónde se permite.
    #[cfg(target_os = "macos")]
    Refused,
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
}
