//! Mensajes con el servidor de Reflex Desk: los mismos tipos que
//! `apps/desk/server/src/protocol.ts`. Si cambias uno, cambia el otro.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    /// Quien ayuda pide entrar (lleva su oferta WebRTC).
    Offer,
    /// El ayudado acepta (lleva su respuesta WebRTC).
    Accept,
    /// El ayudado rechaza, o se le acabó el tiempo.
    Reject,
    /// Quien ayuda se arrepiente antes de que contesten.
    Cancel,
    /// El ayudado ya está en otra sesión.
    Busy,
    /// Fin de la sesión.
    Bye,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMessage {
    Auth { code: String, pubkey: String, sig: String },
    Presence { codes: Vec<String> },
    Signal { to: String, kind: SignalKind, #[serde(skip_serializing_if = "Option::is_none")] data: Option<serde_json::Value> },
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadMsg,
    TooBig,
    NotAuthed,
    Expired,
    BadSig,
    CodeTaken,
    Replaced,
    RateLimited,
    Blocked,
    Offline,
    /// Un código que esta versión no conoce (el servidor es más nuevo).
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMessage {
    Challenge { nonce: String },
    Ready { code: String },
    Presence { online: Vec<String> },
    Signal { from: String, pubkey: String, kind: SignalKind, #[serde(default)] data: Option<serde_json::Value> },
    Error { code: ErrorCode, #[serde(default)] to: Option<String> },
}

/// Lo que se firma para autenticarse (igual que `authPayload` del servidor).
pub fn auth_payload(code: &str, nonce: &str) -> String {
    format!("reflex-auth|{code}|{nonce}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formato_igual_que_el_servidor() {
        let m = ClientMessage::Signal { to: "123456789".into(), kind: SignalKind::Offer, data: Some(serde_json::json!({"sdp": "v=0"})) };
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"t":"signal","to":"123456789","kind":"offer","data":{"sdp":"v=0"}}"#);
        assert_eq!(serde_json::to_string(&ClientMessage::Release).unwrap(), r#"{"t":"release"}"#);

        let s: ServerMessage = serde_json::from_str(r#"{"t":"error","code":"offline","to":"123456789"}"#).unwrap();
        assert_eq!(s, ServerMessage::Error { code: ErrorCode::Offline, to: Some("123456789".into()) });
        let s: ServerMessage = serde_json::from_str(r#"{"t":"error","code":"algo_nuevo"}"#).unwrap();
        assert_eq!(s, ServerMessage::Error { code: ErrorCode::Unknown, to: None });
        let s: ServerMessage = serde_json::from_str(r#"{"t":"signal","from":"1","pubkey":"k","kind":"bye"}"#).unwrap();
        assert_eq!(s, ServerMessage::Signal { from: "1".into(), pubkey: "k".into(), kind: SignalKind::Bye, data: None });
    }
}
