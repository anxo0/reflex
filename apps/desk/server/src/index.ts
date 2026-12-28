// Worker de Reflex Desk: recibe las conexiones y las pasa al shard de su código.

import { isCode, shardOf } from "./protocol";
import type { Env } from "./shard";

export { Shard } from "./shard";

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname === "/ws") {
      const code = url.searchParams.get("code");
      if (!isCode(code)) return new Response("Código no válido", { status: 400 });
      if (request.headers.get("Upgrade") !== "websocket") {
        return new Response("Se esperaba un WebSocket", { status: 426 });
      }
      return env.SHARD.getByName(shardOf(code)).fetch(request);
    }
    if (url.pathname === "/") {
      return new Response("Reflex Desk: servidor de presencia y señalización.\n", {
        headers: { "Content-Type": "text/plain; charset=utf-8" },
      });
    }
    return new Response("No encontrado", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
