//! Lo que se recuerda entre una vez y otra.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
    Graphite,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Known {
    pub serial: String,
    pub name: String,
    /// Último día que se usó, contado desde el año 1.
    #[serde(default)]
    pub day: i32,
    /// Por wifi: su clave. Solo entra solo el móvil que la tenga.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Por wifi: la última dirección que tuvo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<std::net::Ipv4Addr>,
    /// Su número de serie, si también se ha usado por cable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable: Option<String>,
    /// La marca, el fabricante y el modelo, para dibujarlo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub make: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Calidad al conectar.
    pub height: u32,
    pub fps: u32,
    pub start_covered: bool,
    pub auto_connect: bool,
    pub theme: Theme,
    pub phones: Vec<Known>,
    /// La cámara que se ha dejado sin activar: no se vuelve a preguntar por ella.
    pub declined: String,
}

impl Default for Config {
    fn default() -> Self {
        Self { height: 1080, fps: 60, start_covered: false, auto_connect: true, theme: Theme::System, phones: Vec::new(), declined: String::new() }
    }
}

fn path() -> std::path::PathBuf {
    crate::paths::data_dir().join("ajustes.json")
}

pub fn today() -> i32 {
    chrono::Datelike::num_days_from_ce(&chrono::Local::now().date_naive())
}

impl Known {
    pub fn is(&self, serial: &str) -> bool {
        self.serial == serial || self.cable.as_deref() == Some(serial)
    }

    pub fn used(&self) -> String {
        use crate::i18n::{t, tf};
        use chrono::Datelike;
        let ago = today() - self.day;
        let Some(date) = chrono::NaiveDate::from_num_days_from_ce_opt(self.day) else { return String::new() };
        match ago {
            ..=0 => t("Usado hoy", "Used today").into(),
            1 => t("Usado ayer", "Used yesterday").into(),
            2..=6 => {
                let days = [("lunes", "Monday"), ("martes", "Tuesday"), ("miércoles", "Wednesday"), ("jueves", "Thursday"), ("viernes", "Friday"), ("sábado", "Saturday"), ("domingo", "Sunday")];
                let (es, en) = days[date.weekday().num_days_from_monday() as usize];
                tf!("Usado el {es}", "Used on {en}")
            }
            7..=300 => {
                let months = [("enero", "January"), ("febrero", "February"), ("marzo", "March"), ("abril", "April"), ("mayo", "May"), ("junio", "June"), ("julio", "July"), ("agosto", "August"), ("septiembre", "September"), ("octubre", "October"), ("noviembre", "November"), ("diciembre", "December")];
                let ((es, en), day) = (months[date.month0() as usize], date.day());
                tf!("Usado el {day} de {es}", "Used on {en} {day}")
            }
            _ => t("Hace mucho que no se usa", "Not used in a long time").into(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let read = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Self>(&b).ok()).unwrap_or_default();
        Self { height: if read.height == 720 { 720 } else { 1080 }, fps: if read.fps == 30 { 30 } else { 60 }, ..read }
    }

    pub fn save(&self) {
        let p = path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        // Primero aparte: un corte a medias no deja los ajustes rotos.
        let new = p.with_extension("nuevo");
        let done = std::fs::write(&new, serde_json::to_vec_pretty(self).unwrap()).and_then(|()| std::fs::rename(&new, &p));
        if let Err(e) = done {
            crate::logs::log(format!("No se pudieron guardar los ajustes: {e}"));
        }
    }

    pub fn remember(&mut self, serial: &str, name: &str) {
        let known = match self.phones.iter().position(|k| k.is(serial)) {
            Some(i) => Known { name: name.into(), day: today(), ..self.phones.remove(i) },
            None => Known { serial: serial.into(), name: name.into(), day: today(), key: None, addr: None, cable: None, make: String::new() },
        };
        self.phones.insert(0, known);
        self.save();
    }

    /// Un móvil por wifi. Si ya estaba guardado por cable con el mismo nombre, es el mismo.
    pub fn remember_wifi(&mut self, serial: &str, name: &str, key: &str, addr: Option<std::net::Ipv4Addr>) {
        let old = self.phones.iter().position(|k| k.serial == serial).or_else(|| self.phones.iter().position(|k| k.key.is_none() && k.name == name)).map(|i| self.phones.remove(i));
        let cable = old.as_ref().and_then(|k| k.cable.clone().or_else(|| k.key.is_none().then(|| k.serial.clone())));
        let make = old.as_ref().map(|k| k.make.clone()).unwrap_or_default();
        let addr = addr.or_else(|| old.and_then(|k| k.addr));
        self.phones.insert(0, Known { serial: serial.into(), name: name.into(), day: today(), key: Some(key.into()), addr, cable, make });
        self.save();
    }

    pub fn known(&self, serial: &str) -> Option<&str> {
        self.phones.iter().find(|k| k.is(serial)).map(|k| k.name.as_str())
    }
}
