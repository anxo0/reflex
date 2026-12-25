//! Captura de la pantalla del PC ayudado. Aquí está lo común; cada sistema tiene su
//! archivo, con las mismas funciones: `monitors` y `Capturer`.

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{Capturer, GpuFrame, cursor_shape, dxgi_monitors, monitors};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::{Capturer, GpuFrame, SoundStream, display_id, monitors};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{Capturer, monitors};

/// Para el registro: cuántas pantallas admiten la captura rápida.
pub fn backends_note() -> String {
    #[cfg(windows)]
    return format!(" ({} con DXGI)", dxgi_monitors().len());
    #[cfg(not(windows))]
    String::new()
}

/// Un monitor del PC ayudado.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Monitor {
    pub name: String,
    /// Posición y tamaño en el escritorio virtual, en píxeles físicos.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Lo que da la captura: en memoria, o sin salir de la tarjeta gráfica (Windows y Mac).
pub enum Shot<'a> {
    Mem(&'a Frame),
    #[cfg(any(windows, target_os = "macos"))]
    Gpu(&'a GpuFrame),
}

/// Una imagen capturada.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// BGRA, `width * 4` bytes por fila.
    pub bgra: Vec<u8>,
}
