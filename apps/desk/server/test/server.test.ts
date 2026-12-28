import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";

import { toBase64 } from "../src/auth";
import { MAX_PENDING_PER_CODE, MAX_PENDING_PER_IP, OFFERS_PER_MINUTE, REGISTRATIONS_PER_IP_HOUR, REJECTS_BEFORE_BLOCK } from "../src/shard";
import { type ServerMessage, authPayload } from "../src/protocol";

/** Un Reflex Desk de mentira: su clave, su socket y los mensajes que le llegan. */
class FakeDesk {
  private queue: ServerMessage[] = [];
  private waiters: ((m: ServerMessage) => void)[] = [];
  closed: { code: number; reason: string } | null = null;

  private constructor(
    public code: string,
    public ws: WebSocket,
    private keys: CryptoKeyPair,
    public pubkey: string,
  ) {
    ws.addEventListener("message", (e) => {
      const m = JSON.parse(e.data as string) as ServerMessage;
      const w = this.waiters.shift();
      if (w) w(m);
      else this.queue.push(m);
    });
    ws.addEventListener("close", (e) => {
      this.closed = { code: e.code, reason: e.reason };
    });
  }

  static async open(code: string, opts: { keys?: CryptoKeyPair; ip?: string } = {}): Promise<FakeDesk> {
    const keys = opts.keys ?? ((await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"])) as CryptoKeyPair);
    const raw = new Uint8Array((await crypto.subtle.exportKey("raw", keys.publicKey)) as ArrayBuffer);
    const res = await SELF.fetch(`https://desk.test/ws?code=${code}`, {
      headers: { Upgrade: "websocket", "CF-Connecting-IP": opts.ip ?? ip() },
    });
    expect(res.status).toBe(101);
    const ws = res.webSocket!;
    ws.accept();
    return new FakeDesk(code, ws, keys, toBase64(raw));
  }

  /** Abre y se autentica; devuelve el desk listo. */
  static async ready(code: string, opts: { keys?: CryptoKeyPair; ip?: string } = {}): Promise<FakeDesk> {
    const d = await FakeDesk.open(code, opts);
    await d.auth();
    expect(await d.next()).toEqual({ t: "ready", code });
    return d;
  }

  async auth(nonceOverride?: string): Promise<void> {
    const ch = await this.next();
    if (ch.t !== "challenge") throw new Error(`se esperaba el reto y llegó ${JSON.stringify(ch)}`);
    const payload = new TextEncoder().encode(authPayload(this.code, nonceOverride ?? ch.nonce));
    const sig = new Uint8Array(await crypto.subtle.sign("Ed25519", this.keys.privateKey, payload));
    this.send({ t: "auth", code: this.code, pubkey: this.pubkey, sig: toBase64(sig) });
  }

  send(m: unknown): void {
    this.ws.send(JSON.stringify(m));
  }

  next(timeoutMs = 2000): Promise<ServerMessage> {
    const m = this.queue.shift();
    if (m) return Promise.resolve(m);
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`${this.code}: no llegó ningún mensaje`)), timeoutMs);
      this.waiters.push((msg) => {
        clearTimeout(t);
        resolve(msg);
      });
    });
  }

  async waitClosed(): Promise<{ code: number; reason: string }> {
    for (let i = 0; i < 100 && !this.closed; i++) await new Promise((r) => setTimeout(r, 10));
    if (!this.closed) throw new Error("no se cerró");
    return this.closed;
  }
}

let ipCount = 0;
/** Una IP distinta para cada conexión, para no tocar el límite de registros por IP. */
function ip(): string {
  ipCount++;
  return `10.${(ipCount >> 16) & 255}.${(ipCount >> 8) & 255}.${ipCount & 255}`;
}

let next = 100_000_000;
/** Códigos distintos en cada prueba (y en shards distintos casi siempre). */
function code(): string {
  next += 7;
  return String(next);
}

