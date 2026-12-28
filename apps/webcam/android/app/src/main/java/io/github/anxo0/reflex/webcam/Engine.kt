package io.github.anxo0.reflex.webcam

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.OrientationEventListener
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import kotlin.concurrent.thread

/** Un PC con Reflex Webcam abierto. */
data class Near(val id: String, val name: String, val heard: Long)

sealed interface Stage {
    data object Choose : Stage
    /** `lost`: estaba conectado y se ha cortado. */
    data class Connecting(val name: String, val since: Long, val lost: Boolean = false) : Stage
    data class Number(val name: String, val number: Int, val until: Long) : Stage
    data class Refused(val id: String, val name: String) : Stage
    data class Live(val name: String) : Stage
}

/** Lo que enseña el PC de la imagen: su zoom y el centro, de -1 a 1 sobre la imagen entera de la cámara. */
data class Aim(val zoom: Float = 0f, val x: Float = 0f, val y: Float = 0f)

/** Lo que cuenta el PC. */
data class Status(val covered: Boolean = false, val seen: Boolean = false, val by: String? = null, val front: Boolean = false, val zoom: Float = 1f, val since: Long = 0)

/**
 * La conexión con el PC. El móvil no llama nunca: contesta a los PC que preguntan en la red y espera a que el elegido se
 * conecte. Así en Windows no hay que tocar el cortafuegos.
 */
object Engine {
    private const val PORT = 27186
    private const val TAG = "ReflexWebcam"

    private object From { const val HELLO = 1; const val ANSWER = 2; const val OPEN = 3; const val SET = 4; const val STATUS = 5; const val BYE = 6 }
    private object To { const val HELLO = 1; const val CONFIG = 2; const val VIDEO = 3; const val BATTERY = 4; const val WISH = 5; const val TURN = 6; const val BYE = 7; const val TROUBLE = 8; const val PING = 9 }

    var stage by mutableStateOf<Stage>(Stage.Choose)
        private set
    var pcs by mutableStateOf(listOf<Near>())
        private set
    var status by mutableStateOf(Status())
        private set
    var aim by mutableStateOf(Aim())
        private set
    var eyes by mutableStateOf(listOf<Eye>())
        private set
    var webcam by mutableStateOf<Webcam?>(null)
        private set

    private lateinit var app: Context
    private lateinit var me: Identity
    private val main = Handler(Looper.getMainLooper())

    /** El PC elegido: el único al que se le dice que se conecte. */
    @Volatile private var target: String? = null
    @Volatile private var visible = false
    @Volatile private var watching = false
    @Volatile private var net: Net? = null
    @Volatile private var live: Session? = null
    /** La conexión que está esperando a que acepten en el PC. */
    @Volatile private var asking: Socket? = null
    private var begun = false
    /** El PC que se ha despedido. Si ha sido por cerrar allí el programa, al volver a abrirlo se conecta solo. */
    @Volatile private var back: String? = null
    @Volatile private var closed = false
    /** Cuándo se ha soltado el PC desde aquí: tarda un momento en enterarse y no debe volver a entrar. */
    @Volatile private var left = -10_000L

    private val phone: String
        get() = Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL

    /** La app está a la vista, con el permiso de la cámara dado. */
    fun show(ctx: Context) {
        app = ctx.applicationContext
        visible = true
        main.removeCallbacks(giveUp)
        if (!begun) {
            begun = true
            // Al abrir se busca solo el último que se usó.
            Store.pcs.firstOrNull()?.let { target = it.id; stage = Stage.Connecting(it.name, now()) }
        }
        if (net == null) net = Net().also { it.start() }
        view(watching)
    }

    fun hide() {
        visible = false
        live?.cam?.show(false)
        if (live == null) main.postDelayed(giveUp, if (target != null && stage is Stage.Connecting) 60_000 else 2_000)
    }

    /** Se enseña la imagen en el móvil, o no (pantalla atenuada). */
    fun view(on: Boolean) {
        watching = on
        live?.cam?.show(on && visible)
    }

    private val giveUp = Runnable {
        if (live == null && asking == null && !visible) {
            net?.close()
            net = null
            CameraService.stop(app)
        }
    }

    fun choose(id: String, name: String) {
        back = null
        target = id
        stage = Stage.Connecting(name, now())
    }

