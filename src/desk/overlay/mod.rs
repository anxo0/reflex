//! El marco de la pantalla que se envía y los números grandes: ventanas transparentes
//! que van encima de todo y dejan pasar los clics.

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{frame_window, hide_overlay, place_frame, place_overlay, show_overlay};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{hide_overlay, place_frame, place_overlay, show_overlay};

/// Título del marco que rodea la pantalla que se envía (así se encuentra su ventana).
pub const FRAME_TITLE: &str = "Reflex Desk: marco";
