// Reto y firma Ed25519. Cada Reflex Desk tiene una clave ed25519 propia creada la
// primera vez que se abre; el primer equipo que registra un código se queda con él
// (se confía en el primero) y después solo esa clave puede usarlo.

import { authPayload } from "./protocol";

/** Cuánto vale un reto antes de caducar. */
export const CHALLENGE_TTL_MS = 60_000;

export function newNonce(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return toBase64(bytes);
}

export function toBase64(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s);
}

/** `null` si no es base64 válido. */
export function fromBase64(s: string): Uint8Array | null {
  try {
    const bin = atob(s);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

/** Comprueba que `sig` es la firma de `reflex-auth|code|nonce` con la clave `pubkey`. */
export async function verifyAuth(code: string, nonce: string, pubkey: string, sig: string): Promise<boolean> {
  const pub = fromBase64(pubkey);
  const signature = fromBase64(sig);
  if (!pub || pub.length !== 32 || !signature || signature.length !== 64) return false;
  try {
    const key = await crypto.subtle.importKey("raw", pub, { name: "Ed25519" }, false, ["verify"]);
    return await crypto.subtle.verify("Ed25519", key, signature, new TextEncoder().encode(authPayload(code, nonce)));
  } catch {
    return false;
  }
}
