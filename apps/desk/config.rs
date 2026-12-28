//! Configuración fija de Reflex Desk.

/// Servidor de presencia y señalización (carpeta `apps/desk/server/`). Se puede cambiar al
/// compilar con la variable `REFLEX_DESK_SERVER`, y al ejecutar con la misma
/// variable de entorno (útil para probar con `npx wrangler dev`, que escucha en
/// `ws://localhost:8787`).
const DEFAULT_SERVER: &str = match option_env!("REFLEX_DESK_SERVER") {
    Some(s) => s,
    // El Worker de `apps/desk/server/`, desplegado en Cloudflare.
    None => "wss://reflex-desk.fontalejandro0.workers.dev",
};

pub fn server_url() -> String {
    std::env::var("REFLEX_DESK_SERVER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| DEFAULT_SERVER.to_string())
}

/// STUN para descubrir la dirección pública: gratis y sin cuenta.
pub const STUN_SERVERS: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];

/// Cada cuánto se manda el latido al servidor (lo contesta Cloudflare sin despertar
/// el objeto, ver `apps/desk/server/src/shard.ts`).
pub const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(45);

/// Cuánto espera una petición de entrada antes de rechazarse sola.
pub const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
