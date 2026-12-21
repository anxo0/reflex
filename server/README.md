# Servidor de Reflex Desk

Presenta a los dos PC y nada más: autentica los códigos, dice quién tiene Reflex Desk
abierto y reenvía la señalización de WebRTC (oferta y respuesta). La imagen, el ratón,
el teclado y el portapapeles van directos y cifrados entre los dos PC: este servidor
no los ve nunca.

Funciona en Cloudflare Workers con Durable Objects y cabe en el plan gratuito:

- Los códigos se reparten entre 16 Durable Objects («shards», código módulo 16).
- Cada Reflex Desk abierto mantiene un WebSocket en modo hibernación con su shard. El
  latido («ping» cada 45 s) lo contesta Cloudflare sin despertar el objeto, así que
  mientras nadie llama no se paga duración.
- El estado de «Tus equipos» se consulta al abrir la ventana y cada 2 minutos, con una
  sola llamada por shard.

## Protocolo

JSON por WebSocket en `wss://<servidor>/ws?code=<9 cifras>`. Los tipos están en
[`src/protocol.ts`](src/protocol.ts) y en `src/desk/protocol.rs` de la app.

1. El servidor manda `{"t":"challenge","nonce":"..."}` (caduca a los 60 s).
2. La app firma `reflex-auth|<código>|<nonce>` con su clave ed25519 y contesta
   `{"t":"auth","code":"...","pubkey":"<base64>","sig":"<base64>"}`.
3. Si el código no existía, se queda registrado para esa clave (se confía en el
   primero); si es de otra clave, `code_taken`. Respuesta: `{"t":"ready","code":"..."}`.
4. Ya autenticada, la app puede pedir presencia (`presence`), mandar señalización a
   otro código (`signal`, con `offer`, `accept`, `reject`, `cancel`, `busy` o `bye`) o
   soltar su código (`release`, para «Código nuevo»). El servidor añade a cada `signal`
   el código y la clave pública de quien lo manda, ya comprobados.

## Límites contra abusos

- Ofertas: 5 por minuto y 60 al día por código.
- Tras 3 rechazos seguidos de un mismo llamante, este queda bloqueado para ese destino
  1 minuto, luego 5 y luego 30.
- Presencia: 100 códigos distintos al día por código.
- Códigos nuevos: 5 por IP y hora.
- Como mucho 4 conexiones por código; una sola autenticada (la nueva sustituye a la
  vieja). Las que no contestan al reto no reciben nada.

## Desarrollo

```powershell
cd server
npm ci
npx vitest run      # pruebas dentro de workerd
npx tsc --noEmit    # tipos
npx wrangler dev    # servidor local en http://localhost:8787
```

## Despliegue

Se despliega a mano en la cuenta de Cloudflare del proyecto:

```powershell
cd server
npx wrangler login
npx wrangler deploy
```

La dirección queda en `https://reflex-desk.<subdominio>.workers.dev`. La app la lleva
como constante y se puede cambiar al compilar con la variable `REFLEX_DESK_SERVER`.

Registros en directo: `npx wrangler tail`.