describe("conexión", () => {
  it("rechaza códigos mal formados", async () => {
    for (const bad of ["123", "012345678", "abcdefghi", "1234567890"]) {
      const res = await SELF.fetch(`https://desk.test/ws?code=${bad}`, { headers: { Upgrade: "websocket" } });
      expect(res.status).toBe(400);
    }
  });

  it("se autentica con una firma válida", async () => {
    const d = await FakeDesk.ready(code());
    d.ws.close();
  });

  it("rechaza una firma de otro reto", async () => {
    const d = await FakeDesk.open(code());
    await d.auth("otro-reto");
    expect(await d.next()).toEqual({ t: "error", code: "bad_sig" });
    expect((await d.waitClosed()).code).toBe(4001);
  });

  it("no deja hacer nada sin autenticarse", async () => {
    const d = await FakeDesk.open(code());
    await d.next(); // reto
    d.send({ t: "presence", codes: ["123456789"] });
    expect(await d.next()).toEqual({ t: "error", code: "not_authed" });
    d.ws.close();
  });

  it("el código es de la primera clave que lo registra", async () => {
    const c = code();
    const first = await FakeDesk.ready(c);
    first.ws.close();
    const other = await FakeDesk.open(c);
    await other.auth();
    expect(await other.next()).toEqual({ t: "error", code: "code_taken" });
  });

  it("la misma clave puede volver y sustituye a la conexión vieja", async () => {
    const c = code();
    const keys = (await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"])) as CryptoKeyPair;
    const a = await FakeDesk.ready(c, { keys });
    const b = await FakeDesk.ready(c, { keys });
    expect(await a.next()).toEqual({ t: "error", code: "replaced" });
    expect((await a.waitClosed()).code).toBe(4002);
    b.ws.close();
  });

  it("al liberar el código otra clave puede quedárselo", async () => {
    const c = code();
    const a = await FakeDesk.ready(c);
    a.send({ t: "release" });
    await a.waitClosed();
    const b = await FakeDesk.ready(c);
    b.ws.close();
  });

  it("limita los códigos nuevos por IP", async () => {
    const ip = "198.51.100.7";
    for (let i = 0; i < REGISTRATIONS_PER_IP_HOUR; i++) (await FakeDesk.ready(code(), { ip })).ws.close();
    const d = await FakeDesk.open(code(), { ip });
    await d.auth();
    expect(await d.next()).toEqual({ t: "error", code: "rate_limited" });
  });
});

describe("presencia y llamadas", () => {
  it("dice quién está encendido", async () => {
    const a = await FakeDesk.ready(code());
    const b = await FakeDesk.ready(code());
    const off = code();
    a.send({ t: "presence", codes: [b.code, off] });
    expect(await a.next()).toEqual({ t: "presence", online: [b.code] });
    a.ws.close();
    b.ws.close();
  });

  it("reenvía la oferta y la respuesta con el código y la clave de quien la manda", async () => {
    const helper = await FakeDesk.ready(code());
    const helped = await FakeDesk.ready(code());
    helper.send({ t: "signal", to: helped.code, kind: "offer", data: { sdp: "v=0", name: "Alejandro" } });
    expect(await helped.next()).toEqual({
      t: "signal",
      from: helper.code,
      pubkey: helper.pubkey,
      kind: "offer",
      data: { sdp: "v=0", name: "Alejandro" },
    });
    helped.send({ t: "signal", to: helper.code, kind: "accept", data: { sdp: "v=0 respuesta" } });
    expect(await helper.next()).toMatchObject({ t: "signal", from: helped.code, kind: "accept" });
    helper.ws.close();
    helped.ws.close();
  });

  it("avisa si el destino no está abierto", async () => {
    const a = await FakeDesk.ready(code());
    const off = code();
    a.send({ t: "signal", to: off, kind: "offer", data: {} });
    expect(await a.next()).toEqual({ t: "error", code: "offline", to: off });
    a.ws.close();
  });

  it("limita las ofertas por minuto", async () => {
    const a = await FakeDesk.ready(code());
    const b = await FakeDesk.ready(code());
    for (let i = 0; i < OFFERS_PER_MINUTE; i++) {
      a.send({ t: "signal", to: b.code, kind: "offer", data: {} });
      await b.next();
    }
    a.send({ t: "signal", to: b.code, kind: "offer", data: {} });
    expect(await a.next()).toEqual({ t: "error", code: "rate_limited", to: b.code });
    a.ws.close();
    b.ws.close();
  });

  it("tras varios rechazos seguidos, quien llama queda bloqueado un rato", async () => {
    const caller = await FakeDesk.ready(code());
    const target = await FakeDesk.ready(code());
    for (let i = 0; i < REJECTS_BEFORE_BLOCK; i++) {
      caller.send({ t: "signal", to: target.code, kind: "offer", data: {} });
      await target.next();
      target.send({ t: "signal", to: caller.code, kind: "reject" });
      await caller.next();
    }
    caller.send({ t: "signal", to: target.code, kind: "offer", data: {} });
    expect(await caller.next()).toEqual({ t: "error", code: "blocked", to: target.code });
    caller.ws.close();
    target.ws.close();
  });

  it("una conexión sin autenticar no recibe las ofertas de ese código", async () => {
    const c = code();
    const owner = await FakeDesk.ready(c);
    const intruder = await FakeDesk.open(c);
    await intruder.next(); // reto, sin contestar
    const caller = await FakeDesk.ready(code());
    caller.send({ t: "signal", to: c, kind: "offer", data: {} });
    expect(await owner.next()).toMatchObject({ t: "signal", kind: "offer" });
    await expect(intruder.next(300)).rejects.toThrow();
    owner.ws.close();
    intruder.ws.close();
    caller.ws.close();
  });

  it("quien sepa un código no puede ocuparlo con conexiones sin autenticar", async () => {
    const c = code();
    const keys = (await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"])) as CryptoKeyPair;
    await (await FakeDesk.ready(c, { keys })).ws.close();
    // Varias IP abren conexiones sin contestar al reto, más de las que caben.
    const intruders: FakeDesk[] = [];
    for (let i = 0; i < MAX_PENDING_PER_CODE + 2; i++) intruders.push(await FakeDesk.open(c));
    // El dueño puede seguir entrando.
    const owner = await FakeDesk.ready(c, { keys });
    // Las más viejas se han tirado para hacer sitio.
    expect((await intruders[0]!.waitClosed()).reason).toBe("displaced");
    owner.ws.close();
    for (const d of intruders) d.ws.close();
  });

  it("una misma IP no puede abrir muchas conexiones sin autenticar con un código", async () => {
    const c = code();
    const from = ip();
    const open: FakeDesk[] = [];
    for (let i = 0; i < MAX_PENDING_PER_IP; i++) open.push(await FakeDesk.open(c, { ip: from }));
    const res = await SELF.fetch(`https://desk.test/ws?code=${c}`, { headers: { Upgrade: "websocket", "CF-Connecting-IP": from } });
    expect(res.status).toBe(429);
    for (const d of open) d.ws.close();
  });

  it("rechaza mensajes que no entiende", async () => {
    const a = await FakeDesk.ready(code());
    a.send({ t: "signal", to: "nope", kind: "offer" });
    expect(await a.next()).toEqual({ t: "error", code: "bad_msg" });
    a.ws.send("esto no es json");
    expect(await a.next()).toEqual({ t: "error", code: "bad_msg" });
    a.ws.close();
  });
});
