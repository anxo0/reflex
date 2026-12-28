//! Qué aplicación está corriendo. Reflex y Reflex Desk comparten módulos (registro,
//! rutas, una sola instancia, actualizador), pero cada una tiene su carpeta de datos,
//! su registro, su mutex y sus archivos en las releases. Cada `main` fija la suya al
//! arrancar con [`set`]; sin fijar, se asume Reflex.

use std::sync::OnceLock;

pub struct AppId {
    /// Nombre visible: «Reflex Mirror», «Reflex Desk».
    pub name: &'static str,
    /// Carpeta dentro de `%LOCALAPPDATA%`.
    pub data_folder: &'static str,
    /// Nombre del registro sin extensión (`reflex` da `reflex.log`).
    pub log_name: &'static str,
    /// Parte fija de los nombres del mutex y del evento de una sola instancia.
    pub instance_tag: &'static str,
    /// Prefijo de los archivos de la release: `ReflexMirror-windows-x64-setup.exe`, `ReflexDesk.exe`.
    pub asset_prefix: &'static str,
    /// Versión de esta app. Reflex usa la de Cargo.toml; Reflex Desk lleva la suya
    /// (`apps/desk/VERSION`) porque se publica por separado.
    pub version: &'static str,
    /// Comienzo de los tags de sus releases: `v0.1.8` para Reflex, `reflex-desk-v0.1.9` para Desk.
    pub tag_prefix: &'static str,
}

pub const REFLEX: AppId = AppId {
    name: "Reflex Mirror",
    data_folder: "Reflex",
    log_name: "reflex",
    instance_tag: "Reflex-2F3DBCE5",
    asset_prefix: "ReflexMirror",
    version: env!("CARGO_PKG_VERSION"),
    tag_prefix: "v",
};

#[allow(dead_code)] // solo lo usa el ejecutable de Reflex Desk
pub const DESK: AppId = AppId {
    name: "Reflex Desk",
    data_folder: "Reflex Desk",
    log_name: "reflexdesk",
    instance_tag: "ReflexDesk-7C41A9E2",
    asset_prefix: "ReflexDesk",
    version: include_str!("../apps/desk/VERSION"),
    tag_prefix: "reflex-desk-v",
};

#[allow(dead_code)] // solo lo usa el ejecutable de Reflex Webcam
pub const WEBCAM: AppId = AppId {
    name: "Reflex Webcam",
    data_folder: "Reflex Webcam",
    log_name: "reflexwebcam",
    instance_tag: "ReflexWebcam-B51E07D4",
    asset_prefix: "ReflexWebcam",
    version: include_str!("../apps/webcam/VERSION"),
    tag_prefix: "reflex-webcam-v",
};

static CURRENT: OnceLock<&'static AppId> = OnceLock::new();

/// Fija la aplicación. Solo cuenta la primera llamada.
#[allow(dead_code)]
pub fn set(id: &'static AppId) {
    let _ = CURRENT.set(id);
}

pub fn get() -> &'static AppId {
    CURRENT.get().copied().unwrap_or(&REFLEX)
}
