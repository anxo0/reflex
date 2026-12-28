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
    Graphite,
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
    /// «Iniciar con el PC». Desactivado por defecto.
    pub autostart: bool,
    /// «Guardar la última imagen de cada pantalla» para las conexiones rápidas.
    pub save_screens: bool,
    /// Marco de color alrededor de la pantalla mientras alguien está en este PC.
    pub show_frame: bool,
    /// En pruebas, solo en Linux: codificar lo que se envía con la tarjeta gráfica.
    pub linux_card_encode: bool,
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
            save_screens: true,
            show_frame: true,
            linux_card_encode: false,
        }
    }
}

impl Settings {
    /// Si al enseñar esta pantalla se puede codificar con la tarjeta gráfica.
    pub fn sends_with_card(&self) -> bool {
        if cfg!(target_os = "linux") { self.linux_card_encode } else { self.use_gpu }
    }

    /// El nombre que se manda a los demás.
    pub fn display_name(&self) -> String {
        let n = self.pc_name.trim();
        if n.is_empty() { crate::platform::pc_name() } else { n.chars().take(40).collect() }
    }
}

/// Cuántas conexiones se guardan en el historial.
pub const HISTORY_LEN: usize = 50;

pub struct Store {
    pub devices: Vec<Device>,
    pub history: Vec<HistoryEntry>,
    pub settings: Settings,
    /// Códigos de tus equipos que ahora mismo tienen Reflex Desk abierto (no se guarda).
    pub online: std::collections::HashSet<String>,
}

