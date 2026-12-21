//! Lo que Reflex Desk recuerda entre aperturas: tus equipos, las últimas conexiones
//! y los ajustes. Archivos JSON en la carpeta de datos, escritos de forma atómica
//! (archivo temporal y renombrar) para no dejarlos a medias si se corta la luz.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;

/// Color de la pantallita de cada equipo, como en el diseño.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Swatch {
    #[default]
    Naranja,
    Verde,
    Amarillo,
    Gris,
    Azul,
    Rosa,
}

impl Swatch {
    pub const ALL: [Swatch; 6] = [Swatch::Naranja, Swatch::Verde, Swatch::Amarillo, Swatch::Gris, Swatch::Azul, Swatch::Rosa];

    /// El siguiente color libre para un equipo nuevo.
    pub fn next_free(used: &[Swatch]) -> Swatch {
        Swatch::ALL.into_iter().find(|s| !used.contains(s)).unwrap_or(Swatch::ALL[used.len() % Swatch::ALL.len()])
    }
}

/// Un equipo guardado en «Tus equipos».
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Nombre que le pones tú («Mamá»).
    pub name: String,
    /// Lo que dice su Reflex Desk de sí mismo («PC del salón»).
    #[serde(default)]
    pub label: String,
    pub code: String,
    /// Clave pública que se vio la primera vez (base64). Si un día llega otra, se avisa.
    #[serde(default)]
    pub pubkey: Option<String>,
    #[serde(default)]
    pub swatch: Swatch,
    /// Última vez que se le vio encendido (segundos Unix).
    #[serde(default)]
    pub last_seen: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Tú entraste en otro PC.
    Outgoing,
    /// Alguien entró en este PC.
    Incoming,
}

/// Una línea de «Últimas conexiones».
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub direction: Direction,
    pub code: String,
    pub name: String,
    /// Inicio (segundos Unix) y duración en segundos.
    pub started: i64,
    pub seconds: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AcceptMode {
    #[default]
    AskAlways,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    #[default]
    Auto,
    Smooth,
    Sharp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Nombre de este PC que ven los demás. Vacío: el nombre de Windows.
    pub pc_name: String,
    pub accept: AcceptMode,
    pub quality: Quality,
    /// «Usar la tarjeta gráfica para la imagen».
    pub use_gpu: bool,
    /// Si el portapapeles compartido viene activado al aceptar.
    pub clipboard_default: bool,
    pub theme: Theme,
    /// «Abrir Reflex Desk al iniciar Windows». Desactivado por defecto.
    pub autostart: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pc_name: String::new(),
            accept: AcceptMode::AskAlways,
            quality: Quality::Auto,
            use_gpu: true,
            clipboard_default: true,
            theme: Theme::Light,
            autostart: false,
        }
    }
}

impl Settings {
    /// El nombre que se manda a los demás.
    pub fn display_name(&self) -> String {
        let n = self.pc_name.trim();
        if n.is_empty() { windows_pc_name() } else { n.chars().take(40).collect() }
    }
}

pub fn windows_pc_name() -> String {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "Este PC".into())
}

/// Cuántas conexiones se guardan en el historial.
pub const HISTORY_LEN: usize = 50;

pub struct Store {
    pub devices: Vec<Device>,
    pub history: Vec<HistoryEntry>,
    pub settings: Settings,
}

impl Store {
    pub fn load() -> Self {
        Self {
            devices: read_json(&file("equipos.json")).unwrap_or_default(),
            history: read_json(&file("historial.json")).unwrap_or_default(),
            settings: read_json(&file("ajustes.json")).unwrap_or_default(),
        }
    }

    pub fn save_devices(&self) {
        save_json(&file("equipos.json"), &self.devices);
    }

    pub fn save_history(&self) {
        save_json(&file("historial.json"), &self.history);
    }

    pub fn save_settings(&self) {
        save_json(&file("ajustes.json"), &self.settings);
    }

    pub fn device(&self, code: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.code == code)
    }

    pub fn device_mut(&mut self, code: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.code == code)
    }

    /// Añade al historial (lo más nuevo primero) y lo guarda.
    pub fn push_history(&mut self, entry: HistoryEntry) {
        self.history.insert(0, entry);
        self.history.truncate(HISTORY_LEN);
        self.save_history();
    }
}

fn file(name: &str) -> PathBuf {
    crate::paths::data_dir().join(name)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            crate::logs::log(format!("No se pudo leer {}: {e}", path.display()));
            None
        }
    }
}

fn save_json<T: Serialize>(path: &Path, value: &T) {
    let result = serde_json::to_string_pretty(value).map_err(anyhow::Error::from).and_then(|t| write_atomic(path, t.as_bytes()));
    if let Err(e) = result {
        crate::logs::log(format!("No se pudo guardar {}: {e:#}", path.display()));
    }
}

/// Escribe en un temporal al lado y lo renombra encima: o queda el viejo o el nuevo.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ajustes_por_defecto_y_campos_que_faltan() {
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(s.theme, Theme::Dark);
        assert!(!s.autostart);
        assert!(s.use_gpu);
        assert_eq!(s.accept, AcceptMode::AskAlways);
    }

    #[test]
    fn colores_libres() {
        assert_eq!(Swatch::next_free(&[]), Swatch::Naranja);
        assert_eq!(Swatch::next_free(&[Swatch::Naranja, Swatch::Verde]), Swatch::Amarillo);
        assert_eq!(Swatch::next_free(&Swatch::ALL), Swatch::ALL[0]);
    }

    #[test]
    fn escritura_atomica() {
        let dir = std::env::temp_dir().join(format!("reflexdesk-test-{}", std::process::id()));
        let p = dir.join("x.json");
        write_atomic(&p, b"uno").unwrap();
        write_atomic(&p, b"dos").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"dos");
        let _ = std::fs::remove_dir_all(dir);
    }
}
