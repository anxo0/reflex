//! Reflex Desk: escritorio remoto entre PCs con Windows, libre y sin límite de tiempo.
//! Solo se entra en un PC que tenga Reflex Desk abierto y cuando la persona que está
//! delante lo acepta en ese momento: no hay servicio en segundo plano ni acceso
//! desatendido.

// Mientras se construye por fases hay piezas que aún no usa nadie.
#![allow(dead_code)]
// En release no abrimos una consola negra junto a la ventana.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../app_id.rs"]
mod app_id;
#[cfg(windows)]
#[path = "../h264.rs"]
mod h264;
#[cfg(windows)]
#[path = "../mf_h264.rs"]
mod mf_h264;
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
#[path = "../update.rs"]
#[allow(dead_code)] // compartido con Reflex; la interfaz de Desk aún no lo usa (ver update.rs)
mod update;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod call;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod codec;
#[cfg(windows)]
mod config;
#[cfg(windows)]
mod dpapi;
#[cfg(windows)]
mod identity;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod input_capture;
#[cfg(windows)]
mod input_inject;
#[cfg(windows)]
mod protocol;
#[cfg(windows)]
mod rtc;
#[cfg(windows)]
mod signal;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod session_io;
#[cfg(windows)]
mod stream;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    app_id::set(dev_profile().unwrap_or(&app_id::DESK));
    if !instance::acquire() {
        return Ok(()); // ya hay un Reflex Desk abierto: se le ha pedido que se muestre
    }
    logs::init();
    logs::install_crash_log();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Reflex Desk")
            .with_inner_size([1320.0, 920.0])
            .with_min_inner_size([480.0, 600.0])
            .with_decorations(false)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).expect("icono válido")),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Reflex Desk", options, Box::new(|cc| Ok(Box::new(app::DeskApp::new(cc)))))
}

/// Solo en depuración: `REFLEX_DESK_PERFIL=b` abre otro Reflex Desk con su propia
/// carpeta de datos (y por tanto otra identidad), para probar dos PC en uno.
#[cfg(windows)]
fn dev_profile() -> Option<&'static app_id::AppId> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let p = std::env::var("REFLEX_DESK_PERFIL").ok().filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))?;
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    Some(Box::leak(Box::new(app_id::AppId {
        name: app_id::DESK.name,
        data_folder: leak(format!("{} ({p})", app_id::DESK.data_folder)),
        log_name: app_id::DESK.log_name,
        instance_tag: leak(format!("{}-{p}", app_id::DESK.instance_tag)),
        asset_prefix: app_id::DESK.asset_prefix,
    })))
}

/// Reflex Desk solo existe para Windows. En el resto de sistemas este ejecutable se
/// compila (el CI compila todo el crate) pero no hace nada.
#[cfg(not(windows))]
fn main() {
    eprintln!("Reflex Desk solo funciona en Windows.");
}