impl Store {
    pub fn load() -> Self {
        Self {
            devices: read_json(&file("equipos.json")).unwrap_or_default(),
            history: read_json(&file("historial.json")).unwrap_or_default(),
            settings: read_json(&file("ajustes.json")).unwrap_or_default(),
            online: Default::default(),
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

    /// Qué sabemos de un código que llega con esta clave.
    pub fn trust(&self, code: &str, pubkey: &str) -> crate::call::Trust {
        trust_in(&self.devices, code, pubkey)
    }

    /// Tras una sesión: guarda el equipo si no estaba (solo los que tú llamaste) y
    /// fija su clave si aún no la tenía.
    pub fn remember(&mut self, code: &str, name: &str, pubkey: &str, add_if_missing: bool) {
        let now = now();
        if let Some(d) = self.device_mut(code) {
            if d.pubkey.is_none() {
                d.pubkey = Some(pubkey.to_string());
            }
            d.label = name.to_string();
            d.last_seen = Some(now);
        } else if add_if_missing {
            let used: Vec<Swatch> = self.devices.iter().map(|d| d.swatch).collect();
            self.devices.push(Device {
                name: name.to_string(),
                label: name.to_string(),
                code: code.to_string(),
                pubkey: Some(pubkey.to_string()),
                swatch: Swatch::next_free(&used),
                last_seen: Some(now),
            });
        } else {
            return;
        }
        self.save_devices();
    }

    /// Aceptar la clave nueva de un equipo guardado («Sí, es el mismo PC»).
    pub fn trust_new_key(&mut self, code: &str, pubkey: &str) {
        if let Some(d) = self.device_mut(code) {
            d.pubkey = Some(pubkey.to_string());
            self.save_devices();
        }
    }

    /// Añadir a mano un equipo por su código.
    pub fn add_device(&mut self, code: &str, name: &str) {
        if self.device(code).is_some() {
            return;
        }
        let used: Vec<Swatch> = self.devices.iter().map(|d| d.swatch).collect();
        self.devices.push(Device { name: name.to_string(), label: String::new(), code: code.to_string(), pubkey: None, swatch: Swatch::next_free(&used), last_seen: None });
        self.save_devices();
    }

    pub fn rename_device(&mut self, code: &str, name: &str) {
        if let Some(d) = self.device_mut(code) {
            d.name = name.trim().chars().take(40).collect();
            self.save_devices();
        }
    }

    /// Cuándo fue y cuánto duró la última conexión con ese equipo.
    pub fn last_session(&self, code: &str) -> Option<&HistoryEntry> {
        self.history.iter().find(|h| h.code == code)
    }

    pub fn remove_device(&mut self, code: &str) {
        self.devices.retain(|d| d.code != code);
        let _ = std::fs::remove_file(screen_path(code));
        self.save_devices();
    }

    /// Respuesta de presencia: quién está encendido.
    pub fn set_online(&mut self, online: Vec<String>) {
        let now = now();
        let mut changed = false;
        for c in &online {
            if let Some(d) = self.device_mut(c) {
                d.last_seen = Some(now);
                changed = true;
            }
        }
        self.online = online.into_iter().collect();
        if changed {
            self.save_devices();
        }
    }

    pub fn device_codes(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.code.clone()).collect()
    }

    /// Añade al historial (lo más nuevo primero) y lo guarda.
    pub fn push_history(&mut self, entry: HistoryEntry) {
        self.history.insert(0, entry);
        self.history.truncate(HISTORY_LEN);
        self.save_history();
    }
}

/// Lo mismo que [`Store::trust`] sobre una lista suelta (para usarla sin pedir
/// prestado todo el almacén).
pub fn trust_in(devices: &[Device], code: &str, pubkey: &str) -> crate::call::Trust {
    match devices.iter().find(|d| d.code == code) {
        None => crate::call::Trust::Unknown,
        // Guardado a mano sin conectar nunca: la primera clave que llega se queda.
        Some(d) if d.pubkey.is_none() => crate::call::Trust::Known,
        Some(d) if d.pubkey.as_deref() == Some(pubkey) => crate::call::Trust::Known,
        Some(_) => crate::call::Trust::KeyChanged,
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Última imagen guardada de la pantalla de un equipo.
pub fn screen_path(code: &str) -> PathBuf {
    crate::paths::data_dir().join("pantallas").join(format!("{code}.png"))
}

/// Borra todas las imágenes guardadas (al desactivar el ajuste).
pub fn forget_screens() {
    let _ = std::fs::remove_dir_all(crate::paths::data_dir().join("pantallas"));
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
/// En Linux, además, solo lo puede leer este usuario: aquí va también la clave del PC.
#[cfg(target_os = "linux")]
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    Ok(crate::secret::write_private(path, data)?)
}

#[cfg(not(target_os = "linux"))]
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
    fn los_ajustes_de_la_0_6_0_no_encienden_lo_que_esta_en_pruebas() {
        let saved = r#"{"pc_name":"Salón","accept":"never","quality":"auto","use_gpu":true,"clipboard_default":false,"theme":"graphite","autostart":false,"save_screens":true,"show_frame":true}"#;
        let s: Settings = serde_json::from_str(saved).unwrap();
        assert_eq!((s.pc_name.as_str(), s.accept, s.theme, s.clipboard_default), ("Salón", AcceptMode::Never, Theme::Graphite, false));
        assert!(!s.linux_card_encode && !Settings::default().linux_card_encode);
        // En Windows se sigue mandando con la tarjeta; en Linux, solo si se enciende.
        assert_eq!(s.sends_with_card(), !cfg!(target_os = "linux"));
        let on = Settings { linux_card_encode: true, ..s };
        assert!(on.sends_with_card());
        assert_eq!(serde_json::from_str::<Settings>(&serde_json::to_string(&on).unwrap()).unwrap(), on);
    }

    #[test]
    fn colores_libres() {
        assert_eq!(Swatch::next_free(&[]), Swatch::Naranja);
        assert_eq!(Swatch::next_free(&[Swatch::Naranja, Swatch::Verde]), Swatch::Amarillo);
        assert_eq!(Swatch::next_free(&Swatch::ALL), Swatch::ALL[0]);
    }

    #[test]
    fn confianza_en_tus_equipos() {
        use crate::call::Trust;
        let mut s = Store { devices: Vec::new(), history: Vec::new(), settings: Settings::default(), online: Default::default() };
        let d = |code: &str, key: Option<&str>| Device { name: "Mamá".into(), label: String::new(), code: code.into(), pubkey: key.map(Into::into), swatch: Swatch::Verde, last_seen: None };
        s.devices.push(d("111111111", Some("A")));
        s.devices.push(d("222222222", None));
        assert_eq!(s.trust("111111111", "A"), Trust::Known);
        assert_eq!(s.trust("111111111", "B"), Trust::KeyChanged);
        assert_eq!(s.trust("222222222", "Z"), Trust::Known);
        assert_eq!(s.trust("333333333", "A"), Trust::Unknown);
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
