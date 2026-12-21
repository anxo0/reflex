// Durable Object que atiende a los códigos de un shard (código módulo SHARDS).
//
// Cada Reflex Desk abierto mantiene un WebSocket con el shard de su código. Los
// sockets se aceptan en modo hibernación (`acceptWebSocket`) y el latido «ping» lo
// contesta Cloudflare sin despertar el objeto: así, mientras nadie llama, no se paga
// duración y caben muchos usuarios en el plan gratuito. Por eso aquí no hay
// temporizadores ni estado en memoria que importe: todo va en el adjunto de cada
// socket o en SQLite, porque el objeto puede dormirse y despertarse en cualquier
// momento (y entonces se vuelve a ejecutar el constructor).

import { DurableObject } from "cloudflare:workers";

import { CHALLENGE_TTL_MS, newNonce, verifyAuth } from "./auth";
import {
  type ClientMessage,
  type ErrorCode,
  MAX_MESSAGE_BYTES,
  type ServerMessage,
  type SignalKind,
  parseClientMessage,
  shardOf,
} from "./protocol";

export interface Env {
  SHARD: DurableObjectNamespace<Shard>;
}

/** Lo que recuerda cada socket aunque el objeto hiberne (máximo 16 KB). */
interface Attachment {
  code: string;
  ip: string;
  authed: boolean;
  nonce: string;
  nonceExp: number;
  pubkey?: string;
}

/** Sockets sin autenticar a la vez por código. Si llega otro, se tira el más viejo:
 *  así quien sepa un código no puede ocuparlo y dejar fuera a su dueño. */
export const MAX_PENDING_PER_CODE = 4;
/** Sockets sin autenticar a la vez por código desde una misma IP. */
export const MAX_PENDING_PER_IP = 2;
/** Ofertas que puede hacer un código. */
export const OFFERS_PER_MINUTE = 5;
export const OFFERS_PER_DAY = 60;
/** Códigos distintos cuyo estado puede consultar un código al día. */
export const PRESENCE_CODES_PER_DAY = 100;
/** Códigos nuevos que se pueden registrar desde una IP por hora. */
export const REGISTRATIONS_PER_IP_HOUR = 5;
/** Rechazos seguidos de un mismo llamante antes de bloquearlo, y cuánto. */
export const REJECTS_BEFORE_BLOCK = 3;
export const BLOCK_STEPS_MS = [60_000, 5 * 60_000, 30 * 60_000];

/** Nombre del objeto que lleva los contadores por IP. */
const LIMITS = "limits";

/** Códigos de cierre propios (4000-4999 son para la aplicación). */
const CLOSE_AUTH = 4001;
const CLOSE_REPLACED = 4002;
const CLOSE_RATE = 4003;

type DeliverResult = "ok" | "offline" | "blocked";

