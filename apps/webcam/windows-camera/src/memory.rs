//! Crea la memoria donde la app deja sus imágenes.
//!
//! No hace falta un servicio propio: esta DLL corre en la sesión 0, donde cualquiera puede crear memoria `Global\`,
//! y la app solo la abre, que no pide más que estar en la lista de permisos de abajo.
// Adaptado de Lenny (GPL-3.0, https://github.com/spizganed/Lenny).

use std::ops::Deref;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::*;
use windows::core::{Error, HSTRING, Result};

use crate::shared::{self, Memory};

pub struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    memory: Memory,
}

// SAFETY: los identificadores y las vistas son del proceso, no de un hilo.
unsafe impl Send for Mapping {}

/// `owner` viene de un atributo que cualquier programa puede poner en su cámara. Uno falso solo crea memoria para el
/// usuario que nombra. Tiene que ser la cuenta de una persona, local o de Entra, nunca un grupo como «Todos».
/// También hace seguro el texto de permisos.
pub fn is_person(owner: &str) -> bool {
    let person = owner.starts_with("S-1-5-21-") || owner.starts_with("S-1-12-1-");
    person && owner.len() <= 184 && owner[1..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

impl Mapping {
    pub fn create(owner: &str) -> Option<Self> {
        if is_person(owner) { Self::open(owner).ok() } else { None }
    }

    fn open(owner: &str) -> Result<Self> {
        // SYSTEM y LOCAL SERVICE, donde Windows ejecuta esta DLL, pueden todo. La app puede leerla y escribirla. Nadie
        // más entra. La etiqueta deja a la app escribir en algo de un servicio.
        let rights = HSTRING::from(format!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;0x6;;;{owner})S:(ML;;NW;;;ME)"));
        unsafe {
            let mut descriptor = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&rights, SDDL_REVISION_1, &mut descriptor, None)?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            };
            let (name, access) = (HSTRING::from(shared::name(owner)), FILE_MAP_READ | FILE_MAP_WRITE);
            let size = shared::SIZE as u32;
            let handle = CreateFileMappingW(INVALID_HANDLE_VALUE, Some(&attributes), PAGE_READWRITE, 0, size, &name)
                // Puede existir, porque la app la conserva con la cámara cerrada. Entonces basta con estos permisos.
                .or_else(|_| OpenFileMappingW(access.0, false, &name));
            LocalFree(Some(HLOCAL(descriptor.0)));
            let handle = handle?;
            // Falla si la memoria existe y es más pequeña.
            let view = MapViewOfFile(handle, access, 0, 0, shared::SIZE);
            if view.Value.is_null() {
                let e = Error::from_thread();
                let _ = CloseHandle(handle);
                return Err(e);
            }
            Ok(Self { handle, view, memory: Memory::new(view.Value.cast()) })
        }
    }
}

impl Deref for Mapping {
    type Target = Memory;

    fn deref(&self) -> &Memory {
        &self.memory
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_person;

    #[test]
    fn only_people_own_memory() {
        assert!(is_person("S-1-5-21-1111111111-2222222222-3333333333-1001"));
        assert!(is_person("S-1-12-1-1-2-3-4"));
        assert!(!is_person("S-1-1-0"));
        assert!(!is_person("S-1-5-21-1)(A;;GA;;;WD"));
        assert!(!is_person(""));
    }
}
