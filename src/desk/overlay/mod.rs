//! El marco de la pantalla que se envía y los números grandes: ventanas transparentes
//! que van encima de todo y dejan pasar los clics.

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{fade_overlay, frame_window, hide_overlay, place_frame, place_overlay, show_overlay};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::{LEVEL, fade_overlay, hide_overlay, keep_in_front, place_frame, place_overlay, show_overlay, top_gap, windows};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{fade_overlay, hide_overlay, place_frame, place_overlay, show_overlay};

/// Título del marco que rodea la pantalla que se envía (así se encuentra su ventana).
pub const FRAME_TITLE: &str = "Reflex Desk: marco";

/// Cuánto se tiene invisible una ventana recién creada: lo que tarda Windows en
/// quitarle el fondo blanco con el que nace.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// Cuánto mide un punto de egui en lo que miden las pantallas: píxeles, salvo en Mac, donde
/// también van en puntos.
pub fn scale(pixels_per_point: f32) -> f32 {
    if cfg!(target_os = "macos") { 1.0 } else { pixels_per_point }
}

/// Lo que hay que bajar la pestaña del marco para que se vea.
#[cfg(not(target_os = "macos"))]
pub fn top_gap(_: &crate::capture::Monitor) -> f32 {
    0.0
}

/// Altura, en píxeles, a la que se crea una ventana, para que no se vea antes de quitarle
/// lo que le pone Windows: muy por debajo de `m`.
pub fn birth_y(m: &crate::capture::Monitor) -> i32 {
    m.top + m.height as i32 + 10_000
}
