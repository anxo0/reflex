//! Qué programa tiene abierta la cámara. El servicio de cámaras no lo dice, pero Windows lo apunta para su página de
//! privacidad (la que enseña «en uso ahora»): se lee de ahí, sin escribir nada.

/// El programa que mira, si hay uno y solo uno usando una cámara. Con dos no se sabe cuál es: mejor no decir ninguno.
pub fn watching() -> Option<String> {
    let mut names = using();
    names.sort();
    names.dedup();
    (names.len() == 1).then(|| names.remove(0))
}

/// Nombre para enseñar, a partir de lo que apunta Windows: la ruta de un programa con «#» en vez de «\», o el nombre de
/// familia de una app de la Tienda.
fn friendly(key: &str) -> String {
    let store = !key.contains('#');
    let name = if store {
        let app = key.split('_').next().unwrap_or(key);
        app.rsplit('.').next().unwrap_or(app)
    } else {
        let exe = key.rsplit('#').next().unwrap_or(key);
        exe.strip_suffix(".exe").or(exe.strip_suffix(".EXE")).unwrap_or(exe)
    };
    let known = [
        ("discord", "Discord"),
        ("zoom", "Zoom"),
        ("obs64", "OBS"),
        ("obs32", "OBS"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("teams", "Teams"),
        ("whatsapp", "WhatsApp"),
        ("telegram", "Telegram"),
        ("skype", "Skype"),
        ("slack", "Slack"),
    ];
    let low = name.to_lowercase();
    if low == "windowscamera" {
        return crate::i18n::t("Cámara", "Camera").into();
    }
    if low == "obs" {
        return "OBS".into();
    }
    if let Some((_, name)) = known.iter().find(|(k, _)| low.contains(k)) {
        return (*name).into();
    }
    let mut letters = name.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Los que tienen abierta la cámara. PipeWire la abre en nombre de otro programa, que no se sabe cuál es.
#[cfg(target_os = "linux")]
fn using() -> Vec<String> {
    crate::camera::users().iter().filter(|n| !["pipewire", "wireplumber"].contains(&n.as_str())).map(|n| friendly(&format!("#{n}"))).collect()
}

#[cfg(windows)]
fn using() -> Vec<String> {
    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
    let own = std::env::current_exe().map(|p| p.display().to_string().replace('\\', "#")).unwrap_or_default();
    let programs = format!(r"{STORE}\NonPackaged");
    [STORE, &programs]
        .into_iter()
        .flat_map(|root| registry::children(root).into_iter().map(move |k| (format!(r"{root}\{k}"), k)))
        .filter(|(path, key)| *key != own && registry::number(path, "LastUsedTimeStart").is_some_and(|t| t != 0) && registry::number(path, "LastUsedTimeStop") == Some(0))
        .map(|(_, key)| friendly(&key))
        .collect()
}

#[cfg(windows)]
mod registry {
    use windows_sys::Win32::System::Registry::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub fn children(path: &str) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: punteros a valores locales del tamaño indicado; la clave se cierra aquí.
        unsafe {
            let mut key = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return out;
            }
            let mut name = [0u16; 512];
            for i in 0.. {
                let mut n = name.len() as u32;
                if RegEnumKeyExW(key, i, name.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                    break;
                }
                out.push(String::from_utf16_lossy(&name[..n as usize]));
            }
            RegCloseKey(key);
        }
        out
    }

    pub fn number(path: &str, value: &str) -> Option<u64> {
        let (mut v, mut n) = (0u64, 8u32);
        // SAFETY: el valor es de 8 bytes y Windows no escribe más de lo que dice `n`.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_QWORD, std::ptr::null_mut(), (&raw mut v).cast(), &mut n) };
        (r == 0).then_some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::friendly;

    #[test]
    fn names_people_know() {
        assert_eq!(friendly("C:#Users#ana#AppData#Local#Discord#app-1.0.9258#Discord.exe"), "Discord");
        assert_eq!(friendly("C:#Program Files#Google#Chrome#Application#chrome.exe"), "Chrome");
        assert_eq!(friendly("5319275A.WhatsAppDesktop_cv1g1gvanyjgm"), "WhatsApp");
        assert_eq!(friendly("MSTeams_8wekyb3d8bbwe"), "Teams");
        assert_eq!(friendly("C:#cosas#ventana.exe"), "Ventana");
        assert_eq!(friendly("#firefox"), "Firefox");
        assert_eq!(friendly("#obs"), "OBS");
    }

    #[test]
    fn reading_does_not_fail() {
        super::watching();
    }
}
