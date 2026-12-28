//! Reflex Desk: escritorio remoto entre PCs con Windows, libre y sin límite de tiempo.
//! Solo se entra en un PC que tenga Reflex Desk abierto y cuando la persona que está
//! delante lo acepta en ese momento: no hay servicio en segundo plano ni acceso
//! desatendido.

// Mientras se construye por fases hay piezas que aún no usa nadie.
#![allow(dead_code)]
// En release no abrimos una consola negra junto a la ventana.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/app_id.rs"]
mod app_id;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/h264.rs"]
mod h264;
#[cfg(windows)]
#[path = "../../shared/mf_h264.rs"]
mod mf_h264;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/i18n.rs"]
mod i18n;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/instance.rs"]
mod instance;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/logs.rs"]
#[allow(dead_code)] // `reveal` lo usará el botón «Copiar diagnóstico»
mod logs;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/paths.rs"]
#[allow(dead_code)] // las rutas de adb y scrcpy son solo de Reflex
mod paths;
#[cfg(windows)]
#[path = "../../shared/start_menu.rs"]
mod start_menu;
#[cfg(any(windows, target_os = "linux"))]
#[path = "../../shared/update.rs"]
#[allow(dead_code)] // compartido con Reflex
mod update;

#[cfg(any(windows, target_os = "linux"))]
mod admin;
#[cfg(any(windows, target_os = "linux"))]
mod app;
#[cfg(any(windows, target_os = "linux"))]
mod call;
#[cfg(any(windows, target_os = "linux"))]
mod capture;
#[cfg(any(windows, target_os = "linux"))]
mod clipboard;
#[cfg(any(windows, target_os = "linux"))]
mod codec;
#[cfg(any(windows, target_os = "linux"))]
mod cursor;
#[cfg(any(windows, target_os = "linux"))]
mod game_mouse;
#[cfg(windows)]
mod gpu_decode;
#[cfg(windows)]
mod gpu_encode;
#[cfg(windows)]
mod nvenc;
#[cfg(windows)]
mod nvenc_sys;
#[cfg(any(windows, target_os = "linux"))]
mod pace;
#[cfg(any(windows, target_os = "linux"))]
mod config;
#[cfg(any(windows, target_os = "linux"))]
mod health;
#[cfg(any(windows, target_os = "linux"))]
mod identity;
#[cfg(any(windows, target_os = "linux"))]
mod input;
#[cfg(any(windows, target_os = "linux"))]
mod input_capture;
#[cfg(any(windows, target_os = "linux"))]
mod input_inject;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "linux"))]
mod local_mouse;
#[cfg(any(windows, target_os = "linux"))]
mod overlay;
#[cfg(any(windows, target_os = "linux"))]
mod platform;
#[cfg(any(windows, target_os = "linux"))]
mod protocol;
#[cfg(any(windows, target_os = "linux"))]
mod rtc;
#[cfg(any(windows, target_os = "linux"))]
mod router;
#[cfg(any(windows, target_os = "linux"))]
mod signal;
#[cfg(any(windows, target_os = "linux"))]
mod sound;
#[cfg(any(windows, target_os = "linux"))]
mod store;
#[cfg(any(windows, target_os = "linux"))]
mod secret;
#[cfg(any(windows, target_os = "linux"))]
mod session_io;
#[cfg(any(windows, target_os = "linux"))]
mod soft_encode;
#[cfg(any(windows, target_os = "linux"))]
mod stream;
#[cfg(any(windows, target_os = "linux"))]
mod theme;
#[cfg(any(windows, target_os = "linux"))]
mod ui;

#[cfg(any(windows, target_os = "linux"))]
fn main() -> eframe::Result<()> {
    // Copia con permisos de administrador: solo aplica el ratón y el teclado que le
    // pasa la app abierta, sin ventana, y se cierra con ella.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--admin") {
        if let (Some(port), Some(key)) = (args.get(2), args.get(3)) {
            admin::run_helper(port, key);
        }
        return Ok(());
    }
    app_id::set(dev_profile().unwrap_or(&app_id::DESK));
    if !instance::acquire() {
        return Ok(()); // ya hay un Reflex Desk abierto: se le ha pedido que se muestre
    }
    logs::init();
    logs::install_crash_log();
    i18n::init();
    platform::start_menu_shortcut();
    router::prepare();
    let size = eframe::egui::vec2(1320.0, 920.0);
    #[cfg(target_os = "linux")]
    let size = match capture::monitors().iter().find(|m| m.primary) {
        Some(m) => app::fit_window(size, eframe::egui::vec2(m.width as f32, m.height as f32)),
        None => size,
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id(platform::APP_ID)
            .with_title("Reflex Desk")
            .with_inner_size(size)
            .with_min_inner_size(app::WINDOW_MIN)
            .with_decorations(false)
            .with_transparent(cfg!(target_os = "linux"))
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/desk-icon-256.png")).expect("icono válido")),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native("Reflex Desk", options, Box::new(|cc| Ok(Box::new(app::DeskApp::new(cc)))));
    router::finish();
    result
}

/// Solo en depuración: `REFLEX_DESK_PERFIL=b` abre otro Reflex Desk con su propia
/// carpeta de datos (y por tanto otra identidad), para probar dos PC en uno.
#[cfg(any(windows, target_os = "linux"))]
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
        version: app_id::DESK.version,
        tag_prefix: app_id::DESK.tag_prefix,
    })))
}

/// Reflex Desk solo existe para Windows. En el resto de sistemas este ejecutable se
/// compila (el CI compila todo el crate) pero no hace nada.
#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("Reflex Desk solo funciona en Windows.");
}
