//! Portapapeles del Mac. macOS no avisa cuando cambia: se mira cada poco su contador, que
//! no pide permiso, y solo se lee cuando alguien copia algo con la conexión en marcha.
//!
//! Leer lo que ha copiado otra app sí lo pregunta macOS, y contesta la persona. Si dice que
//! no, no se le vuelve a preguntar en esa conexión. Escribir no necesita permiso.
//!
//! Se respeta a los gestores de contraseñas: lo que marcan como oculto o pasajero no se lee.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::NSObjectProtocol;
use objc2::sel;
use objc2_app_kit::{NSPasteboard, NSPasteboardAccessBehavior, NSPasteboardTypeString};
use objc2_foundation::NSString;

use super::{ClipboardError, ClipboardEvent, EchoGuard, MAX_TEXT_BYTES};
use crate::mac::access::Known;

const EVERY: Duration = Duration::from_millis(200);

/// Marcas de lo que no hay que guardar ni compartir (nspasteboard.org), y la de lo copiado
/// en un iPhone o iPad, que no es de este Mac.
const PRIVATE: [&str; 5] =
    ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "com.agilebits.onepassword", "com.typeit4me.clipping", "com.apple.is-remote-clipboard"];

struct Shared {
    enabled: AtomicBool,
    stop: AtomicBool,
    guard: Mutex<EchoGuard>,
    /// Contador del último cambio ya visto, o hecho por nosotros.
    seen: Mutex<isize>,
}

/// Escucha el portapapeles local y escribe el que llega del otro PC.
pub struct ClipboardSync {
    shared: Arc<Shared>,
    /// Solo para las pruebas es otro que el de verdad.
    board: Board,
}

struct Board(Retained<NSPasteboard>);
// SAFETY: es un acceso al servicio de macOS, que ordena lo que llega de varios hilos.
unsafe impl Send for Board {}
unsafe impl Sync for Board {}

impl Clone for Board {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// Lo que se ve al cambiar.
#[derive(Debug, PartialEq)]
enum Local {
    /// Es una contraseña, no hay texto...
    Skip,
    /// Hay texto y macOS no lo ha dado.
    Refused,
    Text(String),
}

impl ClipboardSync {
    /// `callback` se llama desde otro hilo.
    pub fn start<F>(enabled: bool, callback: F) -> Result<Self, String>
    where
        F: Fn(ClipboardEvent) + Send + 'static,
    {
        Self::start_on(Board(NSPasteboard::generalPasteboard()), enabled, callback)
    }

    fn start_on(board: Board, enabled: bool, callback: impl Fn(ClipboardEvent) + Send + 'static) -> Result<Self, String> {
        // Lo que ya había copiado al empezar no se manda.
        let seen = Mutex::new(board.0.changeCount());
        let shared = Arc::new(Shared { enabled: AtomicBool::new(enabled), stop: AtomicBool::new(false), guard: Mutex::new(EchoGuard::default()), seen });
        let (s, b) = (shared.clone(), board.clone());
        std::thread::Builder::new().name("desk-clipboard".into()).spawn(move || watch(&b, &s, &callback)).map_err(|e| e.to_string())?;
        Ok(Self { shared, board })
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.shared.enabled.store(enabled, Ordering::SeqCst);
    }

