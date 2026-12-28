//! Identidad de este PC en Reflex Desk: su código de 9 cifras y su clave ed25519.
//!
//! Se crean la primera vez que se abre la app, una por usuario de Windows, y se
//! guardan en `identidad.json` dentro de la carpeta de datos. La clave privada va
//! cifrada con DPAPI. El servidor deja usar un código solo a la clave que lo registró
//! primero, y la otra persona comprueba con esa clave que la conexión WebRTC es de
//! verdad con este PC (ver `rtc.rs`).

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};

pub struct Identity {
    pub code: String,
    signing: SigningKey,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    code: String,
    /// Clave pública en base64, solo para mirarla a mano.
    pubkey: String,
    /// Semilla de la clave privada, cifrada con DPAPI y en base64.
    secret: String,
}

impl Identity {
    /// Carga la identidad o la crea si no existe (o si no se puede leer).
    pub fn load_or_create() -> Result<Self> {
        let path = path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            match Self::parse(&text) {
                Ok(id) => return Ok(id),
                // Por ejemplo, la carpeta portable se copió a otro PC: DPAPI no
                // descifra en otro usuario. Se empieza de cero con otra identidad.
                Err(e) => crate::logs::log(format!("Identidad no válida, se crea otra: {e:#}")),
            }
        }
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("sin fuente de aleatoriedad: {e}"))?;
        let id = Self { code: random_code()?, signing: SigningKey::from_bytes(&seed) };
        id.save()?;
        crate::logs::log(format!("Identidad nueva: código {}", format_code(&id.code)));
        Ok(id)
    }

    /// Identidad de usar y tirar, sin guardar, para las pruebas.
    #[cfg(test)]
    pub fn ephemeral(code: &str) -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        Self { code: code.to_string(), signing: SigningKey::from_bytes(&seed) }
    }

    /// Identidad fija (misma clave siempre), para las pruebas contra un servidor.
    #[cfg(test)]
    pub fn from_seed(code: &str, seed: [u8; 32]) -> Self {
        Self { code: code.to_string(), signing: SigningKey::from_bytes(&seed) }
    }

    fn parse(text: &str) -> Result<Self> {
        let stored: Stored = serde_json::from_str(text)?;
        let sealed = B64.decode(stored.secret)?;
        let seed: [u8; 32] = crate::secret::unprotect(&sealed)?.try_into().map_err(|_| anyhow::anyhow!("semilla de tamaño incorrecto"))?;
        anyhow::ensure!(is_code(&stored.code), "código no válido");
        Ok(Self { code: stored.code, signing: SigningKey::from_bytes(&seed) })
    }

    fn save(&self) -> Result<()> {
        let stored = Stored {
            code: self.code.clone(),
            pubkey: self.pubkey_b64(),
            secret: B64.encode(crate::secret::protect(self.signing.as_bytes())?),
        };
        crate::store::write_atomic(&path(), serde_json::to_string_pretty(&stored)?.as_bytes()).context("no se pudo guardar la identidad")
    }

    /// «Código nuevo»: misma clave, otro código. Quien tenga el viejo ya no podrá llamar.
    pub fn new_code(&mut self) -> Result<()> {
        self.code = random_code()?;
        self.save()
    }

    pub fn pubkey(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn pubkey_b64(&self) -> String {
        B64.encode(self.pubkey())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.signing.sign(msg).to_bytes()
    }

    pub fn sign_b64(&self, msg: &[u8]) -> String {
        B64.encode(self.sign(msg))
    }
}

fn path() -> PathBuf {
    crate::paths::data_dir().join("identidad.json")
}

fn random_code() -> Result<String> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("sin fuente de aleatoriedad: {e}"))?;
    // 100 000 000 a 999 999 999: nunca empieza por cero, así no se pierde al dictarlo.
    Ok((100_000_000 + u64::from_le_bytes(b) % 900_000_000).to_string())
}

pub fn is_code(s: &str) -> bool {
    s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0')
}

/// «482913076» → «482 913 076», como se dicta.
pub fn format_code(code: &str) -> String {
    if code.len() != 9 {
        return code.to_string();
    }
    format!("{} {} {}", &code[0..3], &code[3..6], &code[6..9])
}

/// Lo que escribe o pega alguien («482 913 076», «482-913-076») → «482913076».
pub fn parse_code(input: &str) -> Option<String> {
    let digits: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '.').collect();
    is_code(&digits).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigos() {
        for _ in 0..1000 {
            assert!(is_code(&random_code().unwrap()));
        }
        assert_eq!(format_code("482913076"), "482 913 076");
        assert_eq!(parse_code(" 482 913-076 ").as_deref(), Some("482913076"));
        assert_eq!(parse_code("082913076"), None);
        assert_eq!(parse_code("48291307"), None);
        assert_eq!(parse_code("48291307a"), None);
    }
}
