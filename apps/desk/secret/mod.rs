//! Guarda la clave privada de este PC sin dejarla en claro: `protect` la cierra y
//! `unprotect` la abre, con lo que ofrece cada sistema.

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use self::win::{protect, unprotect};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::{protect, unprotect, write_private};