    /// Escribe en el portapapeles local el texto que llegó del otro PC, sin que vuelva.
    pub fn write_remote(&self, text: &str) -> Result<(), ClipboardError> {
        if !self.shared.enabled.load(Ordering::SeqCst) {
            return Err(ClipboardError::Disabled);
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err(ClipboardError::TooBig);
        }
        // Windows separa las líneas con dos caracteres, y aquí saldrían líneas de más.
        let text = text.replace("\r\n", "\n");
        self.shared.guard.lock().unwrap().note_received(&text);
        autoreleasepool(|_| {
            let mut seen = self.shared.seen.lock().unwrap();
            self.board.0.clearContents();
            // SAFETY: es una constante de AppKit.
            let ok = self.board.0.setString_forType(&NSString::from_str(&text), unsafe { NSPasteboardTypeString });
            *seen = self.board.0.changeCount();
            if ok { Ok(()) } else { Err(ClipboardError::Failed("macOS no lo admite".into())) }
        })
    }
}

impl Drop for ClipboardSync {
    fn drop(&mut self) {
        // No se espera al hilo: puede estar parado en la pregunta de macOS.
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

fn watch(board: &Board, shared: &Shared, callback: &dyn Fn(ClipboardEvent)) {
    let mut refused = false;
    while !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(EVERY);
        {
            let mut seen = shared.seen.lock().unwrap();
            let now = board.0.changeCount();
            if now == *seen {
                continue;
            }
            *seen = now;
        }
        // Lo copiado con el permiso quitado no se manda al volver a darlo.
        if !shared.enabled.load(Ordering::SeqCst) || refused && !allowed(board) {
            continue;
        }
        let local = autoreleasepool(|_| read(board));
        // Mientras se contestaba a macOS se puede haber cortado o quitado el permiso.
        if shared.stop.load(Ordering::SeqCst) || !shared.enabled.load(Ordering::SeqCst) {
            continue;
        }
        match local {
            Local::Skip => {}
            Local::Refused => {
                crate::logs::log("Portapapeles: macOS no deja leer lo copiado en este Mac");
                refused = true;
                callback(ClipboardEvent::Refused);
            }
            Local::Text(t) if t.len() > MAX_TEXT_BYTES => callback(ClipboardEvent::TooBig { bytes: t.len() }),
            Local::Text(t) => {
                if shared.guard.lock().unwrap().should_send(&t) {
                    callback(ClipboardEvent::Text(t));
                }
            }
        }
    }
}

fn read(board: &Board) -> Local {
    // Mirar de qué tipo es no lo pregunta macOS.
    let types: Vec<String> = board.0.types().map(|t| t.iter().map(|t| t.to_string()).collect()).unwrap_or_default();
    // SAFETY: es una constante de AppKit.
    let text = unsafe { NSPasteboardTypeString };
    if types.iter().any(|t| PRIVATE.contains(&t.as_str())) || !types.contains(&text.to_string()) {
        return Local::Skip;
    }
    match board.0.stringForType(text) {
        Some(t) if t.length() == 0 => Local::Skip,
        Some(t) => Local::Text(t.to_string()),
        None => Local::Refused,
    }
}

/// Lo que la persona ha elegido en Ajustes. Antes de macOS 15.4 no se pregunta.
fn behavior(board: &Board) -> NSPasteboardAccessBehavior {
    if board.0.respondsToSelector(sel!(accessBehavior)) { board.0.accessBehavior() } else { NSPasteboardAccessBehavior::AlwaysAllow }
}

fn allowed(board: &Board) -> bool {
    behavior(board) == NSPasteboardAccessBehavior::AlwaysAllow
}

/// macOS pregunta cada vez, o ya no deja: la app sale en Ajustes y ahí se cambia.
pub fn asks_every_time() -> bool {
    static KNOWN: Known = Known::new();
    KNOWN.get(|| matches!(behavior(&Board(NSPasteboard::generalPasteboard())), NSPasteboardAccessBehavior::Ask | NSPasteboardAccessBehavior::AlwaysDeny))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    fn copy(b: &Board, kind: Option<&str>, text: &str) {
        b.0.clearContents();
        b.0.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        if let Some(k) = kind {
            b.0.setString_forType(&NSString::from_str(""), &NSString::from_str(k));
        }
    }

    /// En un portapapeles aparte: el de la persona no se toca.
    #[test]
    fn va_y_viene_sin_eco() {
        let b = Board(NSPasteboard::pasteboardWithUniqueName());
        copy(&b, None, "de antes");
        let (tx, rx) = channel();
        let sync = ClipboardSync::start_on(b.clone(), true, move |e| drop(tx.send(e))).unwrap();
        let next = |ms| rx.recv_timeout(Duration::from_millis(ms)).ok();
        assert_eq!(next(600), None, "lo de antes de empezar no se manda");

        copy(&b, None, "Copiado aquí: ñ, «á» y 😀");
        assert_eq!(next(3000), Some(ClipboardEvent::Text("Copiado aquí: ñ, «á» y 😀".into())));
        sync.write_remote("una\r\ndos ñ").unwrap();
        assert_eq!(read(&b), Local::Text("una\ndos ñ".into()));
        assert_eq!(next(600), None, "no debe haber eco");

        for k in PRIVATE {
            copy(&b, Some(k), "secreto");
            assert_eq!(read(&b), Local::Skip);
        }
        assert_eq!(next(600), None);

        sync.set_enabled(false);
        copy(&b, None, "con el permiso quitado");
        assert_eq!(next(600), None);
        assert_eq!(sync.write_remote("x"), Err(ClipboardError::Disabled));
        sync.set_enabled(true);
        assert_eq!(next(600), None, "tampoco al volver a darlo");
        copy(&b, None, &"x".repeat(MAX_TEXT_BYTES + 1));
        assert_eq!(next(3000), Some(ClipboardEvent::TooBig { bytes: MAX_TEXT_BYTES + 1 }));
        b.0.clearContents();
    }
}
