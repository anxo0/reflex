//! Reflex Desk: escritorio remoto entre PCs con Windows, libre y sin límite de tiempo.
//! Solo se entra en un PC que tenga Reflex Desk abierto y cuando la persona que está
//! delante lo acepta en ese momento: no hay servicio en segundo plano ni acceso
//! desatendido.

// En release no abrimos una consola negra junto a la ventana.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../app_id.rs"]
mod app_id;
#[cfg(windows)]
#[path = "../instance.rs"]
mod instance;
#[cfg(windows)]
#[path = "../logs.rs"]
#[allow(dead_code)] // `reveal` lo usará el botón «Copiar diagnóstico»
mod logs;
#[cfg(windows)]
#[path = "../paths.rs"]
#[allow(dead_code)] // las rutas de adb y scrcpy son solo de Reflex
mod paths;

#[cfg(windows)]
mod app;

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    app_id::set(&app_id::DESK);
    if !instance::acquire() {
        return Ok(()); // ya hay un Reflex Desk abierto: se le ha pedido que se muestre
    }
    logs::init();
    logs::install_crash_log();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Reflex Desk")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 600.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).expect("icono válido")),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Reflex Desk", options, Box::new(|cc| Ok(Box::new(app::DeskApp::new(cc)))))
}

/// Reflex Desk solo existe para Windows. En el resto de sistemas este ejecutable se
/// compila (el CI compila todo el crate) pero no hace nada.
#[cfg(not(windows))]
fn main() {
    eprintln!("Reflex Desk solo funciona en Windows.");
}
