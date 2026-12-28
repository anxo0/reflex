//! DLL de la cámara «Reflex Webcam». La carga el servicio de cámaras de Windows, que también atiende a las webcams
//! de verdad: ningún pánico sale de un método COM y aquí no se espera a nadie.
//!
//! Adaptada de `lenny-camera-win` (Lenny, GPL-3.0, https://github.com/spizganed/Lenny). La registra el instalador
//! (o el botón «Reparar» de la app), no ella misma.
#![cfg(windows)]
#![allow(non_snake_case)]

mod activate;
mod memory;
pub mod shared;
mod source;
mod stream;

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, E_UNEXPECTED, HMODULE, S_FALSE, S_OK};
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, Result};

/// Ejecuta el cuerpo de un método COM. Un pánico se convierte en error.
fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

/// Cualquier dirección dentro de esta DLL.
static AQUI: u16 = 0;

/// # Safety
/// COM la llama con punteros válidos.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let r = guard(|| {
        if class.is_null() || iid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *out = std::ptr::null_mut() };
        if unsafe { *class } != GUID::from_u128(shared::CLSID) {
            return Err(CLASS_E_CLASSNOTAVAILABLE.into());
        }
        // El hilo puede seguir vivo cuando ya no quedan objetos: la DLL no se descarga hasta que acaba el proceso.
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN;
        unsafe { GetModuleHandleExW(flags, PCWSTR(&raw const AQUI), &mut HMODULE::default())? };
        let factory: IClassFactory = activate::Factory.into();
        unsafe { factory.query(iid, out) }.ok()
    });
    r.map_or_else(|e| e.code(), |()| S_OK)
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
