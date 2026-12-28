//! Portapapeles de Linux. Se mira cada poco si ha cambiado el texto: en Wayland no hay un
//! aviso para una app que no está delante. Se lee por X11 (XWayland), que el escritorio
//! mantiene al día con el portapapeles de Wayland.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{ClipboardError, ClipboardEvent, EchoGuard, MAX_TEXT_BYTES};

const EVERY: Duration = Duration::from_millis(500);

struct Shared {
    enabled: AtomicBool,
    guard: Mutex<EchoGuard>,
}

/// Escucha el portapapeles local y escribe el que llega del otro PC.
pub struct ClipboardSync {
    shared: Arc<Shared>,
    /// Texto que hay que escribir. Al soltarlo termina el hilo.
    write: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
}

impl ClipboardSync {
    pub fn start<F>(enabled: bool, callback: F) -> Result<Self, String>
    where
        F: Fn(ClipboardEvent) + Send + 'static,
    {
        let clip = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared { enabled: AtomicBool::new(enabled), guard: Mutex::new(EchoGuard::default()) });
        let (tx, rx) = channel();
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("desk-clipboard".into()).spawn(move || watch(clip, &s, &rx, &callback)).map_err(|e| e.to_string())?;
        Ok(Self { shared, write: Some(tx), thread: Some(thread) })
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.shared.enabled.store(enabled, Ordering::SeqCst);
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::SeqCst)
    }

    pub fn reset_echo(&self) {
        self.shared.guard.lock().unwrap().clear();
    }

    /// Escribe en el portapapeles local el texto que llegó del otro PC, sin que vuelva.
    pub fn write_remote(&self, text: &str) -> Result<(), ClipboardError> {
        if !self.is_enabled() {
            return Err(ClipboardError::Disabled);
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err(ClipboardError::TooBig);
        }
        let sent = self.write.as_ref().is_some_and(|w| w.send(text.to_string()).is_ok());
        if sent { Ok(()) } else { Err(ClipboardError::Failed("el hilo del portapapeles no está en marcha".into())) }
    }
}

impl Drop for ClipboardSync {
    fn drop(&mut self) {
        self.write = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn watch(mut clip: arboard::Clipboard, shared: &Shared, rx: &Receiver<String>, callback: &dyn Fn(ClipboardEvent)) {
    // Lo que ya había copiado al empezar no se manda: solo lo que se copie desde ahora.
    let mut last = clip.get_text().ok();
    loop {
        match rx.recv_timeout(EVERY) {
            Ok(text) => {
                shared.guard.lock().unwrap().note_received(&text);
                match clip.set_text(text.clone()) {
                    Ok(()) => last = Some(text),
                    Err(e) => crate::logs::log(format!("Portapapeles: no se pudo escribir ({e})")),
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !shared.enabled.load(Ordering::SeqCst) {
            // Al volver a activarlo no se manda lo que se copió mientras estaba quitado.
            last = None;
            continue;
        }
        let text = match clip.get_text() {
            Ok(t) => t,
            Err(arboard::Error::ContentNotAvailable) => {
                last = Some(String::new()); // vacío o una imagen: lo siguiente ya es nuevo
                continue;
            }
            Err(_) => continue,
        };
        let first = last.is_none();
        if last.as_ref() == Some(&text) {
            continue;
        }
        last = Some(text.clone());
        if first || text.is_empty() {
            continue;
        }
        if text.len() > MAX_TEXT_BYTES {
            callback(ClipboardEvent::TooBig { bytes: text.len() });
        } else if shared.guard.lock().unwrap().should_send(&text) {
            callback(ClipboardEvent::Text(text));
        }
    }
}