    /** «Cambiar de PC», «Cancelar» y «Elegir otro PC». */
    fun leave() {
        target = null
        back = null
        left = now()
        stage = Stage.Choose
        val s = live
        val waiting = asking
        thread { s?.end(); runCatching { waiting?.close() } }
    }

    /** Olvida un PC guardado. Si es el que está en uso, se corta. */
    fun forget(id: String) {
        Store.forget(id)
        if (id == target || live?.id == id) leave()
    }

    /** Se ha cerrado la app del todo. */
    fun quit() {
        leave()
        begun = false
        visible = false
        main.postDelayed(giveUp, 500)
    }

    fun cover(on: Boolean) { status = status.copy(covered = on); wish("covered", on) }
    fun zoom(to: Float) { status = status.copy(zoom = to); wish("zoom", to) }
    fun flip() { wish("front", !status.front) }

    private fun wish(what: String, value: Any) {
        val s = live ?: return
        thread { runCatching { s.channel.send(To.WISH, JSONObject().put(what, value).toString().toByteArray()) } }
    }

    private fun now() = SystemClock.elapsedRealtime()

    /** Escucha a los PC que preguntan y a los que se conectan. */
    private class Net {
        private val door = runCatching { ServerSocket(PORT + 1) }.getOrElse { ServerSocket(0) }
        private val ear = DatagramSocket(null).apply { reuseAddress = true; broadcast = true; bind(InetSocketAddress(PORT)) }
        private val lock = app.getSystemService(WifiManager::class.java).createMulticastLock("reflex-webcam").apply { setReferenceCounted(false) }

        fun start() {
            lock.acquire()
            thread(name = "buscar") { runCatching { listen() }.onFailure { Log.i(TAG, "Se deja de escuchar: $it") } }
            thread(name = "puerta") {
                runCatching {
                    while (true) {
                        val s = door.accept()
                        thread(name = "pc") { serve(s) }
                    }
                }
            }
        }

        fun close() {
            door.close()
            ear.close()
            runCatching { lock.release() }
            pcs = emptyList()
        }

        private fun listen() {
            if (!::me.isInitialized) me = Identity.load()
            val buf = ByteArray(512)
            ear.soTimeout = 1000
            while (true) {
                val p = DatagramPacket(buf, buf.size)
                val heard = try { ear.receive(p); true } catch (_: java.net.SocketTimeoutException) { false }
                if (heard) hear(String(buf, 0, p.length), p)
                val fresh = pcs.filter { now() - it.heard < 5000 }
                if (fresh.size != pcs.size) pcs = fresh
                if (back != null && fresh.none { it.id == back }) closed = true
            }
        }

        private fun hear(text: String, p: DatagramPacket) {
            val l = text.split("\n", limit = 3)
            if (l.size < 3 || l[0] != "RWC?1" || l[1].length != 16) return
            val id = l[1]
            val name = tidy(l[2])
            if (pcs.none { it.id == id && it.name == name && now() - it.heard < 2000 }) {
                pcs = pcs.filter { it.id != id } + Near(id, name, now())
                pcs = pcs.sortedBy { it.name }
            }
            if (id == back && closed && stage == Stage.Choose) choose(id, name)
            val answer = "RWC!1\n${me.id}\n${door.localPort}\n${target ?: "-"}\n$phone".toByteArray()
            runCatching { ear.send(DatagramPacket(answer, answer.size, p.socketAddress)) }
        }
    }

    private fun tidy(name: String) = name.filter { !it.isISOControl() }.trim().take(40).ifEmpty { "PC" }

