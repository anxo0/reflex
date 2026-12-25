// En release no abrimos una consola negra junto a la ventana en Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adb;
mod app_id;
mod android;
mod app;
mod audio;
mod companion;
mod h264;
mod i18n;
mod instance;
mod iphone;
mod logs;
#[cfg(windows)]
mod mf_h264;
mod miracast;
mod paths;
mod recorder;
mod setup;
mod update;
mod video;
mod window;

fn main() -> eframe::Result<()> {
    // Recién descargado para actualizar: se pone en su sitio y abre el instalado.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == update::PUT_IN_PLACE) {
        if let Some(target) = args.next() {
            let _ = update::put_in_place(std::path::Path::new(&target));
        }
        return Ok(());
    }
    if !instance::acquire() {
        return Ok(()); // ya hay un Reflex Mirror abierto: se le ha pedido que se muestre
    }
    paths::migrate_legacy_data();
    logs::init();
    logs::install_crash_log();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Reflex Mirror")
            .with_inner_size([440.0, 860.0])
            .with_min_inner_size([360.0, 560.0])
            .with_transparent(true)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).expect("icono válido")),
        // glow: el renderizador que permite ventana transparente en Windows.
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Reflex Mirror",
        options,
        Box::new(|cc| Ok(Box::new(app::ReflexApp::new(cc)))),
    )
}
