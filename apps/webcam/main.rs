//! Reflex Webcam: el móvil Android como cámara del PC, por wifi o por cable, en Windows 11 y Ubuntu. Sale como una cámara más en Zoom,
//! Discord, el navegador y las demás.

// Los módulos compartidos con Reflex Mirror traen cosas que aquí no se usan.
#![allow(dead_code)]
// En release no abrimos una consola negra junto a la ventana.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Solo existe para Windows y Linux. En el resto se compila, pero no hace nada.
#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("Reflex Webcam solo funciona en Windows 11 y Ubuntu.");
}

#[cfg(any(windows, target_os = "linux"))]
fn main() -> eframe::Result<()> {
    use eframe::egui;
    // Copia con permiso de administrador: solo pone o quita la cámara, sin ventana.
    if let Some(code) = std::env::args().nth(1).and_then(|order| install::run(&order)) {
        std::process::exit(code as i32);
    }
    app_id::set(demo::app_id().unwrap_or(&app_id::WEBCAM));
    let demo = demo::Demo::from_env();
    // «Desinstalar» en Aplicaciones instaladas de Windows.
    let uninstall = std::env::args().any(|a| a == install::UNINSTALL);
    if demo.is_none() {
        if uninstall {
            app::ask_to_uninstall(); // lo lee esta ventana, o la que ya esté abierta
        }
        if !instance::acquire() {
            return Ok(()); // ya hay uno abierto: se le ha pedido que se muestre
        }
        logs::init();
        logs::install_crash_log();
        i18n::init();
        #[cfg(windows)]
        if !uninstall {
            start_menu::add(i18n::t("El móvil como cámara del PC", "Use your phone as a webcam"));
        }
        #[cfg(target_os = "linux")]
        menu::add();
    }
    let mut window = egui::ViewportBuilder::default().with_title("Reflex Webcam").with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/webcam/icon-256.png")).expect("icono válido")).with_inner_size(demo::size().unwrap_or(app::WINDOW)).with_min_inner_size(app::WINDOW_MIN).with_decorations(false);
    #[cfg(target_os = "linux")]
    {
        window = window.with_app_id(menu::APP_ID);
    }
    if demo.is_some() {
        // Las capturas se hacen fuera de la vista y sin quitarle el teclado a nadie.
        window = window.with_position([-4000.0, 0.0]).with_active(false).with_taskbar(false);
    }
    let options = eframe::NativeOptions { viewport: window, renderer: eframe::Renderer::Glow, centered: demo.is_none(), ..Default::default() };
    eframe::run_native("Reflex Webcam", options, Box::new(|cc| Ok(Box::new(app::WebcamApp::new(cc, demo, uninstall)))))
}

#[cfg(any(windows, target_os = "linux"))]
#[path = "../mirror/adb.rs"]
mod adb;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/app_id.rs"]
mod app_id;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/h264.rs"]
mod h264;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/i18n.rs"]
mod i18n;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/instance.rs"]
mod instance;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/logs.rs"]
mod logs;
#[cfg(windows)]
#[path = "../../shared/mf_h264.rs"]
mod mf_h264;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/paths.rs"]
mod paths;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../mirror/android/protocol.rs"]
mod protocol;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../mirror/setup.rs"]
mod setup;
#[cfg(windows)]
#[path = "../../shared/start_menu.rs"]
mod start_menu;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/update.rs"]
mod update;
/// La memoria compartida con la DLL de la cámara: los dos lados compilan el mismo archivo.
#[cfg(any(windows, target_os = "linux"))]
#[path = "windows-camera/src/shared.rs"]
mod shared;

#[cfg(any(windows, target_os = "linux"))]
mod app;
#[cfg(any(windows, target_os = "linux"))]
mod back;
#[cfg(any(windows, target_os = "linux"))]
mod cable;
#[cfg(any(windows, target_os = "linux"))]
#[cfg_attr(target_os = "linux", path = "linux/camera.rs")]
mod camera;
#[cfg(any(windows, target_os = "linux"))]
mod config;
#[cfg(any(windows, target_os = "linux"))]
mod demo;
#[cfg(any(windows, target_os = "linux"))]
#[cfg_attr(target_os = "linux", path = "linux/install.rs")]
mod install;
#[cfg(target_os = "linux")]
#[path = "linux/menu.rs"]
mod menu;
#[cfg(any(windows, target_os = "linux"))]
mod output;
#[cfg(any(windows, target_os = "linux"))]
mod picture;
#[cfg(any(windows, target_os = "linux"))]
mod theme;
#[cfg(any(windows, target_os = "linux"))]
mod ui;
#[cfg(any(windows, target_os = "linux"))]
mod who;
#[cfg(any(windows, target_os = "linux"))]
mod web;
#[cfg(any(windows, target_os = "linux"))]
mod wifi;
/// Guardar la clave de este PC cifrada con la cuenta de Windows. En Linux, en un archivo que solo lee este usuario.
#[cfg(any(windows, target_os = "linux"))]
#[path = "../desk/secret/mod.rs"]
mod secret;