    private fun serve(s: Socket) {
        try {
            s.tcpNoDelay = true
            s.soTimeout = 5000
            s.sendBufferSize = 256 * 1024 // poco: si el wifi va mal, mejor que no se acumule retraso
            if (!::me.isInitialized) me = Identity.load()
            val c = Channel.greet(s, me)
            val id = idOf(c.key)
            val saved = Store.pcs.any { it.id == id && it.key == c.key.hex() }
            val other = live?.let { it.id != id } ?: false
            if (other || (id != target && (!saved || now() - left < 5000))) return s.close()
            if (eyes.isEmpty()) eyes = Webcam.eyes(app)
            c.send(To.HELLO, hello(saved))
            val pc = JSONObject(String(c.expect(From.HELLO)))
            val name = tidy(pc.optString("name"))
            if (!saved || !pc.optBoolean("known")) {
                // Si el PC cree que nos conoce y no es así, cuelga y vuelve a llamar para preguntar.
                if (pc.optBoolean("known") || id != target) return s.close()
                if (!accepted(s, c, name)) {
                    if (target == id) { target = null; stage = Stage.Refused(id, name) }
                    return s.close()
                }
            } else if (c.expect(From.ANSWER).firstOrNull()?.toInt() != 1) {
                return s.close()
            }
            Store.remember(Pc(id, name, c.key.hex(), today()))
            target = id
            live?.close()
            Session(s, c, id, name).run()
        } catch (e: Exception) {
            Log.i(TAG, "Conexión cerrada: $e")
        } finally {
            runCatching { s.close() }
        }
    }

    /** Enseña el número y espera a que lo acepten en el PC. */
    private fun accepted(s: Socket, c: Channel, name: String): Boolean {
        asking = s
        stage = Stage.Number(name, c.number, now() + 30_000)
        return try {
            s.soTimeout = 35_000
            c.expect(From.ANSWER).firstOrNull()?.toInt() == 1
        } catch (_: Exception) {
            false
        } finally {
            s.runCatching { soTimeout = 5000 }
            asking = null
        }
    }

    private fun hello(known: Boolean): ByteArray {
        val all = JSONArray()
        for (e in eyes) {
            all.put(
                JSONObject().put("id", e.id).put("front", e.front).put("fps", JSONArray(e.fps))
                    .put("zoom", JSONArray(listOf(e.zoom.first, e.zoom.second)))
                    .put("sizes", JSONArray(e.sizes.map { JSONArray(listOf(it.first, it.second)) })),
            )
        }
        return JSONObject().put("name", phone).put("make", "${Build.BRAND} ${Build.MANUFACTURER} ${Build.MODEL}").put("known", known).put("cameras", all).toString().toByteArray()
    }

    private class Session(val socket: Socket, val channel: Channel, val id: String, val name: String) {
        @Volatile private var bye = false
        private var eye: Eye? = null
        private var side = 0
        private var told = -1
        private val pace = Pace()

        val cam: Webcam = Webcam(
            app, eyes,
            config = { send(To.CONFIG, it) },
            frame = { pts, key, data ->
                val start = System.nanoTime()
                send(To.VIDEO, ByteBuffer.allocate(9).putLong(pts).put(if (key) 1 else 0).array(), data)
                pace.sent(System.nanoTime() - start)?.let(::slow)
            },
            trouble = { send(To.TROUBLE, it.toByteArray()) },
        )

        private fun slow(bitrate: Int) { cam.bitrate(bitrate) }

        private val tilt = object : OrientationEventListener(app) {
            override fun onOrientationChanged(degrees: Int) {
                if (degrees == ORIENTATION_UNKNOWN) return // tumbado boca arriba: se queda como estaba
                val near = (degrees + 45) / 90 * 90 % 360
                val off = Math.abs((degrees - side + 540) % 360 - 180)
                if (near != side && off > 55) { side = near; turn() }
            }
        }

        private val beat = object : Runnable {
            var n = 0
            override fun run() {
                if (live !== this@Session) return
                val battery = if (n++ % 30 == 0) battery() else null
                thread {
                    send(To.PING)
                    battery?.let { send(To.BATTERY, byteArrayOf(it.toByte())) }
                }
                main.postDelayed(this, 1000)
            }
        }

