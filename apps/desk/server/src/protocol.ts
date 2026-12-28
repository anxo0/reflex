// Mensajes entre Reflex Desk y el servidor. Todo es JSON por un WebSocket.
// La app de Rust tiene los mismos tipos en `apps/desk/protocol.rs`: si cambias uno,
// cambia el otro.
//
// El servidor solo presenta a los dos PC: autentica códigos, dice quién está
// encendido y reenvía la señalización (oferta y respuesta de WebRTC). Nunca ve la
// imagen ni la entrada, que van directas y cifradas entre los dos PC.

/** Número de Durable Objects entre los que se reparten los códigos. */
export const SHARDS = 16;

/** Código de 9 cifras sin espacios; nunca empieza por 0. */
export const CODE_RE = /^[1-9][0-9]{8}$/;

/** Lo más grande que aceptamos en un mensaje (una oferta SDP ronda los 4 KB). */
export const MAX_MESSAGE_BYTES = 32 * 1024;

/** Lo que puede pedir el ayudado o el que ayuda en un mensaje `signal`. */
export const SIGNAL_KINDS = ["offer", "accept", "reject", "cancel", "busy", "bye"] as const;
export type SignalKind = (typeof SIGNAL_KINDS)[number];

export type ErrorCode =
  | "bad_msg" // el mensaje no se entiende
  | "too_big" // pasa de MAX_MESSAGE_BYTES
  | "not_authed" // hay que autenticarse antes
  | "expired" // el reto caducó
  | "bad_sig" // la firma no vale
  | "code_taken" // ese código es de otra clave: hay que generar otro
  | "replaced" // se ha conectado otra vez el mismo código: esta conexión sobra
  | "rate_limited" // demasiados intentos
  | "blocked" // ese PC ha rechazado varias veces seguidas a quien llama
  | "offline"; // el código de destino no tiene Reflex Desk abierto

// Del cliente al servidor.
export type ClientMessage =
  | { t: "auth"; code: string; pubkey: string; sig: string }
  | { t: "presence"; codes: string[] }
  | { t: "signal"; to: string; kind: SignalKind; data?: unknown }
  | { t: "release" };

// Del servidor al cliente.
export type ServerMessage =
  | { t: "challenge"; nonce: string }
  | { t: "ready"; code: string }
  | { t: "presence"; online: string[] }
  | { t: "signal"; from: string; pubkey: string; kind: SignalKind; data?: unknown }
  | { t: "error"; code: ErrorCode; to?: string };

/** Lo que firma el cliente para demostrar que es dueño de su código. */
export function authPayload(code: string, nonce: string): string {
  return `reflex-auth|${code}|${nonce}`;
}

export function shardOf(code: string): string {
  return `shard-${Number(code) % SHARDS}`;
}

export function isCode(v: unknown): v is string {
  return typeof v === "string" && CODE_RE.test(v);
}

/** Comprueba la forma de un mensaje del cliente. `null` si no vale. */
export function parseClientMessage(raw: string): ClientMessage | null {
  let m: unknown;
  try {
    m = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof m !== "object" || m === null) return null;
  const o = m as Record<string, unknown>;
  switch (o.t) {
    case "auth":
      if (isCode(o.code) && typeof o.pubkey === "string" && typeof o.sig === "string") {
        return { t: "auth", code: o.code, pubkey: o.pubkey, sig: o.sig };
      }
      return null;
    case "presence":
      if (Array.isArray(o.codes) && o.codes.length <= 50 && o.codes.every(isCode)) {
        return { t: "presence", codes: [...new Set(o.codes as string[])] };
      }
      return null;
    case "signal":
      if (isCode(o.to) && (SIGNAL_KINDS as readonly unknown[]).includes(o.kind)) {
        return { t: "signal", to: o.to, kind: o.kind as SignalKind, data: o.data };
      }
      return null;
    case "release":
      return { t: "release" };
    default:
      return null;
  }
}
