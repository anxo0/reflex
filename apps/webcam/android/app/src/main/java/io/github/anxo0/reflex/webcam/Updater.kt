package io.github.anxo0.reflex.webcam

import android.app.Activity
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/**
 * Actualización de la app desde las releases de GitHub.
 *
 * Al abrirla mira si hay una versión nueva y pregunta. Si la persona toca «Actualizar», la descarga,
 * comprueba su SHA-256 y abre el instalador de Android, que pide confirmarlo y comprueba que la
 * firma sea la misma. No pregunta mientras se usa la cámara. Es el de Reflex Mirror, salvo dónde mira: `releases/latest`
 * es siempre la de Mirror, así que se busca en la lista la última con el tag de Webcam.
 */
object Updater {
    class Release(val version: String, val url: String, val size: Long, val sha: String)

    sealed interface State {
        data object Idle : State
        data class Available(val release: Release) : State
        data class Downloading(val version: String, val progress: Float) : State
        /** Descargada; falta que deje instalar apps a Reflex Webcam. */
        data class Allow(val apk: File) : State
        data object Failed : State
    }

    var state by mutableStateOf<State>(State.Idle); private set

    private const val TAG = "ReflexWebcam"
    private const val RELEASES = "https://api.github.com/repos/anxo0/reflex/releases?per_page=100"
    private const val APK = "ReflexWebcam-android.apk"
    private const val PREFIX = "reflex-webcam-v"
    private const val CHECK_EVERY = 6 * 60 * 60 * 1000L

    private val main = Handler(Looper.getMainLooper())
    private var checking = false
    private var checkedAt = 0L
    /** La pantalla que se está viendo: el instalador solo se puede abrir con la app delante. */
    private var visible: Activity? = null
    /** Descargada con la app en segundo plano: se instala al volver. */
    private var waiting: File? = null

    /** La app se abre o vuelve a estar delante. */
    fun onStart(a: Activity, opened: Boolean) {
        visible = a
        val s = state
        val w = waiting
        when {
            w != null -> { waiting = null; install(w) }
            // Vuelve de los ajustes de Android con el permiso dado.
            s is State.Allow -> if (a.packageManager.canRequestPackageInstalls()) install(s.apk)
            else -> check(a, opened)
        }
    }

    fun onStop(a: Activity) {
        if (visible === a) visible = null
    }

    /** «Más tarde»: vuelve a preguntar la próxima vez que se abra la app. */
    fun later() {
        state = State.Idle
    }

    /** Abre el ajuste de Android que deja instalar apps a Reflex Webcam. */
    fun allow(a: Activity) {
        a.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${a.packageName}")))
    }

    private fun check(a: Activity, opened: Boolean) {
        val now = SystemClock.elapsedRealtime()
        if (checking || state != State.Idle || (!opened && checkedAt != 0L && now - checkedAt < CHECK_EVERY)) return
        checking = true
        val app = a.applicationContext
        val debug = app.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        Thread {
            val found = runCatching {
                // Solo en depuración: otra dirección, para probar una actualización sin publicar nada.
                val latest = File(app.filesDir, "releases-url").takeIf { debug && it.isFile }?.readText()?.trim() ?: RELEASES
                val current = app.packageManager.getPackageInfo(app.packageName, 0).versionName ?: ""
                find(latest, current, debug)
            }.onFailure { Log.w(TAG, "No se pudo mirar si hay versión nueva", it) }
            main.post {
                checking = false
                // Si ha fallado (sin conexión, por ejemplo), se vuelve a mirar al volver a la app.
                if (found.isSuccess) checkedAt = now
                found.getOrNull()?.let { state = State.Available(it) }
            }
        }.start()
    }

    private fun find(latest: String, current: String, debug: Boolean): Release? {
        val all = JSONArray(open(latest).inputStream.bufferedReader().use { it.readText() })
        val release = (0 until all.length()).map { all.getJSONObject(it) }
            .filter { it.getString("tag_name").startsWith(PREFIX) && !it.optBoolean("draft") && !it.optBoolean("prerelease") }
            .reduceOrNull { a, b -> if (isNewer(version(b), version(a))) b else a } ?: return null
        val new = version(release)
        if (!isNewer(new, current)) return null
        val assets = release.getJSONArray("assets")
        val asset = (0 until assets.length()).map { assets.getJSONObject(it) }.firstOrNull { it.getString("name") == APK }
            ?: error("La $new todavía no tiene $APK")
        val url = asset.getString("browser_download_url")
        check(debug || url.startsWith("https://github.com/")) { "La descarga no es de GitHub" }
        return Release(new, url, asset.getLong("size"), asset.getString("digest").removePrefix("sha256:"))
    }

    private fun version(release: JSONObject) = release.getString("tag_name").removePrefix(PREFIX)

    /** El botón «Actualizar». */
    fun update(a: Activity, r: Release) {
        val dir = File(a.cacheDir, "update")
        state = State.Downloading(r.version, 0f)
        Thread {
            val apk = runCatching { download(r, dir) }.onFailure { Log.w(TAG, "No se pudo descargar", it) }.getOrNull()
            main.post { if (apk == null) state = State.Failed else install(apk) }
        }.start()
    }

    private fun download(r: Release, dir: File): File {
        dir.deleteRecursively()
        dir.mkdirs()
        val apk = File(dir, APK)
        val digest = MessageDigest.getInstance("SHA-256")
        var done = 0L
        apk.outputStream().use { out ->
            open(r.url).inputStream.use { input ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    digest.update(buf, 0, n)
                    done += n
                    val p = (done.toFloat() / r.size).coerceAtMost(1f)
                    main.post { state = State.Downloading(r.version, p) }
                }
            }
        }
        check(done == r.size) { "Descarga incompleta: $done de ${r.size}" }
        check(digest.digest().joinToString("") { "%02x".format(it) } == r.sha) { "El SHA-256 no coincide" }
        return apk
    }

    private fun open(url: String) = (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = 15_000
        readTimeout = 30_000
        setRequestProperty("User-Agent", "ReflexWebcam-Android")
        check(responseCode == 200) { "$url: $responseCode" }
    }

    private fun install(apk: File) {
        val a = visible
        if (a == null || Engine.stage is Stage.Live) { // no se corta la cámara
            waiting = apk
            state = State.Idle
            return
        }
        if (!a.packageManager.canRequestPackageInstalls()) {
            state = State.Allow(apk)
            return
        }
        state = runCatching {
            val uri = FileProvider.getUriForFile(a, "${a.packageName}.update", apk)
            a.startActivity(
                Intent(Intent.ACTION_VIEW)
                    .setDataAndType(uri, "application/vnd.android.package-archive")
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }.onFailure { Log.w(TAG, "No se pudo abrir el instalador", it) }.fold({ State.Idle }, { State.Failed })
    }

    internal fun isNewer(new: String, current: String): Boolean {
        fun parts(v: String): List<Int>? = v.split('.').map { it.toIntOrNull() ?: return null }
        val a = parts(new) ?: return false
        val b = parts(current) ?: return false
        for (i in 0 until maxOf(a.size, b.size)) {
            val d = a.getOrElse(i) { 0 } - b.getOrElse(i) { 0 }
            if (d != 0) return d > 0
        }
        return false
    }
}