        private fun battery(): Int? = app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))?.let {
            val (level, full) = it.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) to it.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
            if (level < 0 || full <= 0) null else level * 100 / full
        }

        /** Si falla, lo nota quien está leyendo. */
        private fun send(kind: Int, vararg parts: ByteArray) {
            try { channel.send(kind, *parts) } catch (_: Exception) { runCatching { socket.close() } }
        }

        /** Cuántos cuartos hay que girar la imagen a la derecha para que se vea derecha. */
        private fun turn() {
            val e = eye ?: return
            val q = (e.sensor + (if (e.front) -side else side) + 360) % 360 / 90
            if (q != told) { told = q; thread { send(To.TURN, byteArrayOf(q.toByte())) } }
        }

        fun end() { bye = true; send(To.BYE); close() }

        fun close() { runCatching { socket.close() } }

        fun run() {
            val power = app.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "reflex-webcam:camara")
            @Suppress("DEPRECATION")
            val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF
            val wifi = app.getSystemService(WifiManager::class.java).createWifiLock(mode, "reflex-webcam")
            live = this
            webcam = cam
            status = Status(covered = Store.startCovered)
            if (Store.startCovered) send(To.WISH, """{"covered":true}""".toByteArray())
            try {
                power.acquire(12 * 3_600_000L)
                wifi.acquire()
                main.post { runCatching { CameraService.start(app, name) }.onFailure { Log.w(TAG, "Sin servicio: $it") } }
                if (tilt.canDetectOrientation()) main.post { tilt.enable() }
                main.post(beat)
                cam.show(watching && visible)
                stage = Stage.Live(name)
                while (true) {
                    val (kind, body) = channel.read()
                    when (kind) {
                        From.OPEN -> open(JSONObject(String(body)))
                        From.SET -> JSONObject(String(body)).let { frame(it); cam.adjust(it.optDouble("zoom", 1.0).toFloat(), it.optBoolean("torch")) }
                        From.STATUS -> hear(JSONObject(String(body)))
                        From.BYE -> { bye = true; break }
                    }
                }
            } catch (e: Exception) {
                if (!bye) Log.i(TAG, "Se ha cortado: $e")
            } finally {
                main.post { tilt.disable(); main.removeCallbacks(beat) }
                runCatching { wifi.release() }
                runCatching { power.release() }
                cam.close()
                // Puede haber entrado ya otra conexión del mismo PC.
                if (live === this) {
                    live = null
                    webcam = null
                    if (bye) {
                        if (target == id) target = null
                        if (stage is Stage.Live) { closed = false; back = id; stage = Stage.Choose }
                        main.post { CameraService.stop(app) }
                    } else {
                        stage = Stage.Connecting(name, now(), lost = true)
                    }
                    if (!visible) main.postDelayed(giveUp, 60_000)
                }
            }
        }

        private fun open(o: JSONObject) {
            val order = Order(o.getString("camera"), o.getInt("w"), o.getInt("h"), o.getInt("fps"), o.getInt("bitrate"), o.optDouble("zoom", 1.0).toFloat(), o.optBoolean("torch"))
            eye = eyes.firstOrNull { it.id == order.camera && (order.w to order.h) in it.sizes } ?: return send(To.TROUBLE, "esa cámara no existe".toByteArray())
            pace.want(order.bitrate)
            told = -1
            turn()
            frame(o)
            cam.open(order)
        }

        private fun frame(o: JSONObject) {
            aim = Aim(o.optDouble("shown", 0.0).toFloat(), o.optDouble("x", 0.0).toFloat(), o.optDouble("y", 0.0).toFloat())
        }

        private fun hear(o: JSONObject) {
            status = Status(
                o.optBoolean("covered"), o.optBoolean("seen"), if (o.isNull("by")) null else o.optString("by"),
                o.optBoolean("front"), o.optDouble("zoom", 1.0).toFloat(), now() - o.optLong("seconds") * 1000,
            )
        }
    }

    /** Si el wifi no da para tanto, se baja la calidad; cuando mejora, se recupera poco a poco. */
    private class Pace {
        private var want = 0
        private var now = 0
        private var busy = 0L
        private var since = System.nanoTime()
        private var good = 0

        fun want(bitrate: Int) { want = bitrate; now = bitrate; good = 0 }

        /** Lo que ha tardado en salir una imagen. Devuelve la calidad nueva, si cambia. */
        fun sent(took: Long): Int? {
            busy += took
            val time = System.nanoTime() - since
            if (time < 1_000_000_000) return null
            val load = busy.toDouble() / time
            busy = 0
            since = System.nanoTime()
            val before = now
            if (load > 0.4) {
                good = 0
                now = maxOf(now * 6 / 10, minOf(want, 1_500_000))
            } else if (load < 0.15 && ++good >= 3) {
                good = 0
                now = minOf(now * 12 / 10, want)
            }
            return now.takeIf { it != before }
        }
    }
}
