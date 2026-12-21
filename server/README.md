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
- Una sola conexión autenticada por código (la nueva sustituye a la vieja). Las que
  aún no han contestado al reto no reciben nada y caducan a los 60 s; como mucho 4 a
  la vez por código (una nueva tira la más vieja, así nadie puede dejar fuera al
  dueño) y 2 por IP.

## Para quien se encarga del servidor

El código del Worker está hecho y probado (`npx vitest run`). Lo que queda es
ponerlo en marcha en Cloudflare y dejarnos lo necesario para que la app lo use.

### Qué hay que hacer

1. Cuenta de Cloudflare (vale el plan gratuito: Workers y Durable Objects con SQLite
   entran en él).
2. Desplegar:

   ```powershell
   cd server
   npm ci
   npx wrangler login
   npx wrangler deploy
   ```

3. Comprobar que responde: abrir `https://reflex-desk.<subdominio>.workers.dev/` en el
   navegador tiene que mostrar «Reflex Desk: servidor de presencia y señalización.»
4. Probarlo con la app real (rama `reflex-desk`), apuntándola a tu servidor:

   ```powershell
   $env:REFLEX_DESK_SERVER = "wss://reflex-desk.<subdominio>.workers.dev"
   cargo run --bin ReflexDesk
   ```

   En `%LOCALAPPDATA%\Reflex Desk\logs\reflexdesk.log` debe salir «Conectado al
   servidor de Reflex Desk». Para tener dos PC en uno (solo en depuración), abre otro
   con `$env:REFLEX_DESK_PERFIL = "b"`: usa otra carpeta de datos y otro código.

### Qué nos tienes que dejar

- **La dirección del servidor** (`wss://reflex-desk.<subdominio>.workers.dev`, o el
  dominio propio si le pones uno). Va como constante en `src/desk/config.rs`
  (`DEFAULT_SERVER`); puedes cambiarla tú mismo en un commit.
- **Acceso a los registros** cuando haga falta mirar un fallo: o bien añadir a anxo0
  como miembro de la cuenta de Cloudflare, o bien pasar la salida de
  `npx wrangler tail` cuando lo pidamos.
- **Opcional, despliegue automático desde GitHub**: un token de API de Cloudflare con
  el permiso «Workers Scripts: Edit» y el ID de la cuenta, guardados como secretos del
  repositorio (`CLOUDFLARE_API_TOKEN` y `CLOUDFLARE_ACCOUNT_ID`). Con eso se añade un
  paso al CI que despliega al publicar en `main`. Nunca en el código ni en un commit.

### Reglas para tocar el servidor

- **El protocolo tiene dos copias**: `server/src/protocol.ts` y `src/desk/protocol.rs`.
  Si cambias un mensaje, cambia las dos y sus pruebas (`npx vitest run` y
  `cargo test --bin ReflexDesk`).
- **No cambies el nombre de la clase `Shard` ni borres la migración `v1`** de
  `wrangler.jsonc`: Cloudflare perdería los códigos registrados. Para cambios de
  esquema, una migración nueva (`v2`) y `CREATE TABLE IF NOT EXISTS` / `ALTER TABLE`
  en el constructor.
- **Nada de temporizadores** (`setTimeout`, `setInterval`, alarmas) en el Durable
  Object: rompen la hibernación y se empieza a pagar duración.
- El servidor **nunca** debe ver la imagen, el teclado ni el portapapeles: solo
  presenta a los dos PC. Si algo nuevo necesita pasar datos de la sesión, va por
  WebRTC, no por aquí.
- Cada despliegue corta todas las conexiones; la app reconecta sola en 1 a 60 s.
  Mejor desplegar a horas tranquilas.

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
