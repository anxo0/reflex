//! Cosas sueltas que cada sistema hace a su manera: arrancar con el PC, el acceso del
//! menú, el nombre del PC, la versión del sistema y el borde de la ventana.

/// Con el que el escritorio de Linux reconoce la app: su acceso, su icono y sus permisos.
pub const APP_ID: &str = "io.github.anxo0.ReflexDesk";

/// Si el sistema pide su propio permiso para compartir la pantalla, en qué punto está.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareState {
    /// No hace falta, o ya está dado. `control`: si deja usar el ratón y el teclado.
    Ready { control: bool },
    /// El aviso del sistema espera respuesta.
    Asking,
    Refused,
}

/// Si en este sistema la persona tiene que confirmar además en el aviso del escritorio.
pub const SYSTEM_ASKS: bool = cfg!(target_os = "linux");

/// Si las teclas le llegan también a la ventana de la app: las que van al otro PC y las que
/// vienen de él. En Windows el gancho de teclado se las queda antes.
pub const KEYS_REACH_WINDOW: bool = !cfg!(windows);

/// Si los atajos que se queda el sistema necesitan un permiso para llegar al otro PC.
pub fn shortcuts_need_permission() -> bool {
    #[cfg(target_os = "macos")]
    return !crate::mac::access::accessibility();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Abre la página del sistema donde se da ese permiso.
pub fn ask_shortcuts_permission() {
    #[cfg(target_os = "macos")]
    crate::mac::access::ask_accessibility();
}

pub fn share_state() -> ShareState {
    #[cfg(target_os = "linux")]
    {
        use crate::linux::portal::{State, granted, state};
        match state() {
            State::Granted => ShareState::Ready { control: granted().is_some_and(|g| g.control) },
            State::Refused => ShareState::Refused,
            State::Idle | State::Asking => ShareState::Asking,
        }
    }
    #[cfg(target_os = "macos")]
    {
        use crate::mac::access;
        match (access::stopped(), access::screen()) {
            (true, _) => ShareState::Refused,
            (_, false) => ShareState::Asking,
            _ => ShareState::Ready { control: access::accessibility() },
        }
    }
    #[cfg(windows)]
    ShareState::Ready { control: true }
}

/// Si el aviso del sistema se aceptó sin marcar ninguna pantalla y ha vuelto a salir.
pub fn share_without_screen() -> bool {
    #[cfg(target_os = "linux")]
    return crate::linux::portal::no_screen();
    #[cfg(not(target_os = "linux"))]
    false
}

/// Si faltan permisos de macOS que la persona tiene que dar en Ajustes del Sistema: para
/// enseñar la pantalla y para dejar usar el ratón y el teclado.
pub fn missing_permissions() -> (bool, bool) {
    #[cfg(target_os = "macos")]
    return (!crate::mac::access::screen(), !crate::mac::access::accessibility());
    #[cfg(not(target_os = "macos"))]
    (false, false)
}

/// Si macOS pregunta cada vez que se comparte lo copiado, o ya no lo deja.
pub fn clipboard_asks() -> bool {
    #[cfg(target_os = "macos")]
    return crate::clipboard::asks_every_time();
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn ask_clipboard_permission() {
    #[cfg(target_os = "macos")]
    crate::mac::access::open_clipboard_page();
}

/// Solo hace falta en Mac.
#[cfg(not(target_os = "macos"))]
pub fn reopen_after_exit() {}

/// Vuelve a sacar el aviso del sistema.
pub fn ask_share_again() {
    #[cfg(target_os = "linux")]
    crate::linux::portal::retry();
    #[cfg(target_os = "macos")]
    {
        use crate::mac::access;
        match (access::stopped(), access::screen()) {
            (true, _) => access::set_stopped(false),
            (_, false) => access::ask_screen(),
            _ => access::ask_accessibility(),
        }
    }
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{AUTOSTART_NAME, no_window_border, os_version, pc_name, refresh_autostart, set_autostart, start_menu_shortcut};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use self::mac::{AUTOSTART_NAME, no_window_border, os_version, pc_name, refresh_autostart, reopen_after_exit, set_autostart, start_menu_shortcut};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{AUTOSTART_NAME, call_notice, clear_call_notice, no_window_border, os_version, pc_name, refresh_autostart, set_autostart, start_menu_shortcut};

/// Con este argumento se abre minimizado: es como lo lanza Windows al encender.
pub const AT_START: &str = "--inicio";