export class Shard extends DurableObject<Env> {
  private sql: SqlStorage;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    // Contesta el latido sin despertar el objeto ni contar como petición.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS codes (code TEXT PRIMARY KEY, pubkey TEXT NOT NULL, created INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS quota (
        code TEXT PRIMARY KEY,
        minute_start INTEGER NOT NULL DEFAULT 0, minute_count INTEGER NOT NULL DEFAULT 0,
        day INTEGER NOT NULL DEFAULT 0, day_count INTEGER NOT NULL DEFAULT 0,
        presence_day INTEGER NOT NULL DEFAULT 0, presence_seen TEXT NOT NULL DEFAULT '[]'
      );
      CREATE TABLE IF NOT EXISTS pairs (
        target TEXT NOT NULL, caller TEXT NOT NULL,
        rejects INTEGER NOT NULL DEFAULT 0, blocked_until INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (target, caller)
      );
      CREATE TABLE IF NOT EXISTS ips (ip TEXT PRIMARY KEY, hour INTEGER NOT NULL, count INTEGER NOT NULL);
    `);
  }

  // --- Conexión -------------------------------------------------------------

  /** Le llega desde el Worker con el código ya comprobado en `?code=`. */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") !== "websocket") {
      return new Response("Se esperaba un WebSocket", { status: 426 });
    }
    const code = new URL(request.url).searchParams.get("code") ?? "";
    const ip = request.headers.get("CF-Connecting-IP") ?? "";

    // Los sockets autenticados no cuentan aquí: solo hay uno por código y el nuevo,
    // si se autentica, lo sustituye. Los que aún no se han autenticado sí: se tiran
    // los caducados, una misma IP no puede tener más de MAX_PENDING_PER_IP, y si ya
    // hay MAX_PENDING_PER_CODE se tira el más viejo para hacer sitio al nuevo.
    const now = Date.now();
    const pending: { ws: WebSocket; att: Attachment }[] = [];
    for (const ws of this.ctx.getWebSockets(code)) {
      const a = this.attachment(ws);
      if (!a || a.authed) continue;
      if (a.nonceExp < now) ws.close(CLOSE_AUTH, "expired");
      else pending.push({ ws, att: a });
    }
    if (pending.filter((p) => p.att.ip === ip).length >= MAX_PENDING_PER_IP) {
      return new Response("Demasiadas conexiones con este código", { status: 429 });
    }
    pending.sort((x, y) => x.att.nonceExp - y.att.nonceExp);
    while (pending.length >= MAX_PENDING_PER_CODE) {
      pending.shift()!.ws.close(CLOSE_AUTH, "displaced");
    }

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair) as [WebSocket, WebSocket];
    this.ctx.acceptWebSocket(server, [code]);
    const att: Attachment = { code, ip, authed: false, nonce: newNonce(), nonceExp: now + CHALLENGE_TTL_MS };
    server.serializeAttachment(att);
    this.send(server, { t: "challenge", nonce: att.nonce });
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(ws: WebSocket, raw: string | ArrayBuffer): Promise<void> {
    const size = typeof raw === "string" ? raw.length : raw.byteLength;
    if (size > MAX_MESSAGE_BYTES) return this.error(ws, "too_big");
    if (typeof raw !== "string") return this.error(ws, "bad_msg");
    const att = this.attachment(ws);
    if (!att) return ws.close(CLOSE_AUTH, "no state");
    const msg = parseClientMessage(raw);
    if (!msg) return this.error(ws, "bad_msg");

    if (!att.authed) {
      if (msg.t !== "auth") return this.error(ws, "not_authed");
      return this.onAuth(ws, att, msg);
    }
    switch (msg.t) {
      case "auth":
        return this.error(ws, "bad_msg");
      case "presence":
        return this.onPresence(ws, att, msg.codes);
      case "signal":
        return this.onSignal(ws, att, msg.to, msg.kind, msg.data);
      case "release":
        this.sql.exec("DELETE FROM codes WHERE code = ? AND pubkey = ?", att.code, att.pubkey ?? "");
        ws.close(1000, "released");
        return;
    }
  }

  async webSocketClose(ws: WebSocket, code: number, reason: string): Promise<void> {
    // 1005, 1006 y 1015 no se pueden enviar: se cierra con el normal.
    const reserved = code === 1004 || code === 1005 || code === 1006 || code === 1015;
    try {
      ws.close(reserved ? 1000 : code, reason);
    } catch {
      // ya estaba cerrado
    }
  }

  // --- Autenticación --------------------------------------------------------

  private async onAuth(ws: WebSocket, att: Attachment, msg: Extract<ClientMessage, { t: "auth" }>): Promise<void> {
    if (msg.code !== att.code) return this.fail(ws, "bad_msg");
    if (Date.now() > att.nonceExp) return this.fail(ws, "expired");
    if (!(await verifyAuth(att.code, att.nonce, msg.pubkey, msg.sig))) return this.fail(ws, "bad_sig");

    const row = this.sql.exec<{ pubkey: string }>("SELECT pubkey FROM codes WHERE code = ?", att.code).toArray()[0];
    if (row && row.pubkey !== msg.pubkey) return this.fail(ws, "code_taken");
    if (!row) {
      // Código nuevo: lo registra la primera clave que llega, con un límite por IP.
      const allowed = await this.env.SHARD.getByName(LIMITS).allowRegistration(att.ip);
      if (!allowed) {
        this.error(ws, "rate_limited");
        return ws.close(CLOSE_RATE, "rate_limited");
      }
      this.sql.exec("INSERT INTO codes (code, pubkey, created) VALUES (?, ?, ?)", att.code, msg.pubkey, Date.now());
    }

    // Solo una conexión autenticada por código: la nueva sustituye a la vieja.
    for (const other of this.ctx.getWebSockets(att.code)) {
      if (other === ws) continue;
      const o = this.attachment(other);
      if (o?.authed) {
        this.error(other, "replaced");
        other.close(CLOSE_REPLACED, "replaced");
      }
    }
    const authed: Attachment = { ...att, authed: true, pubkey: msg.pubkey, nonce: "", nonceExp: 0 };
    ws.serializeAttachment(authed);
    this.send(ws, { t: "ready", code: att.code });
  }

  // --- Presencia ------------------------------------------------------------

  private async onPresence(ws: WebSocket, att: Attachment, codes: string[]): Promise<void> {
    // Cupo de códigos distintos al día, para que no se pueda barrer qué PC están
    // encendidos. Solo se escribe cuando aparece un código que no se había mirado.
    const day = dayNumber();
    const q = this.quota(att.code);
    const seen = new Set<string>(q.presence_day === day ? (JSON.parse(q.presence_seen) as string[]) : []);
    const before = seen.size;
    for (const c of codes) seen.add(c);
    if (seen.size > PRESENCE_CODES_PER_DAY) return this.error(ws, "rate_limited");
    if (seen.size !== before || q.presence_day !== day) {
      this.sql.exec(
        "UPDATE quota SET presence_day = ?, presence_seen = ? WHERE code = ?",
        day,
        JSON.stringify([...seen]),
        att.code,
      );
    }

    // Una sola llamada por shard con todos sus códigos.
    const byShard = new Map<string, string[]>();
    for (const c of codes) {
      const s = shardOf(c);
      byShard.set(s, [...(byShard.get(s) ?? []), c]);
    }
    const results = await Promise.all(
      [...byShard].map(([name, list]) => (this.isMe(name) ? this.countOnline(list) : this.env.SHARD.getByName(name).countOnline(list))),
    );
    this.send(ws, { t: "presence", online: results.flat() });
  }

  /** De la lista, los códigos que tienen una conexión autenticada aquí. */
  countOnline(codes: string[]): string[] {
    return codes.filter((c) => this.authedSockets(c).length > 0);
  }

  // --- Señalización ---------------------------------------------------------

  private async onSignal(ws: WebSocket, att: Attachment, to: string, kind: SignalKind, data: unknown): Promise<void> {
    if (to === att.code) return this.error(ws, "bad_msg", to);
    if (kind === "offer" && !this.takeOffer(att.code)) return this.error(ws, "rate_limited", to);
    // Quien rechaza está en este shard: aquí se lleva la cuenta de sus rechazos.
    if (kind === "reject") this.recordReject(att.code, to);
    if (kind === "accept") this.sql.exec("DELETE FROM pairs WHERE target = ? AND caller = ?", att.code, to);

    const msg: ServerMessage = { t: "signal", from: att.code, pubkey: att.pubkey ?? "", kind, data };
    const name = shardOf(to);
    const result = this.isMe(name) ? this.deliver(to, msg) : await this.env.SHARD.getByName(name).deliver(to, msg);
    if (result !== "ok") this.error(ws, result, to);
  }

  /** Entrega un mensaje a las conexiones autenticadas de `to`. */
  deliver(to: string, msg: ServerMessage): DeliverResult {
    if (msg.t === "signal" && msg.kind === "offer") {
      const p = this.sql
        .exec<{ blocked_until: number }>("SELECT blocked_until FROM pairs WHERE target = ? AND caller = ?", to, msg.from)
        .toArray()[0];
      if (p && p.blocked_until > Date.now()) return "blocked";
    }
    const sockets = this.authedSockets(to);
    if (sockets.length === 0) return "offline";
    for (const s of sockets) this.send(s, msg);
    return "ok";
  }

  private recordReject(target: string, caller: string): void {
    const p = this.sql
      .exec<{ rejects: number }>("SELECT rejects FROM pairs WHERE target = ? AND caller = ?", target, caller)
      .toArray()[0];
    const rejects = (p?.rejects ?? 0) + 1;
    const step = rejects - REJECTS_BEFORE_BLOCK;
    const blockedUntil = step < 0 ? 0 : Date.now() + BLOCK_STEPS_MS[Math.min(step, BLOCK_STEPS_MS.length - 1)]!;
    this.sql.exec(
      `INSERT INTO pairs (target, caller, rejects, blocked_until) VALUES (?, ?, ?, ?)
       ON CONFLICT (target, caller) DO UPDATE SET rejects = excluded.rejects, blocked_until = excluded.blocked_until`,
      target,
      caller,
      rejects,
      blockedUntil,
    );
  }

  /** Cuenta una oferta del código. `false` si ya ha hecho demasiadas. */
  private takeOffer(code: string): boolean {
    const now = Date.now();
    const minute = Math.floor(now / 60_000);
    const day = dayNumber();
    const q = this.quota(code);
    const minuteCount = q.minute_start === minute ? q.minute_count : 0;
    const dayCount = q.day === day ? q.day_count : 0;
    if (minuteCount >= OFFERS_PER_MINUTE || dayCount >= OFFERS_PER_DAY) return false;
    this.sql.exec(
      "UPDATE quota SET minute_start = ?, minute_count = ?, day = ?, day_count = ? WHERE code = ?",
      minute,
      minuteCount + 1,
      day,
      dayCount + 1,
      code,
    );
    return true;
  }

  // --- Límite por IP (solo en el objeto «limits») ----------------------------

  /** Cuenta un registro de código nuevo desde `ip`. `false` si ya van demasiados. */
  allowRegistration(ip: string): boolean {
    const hour = Math.floor(Date.now() / 3_600_000);
    const row = this.sql.exec<{ hour: number; count: number }>("SELECT hour, count FROM ips WHERE ip = ?", ip).toArray()[0];
    const count = row && row.hour === hour ? row.count : 0;
    if (count >= REGISTRATIONS_PER_IP_HOUR) return false;
    this.sql.exec(
      `INSERT INTO ips (ip, hour, count) VALUES (?, ?, ?)
       ON CONFLICT (ip) DO UPDATE SET hour = excluded.hour, count = excluded.count`,
      ip,
      hour,
      count + 1,
    );
    // Las IP de horas pasadas ya no sirven.
    this.sql.exec("DELETE FROM ips WHERE hour < ?", hour - 1);
    return true;
  }

  // --- Utilidades -----------------------------------------------------------

  private quota(code: string) {
    this.sql.exec("INSERT OR IGNORE INTO quota (code) VALUES (?)", code);
    return this.sql
      .exec<{
        minute_start: number;
        minute_count: number;
        day: number;
        day_count: number;
        presence_day: number;
        presence_seen: string;
      }>("SELECT * FROM quota WHERE code = ?", code)
      .one();
  }

  private isMe(name: string): boolean {
    return this.env.SHARD.idFromName(name).equals(this.ctx.id);
  }

  private authedSockets(code: string): WebSocket[] {
    return this.ctx.getWebSockets(code).filter((ws) => this.attachment(ws)?.authed);
  }

  private attachment(ws: WebSocket): Attachment | null {
    return (ws.deserializeAttachment() as Attachment | null) ?? null;
  }

  private send(ws: WebSocket, msg: ServerMessage): void {
    try {
      ws.send(JSON.stringify(msg));
    } catch {
      // el socket se cerró mientras tanto
    }
  }

  private error(ws: WebSocket, code: ErrorCode, to?: string): void {
    this.send(ws, to ? { t: "error", code, to } : { t: "error", code });
  }

  /** Error de autenticación: se avisa y se cierra. */
  private fail(ws: WebSocket, code: ErrorCode): void {
    this.error(ws, code);
    ws.close(CLOSE_AUTH, code);
  }
}

function dayNumber(): number {
  return Math.floor(Date.now() / 86_400_000);
}
