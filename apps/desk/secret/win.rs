//! Cifrado con DPAPI de Windows, ligado al usuario: solo este usuario en este PC
//! puede descifrarlo. Así la clave privada de Reflex Desk no queda en claro.

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    run(data, true)
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    run(data, false)
}

fn run(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 || output.pbData.is_null() {
        bail!("DPAPI falló: {}", std::io::Error::last_os_error());
    }
    let out = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData as HLOCAL) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ida_y_vuelta() {
        let secret = b"clave de prueba de Reflex Desk";
        let sealed = super::protect(secret).unwrap();
        assert_ne!(&sealed[..], &secret[..]);
        assert_eq!(super::unprotect(&sealed).unwrap(), secret);
    }
}
