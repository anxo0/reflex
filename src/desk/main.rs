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
#[allow(dead_code)] // compartido con Reflex
mod update;

#[cfg(windows)]
mod admin;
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
mod local_mouse;
#[cfg(windows)]
mod protocol;
#[cfg(windows)]
mod rtc;
#[cfg(windows)]
mod signal;
#[cfg(windows)]
mod sound;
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
    start_menu_shortcut();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Reflex Desk")
            .with_inner_size([1320.0, 920.0])
            .with_min_inner_size(app::WINDOW_MIN)
            .with_decorations(false)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/desk-icon-256.png")).expect("icono válido")),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Reflex Desk", options, Box::new(|cc| Ok(Box::new(app::DeskApp::new(cc)))))
}

/// El exe suelto (ni instalado ni portable) se apunta en el menú Inicio, así sale al
/// buscar «Reflex Desk» en Windows esté donde esté. Se reescribe al abrir, por si el exe
/// se ha movido; la actualización cambia el exe en el mismo sitio.
#[cfg(windows)]
fn start_menu_shortcut() {
    if cfg!(debug_assertions) || paths::is_portable() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent().map(|d| d.to_path_buf()) else { return };
    if dir.join("unins000.exe").is_file() {
        return; // instalado: el acceso es del instalador
    }
    let Some(programs) = dirs::data_dir().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs")) else { return };
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface as _};
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
            let r = (|| -> windows::core::Result<()> {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(exe.as_path()))?;
                link.SetWorkingDirectory(&HSTRING::from(dir.as_path()))?;
                link.SetDescription(&HSTRING::from("Escritorio remoto de la familia Reflex"))?;
                link.cast::<IPersistFile>()?.Save(&HSTRING::from(programs.join("Reflex Desk.lnk").as_path()), true)?;
                Ok(())
            })();
            if let Err(e) = r {
                logs::log(format!("No se pudo crear el acceso del menú Inicio: {e}"));
            }
            CoUninitialize();
        }
    });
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
        version: app_id::DESK.version,
        tag_prefix: app_id::DESK.tag_prefix,
    })))
}

/// Reflex Desk solo existe para Windows. En el resto de sistemas este ejecutable se
/// compila (el CI compila todo el crate) pero no hace nada.
#[cfg(not(windows))]
fn main() {
    eprintln!("Reflex Desk solo funciona en Windows.");
}
