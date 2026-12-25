package io.github.anxo0.reflex

import android.app.Activity
import android.app.Application
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/**
 * Actualización de la app desde las releases de GitHub.
 *
 * Al abrirla busca una versión nueva, la descarga y comprueba su SHA-256 (y Android, que la firma
 * sea la misma). Instalar cierra la app, así que espera a que la persona salga de ella, y nunca lo
 * hace mientras se envía la pantalla. Desde Android 12 una app puede actualizarse a sí misma sin
 * preguntar si tiene el permiso «Instalar apps desconocidas», que se da una sola vez; en los
 * anteriores, o si el sistema lo pide, sale un botón y Android pide confirmarlo cada vez.
 */
object Updater {
    sealed interface State {
        data object Idle : State
        data class Downloading(val version: String, val progress: Float) : State
        data class Ready(val version: String, val step: Step) : State
    }

    /** Lo que falta para instalar la que ya está descargada. */
    enum class Step {
        /** Que la persona salga de la app. */
        Leave,
        /** Que deje instalar apps a Reflex Mirror. */
        Allow,
        /** Que toque el botón y lo confirme en el aviso de Android. */
        Confirm,
    }

    var state by mutableStateOf<State>(State.Idle); private set

    /** Se ha abierto otra pantalla (permisos, Accesibilidad) y la persona va a volver. */
    var hold = false

    private const val TAG = "ReflexUpdate"
    private const val LATEST = "https://api.github.com/repos/anxo0/reflex/releases/latest"
    private const val APK = "ReflexMirror-android.apk"
    private const val CHECK_EVERY = 6 * 60 * 60 * 1000L
    /** Lo que se espera desde que se sale, por si solo era un cambio de pantalla. */
    private const val LEAVE_DELAY = 2000L

    private val main = Handler(Looper.getMainLooper())
    private lateinit var app: Application
    private var visible = 0
    private var checking = false
    private var checkedAt = 0L
    private var session = -1
    /** La confirmación que Android ha pedido y aún no se ha enseñado. */
    private var confirm: Intent? = null

    fun init(a: Application) {
        if (::app.isInitialized) return
        app = a
        a.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityStarted(activity: Activity) {
                visible++
                main.removeCallbacks(installIfAway)
                // Puede que vuelva de dar el permiso.
                (state as? State.Ready)?.let { if (it.step == Step.Allow) state = ready(it.version) }
                check()
            }

            override fun onActivityStopped(activity: Activity) {
                visible--
                left()
            }

            override fun onActivityCreated(activity: Activity, state: Bundle?) {}
            override fun onActivityResumed(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {}
        })
    }

    /** La persona ha salido de la app o ha dejado de enviar la pantalla. */
    fun left() {
        if (!::app.isInitialized) return
        main.removeCallbacks(installIfAway)
        main.postDelayed(installIfAway, LEAVE_DELAY)
    }

    private val installIfAway = Runnable {
        val s = state
        if (visible == 0 && !hold && StreamState.phase == StreamState.Phase.Idle && s is State.Ready && s.step == Step.Leave) commit()
    }

    private fun ready(version: String) = State.Ready(
        version,
        when {
            !app.packageManager.canRequestPackageInstalls() -> Step.Allow
            Build.VERSION.SDK_INT < 31 || Prefs.updateAsk == version -> Step.Confirm
            else -> Step.Leave
        },
    )

    /** Abre el ajuste de Android que deja instalar apps a Reflex Mirror. */
    fun allow(a: Activity) {
        hold = true
        a.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${a.packageName}")))
    }

    /** El botón «Actualizar», cuando Android quiere que se confirme. */
    fun installNow(a: Activity) {
        val c = confirm
        confirm = null
        if (c != null) a.startActivity(c) else commit()
    }

    private fun check() {
        val now = SystemClock.elapsedRealtime()
        if (checking || state != State.Idle || (checkedAt != 0L && now - checkedAt < CHECK_EVERY)) return
        checking = true
        Thread {
            val found = runCatching { download() }.onFailure { Log.w(TAG, "No se pudo actualizar", it) }
            main.post {
                checking = false
                // Si ha fallado (sin conexión, por ejemplo), se vuelve a mirar al abrir la app.
                if (found.isSuccess) checkedAt = now
                state = found.getOrNull() ?: State.Idle
                if (visible == 0) left()
            }
        }.start()
    }

    /** Descarga la versión nueva, si la hay, y la deja lista para instalar. */
    private fun download(): State {
        val installer = app.packageManager.packageInstaller
        // Lo que quedara a medias de otra vez.
        installer.mySessions.forEach { runCatching { installer.abandonSession(it.sessionId) } }

        val debug = app.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        // Solo en depuración: otra dirección, para probar una actualización sin publicar nada.
        val latest = File(app.filesDir, "releases-url").takeIf { debug && it.isFile }?.readText()?.trim() ?: LATEST
        val release = JSONObject(open(latest).inputStream.bufferedReader().use { it.readText() })
        val tag = release.getString("tag_name")
        val current = app.packageManager.getPackageInfo(app.packageName, 0).versionName ?: return State.Idle
        if (!isNewer(tag, current)) return State.Idle
        val version = tag.removePrefix("v")
        val assets = release.getJSONArray("assets")
        val asset = (0 until assets.length()).map { assets.getJSONObject(it) }.firstOrNull { it.getString("name") == APK }
            ?: error("$tag todavía no tiene $APK")
        val url = asset.getString("browser_download_url")
        check(debug || url.startsWith("https://github.com/")) { "La descarga no es de GitHub" }
        val size = asset.getLong("size")
        val sha = asset.getString("digest").removePrefix("sha256:")

        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(app.packageName)
        params.setSize(size)
        if (Build.VERSION.SDK_INT >= 31 && Prefs.updateAsk != version) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        val id = installer.createSession(params)
        try {
            val digest = MessageDigest.getInstance("SHA-256")
            var done = 0L
            installer.openSession(id).use { s ->
                s.openWrite(APK, 0, size).use { out ->
                    open(url).inputStream.use { input ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val n = input.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            digest.update(buf, 0, n)
                            done += n
                            val p = done.toFloat() / size
                            main.post { state = State.Downloading(version, p.coerceAtMost(1f)) }
                        }
                    }
                    s.fsync(out)
                }
            }
            check(done == size) { "Descarga incompleta: $done de $size" }
            check(digest.digest().joinToString("") { "%02x".format(it) } == sha) { "El SHA-256 no coincide" }
        } catch (e: Throwable) {
            installer.abandonSession(id)
            throw e
        }
        session = id
        Log.i(TAG, "Descargada la $version")
        return ready(version)
    }

    private fun open(url: String) = (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = 15_000
        readTimeout = 30_000
        setRequestProperty("User-Agent", "ReflexMirror-Android")
        check(responseCode == 200) { "$url: $responseCode" }
    }

    private fun commit() {
        val id = session
        session = -1
        if (id < 0) return
        // Android rellena el resultado en el intent, por eso tiene que ser mutable.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
        val result = PendingIntent.getBroadcast(app, 0, Intent(app, UpdateReceiver::class.java), flags)
        runCatching { app.packageManager.packageInstaller.openSession(id).use { it.commit(result.intentSender) } }
            .onFailure { failed(it.toString()) }
    }

    internal fun onResult(i: Intent) {
        if (!::app.isInitialized) return // la app ya es la nueva
        when (val status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_SUCCESS -> Unit
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val c = i.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) ?: return
                val version = (state as? State.Ready)?.version ?: return
                if (visible > 0) {
                    app.startActivity(c)
                } else {
                    // En segundo plano no se puede enseñar: queda el botón para la próxima vez.
                    confirm = c
                    Prefs.saveUpdateAsk(version)
                    state = State.Ready(version, Step.Confirm)
                }
            }
            else -> failed("$status ${i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
        }
    }

    private fun failed(why: String) {
        Log.w(TAG, "No se pudo instalar: $why")
        // La próxima vez, con botón: así no se repite sola una instalación que no sale.
        (state as? State.Ready)?.let { Prefs.saveUpdateAsk(it.version) }
        state = State.Idle
        checkedAt = 0L
        if (visible > 0) check()
    }

    internal fun isNewer(tag: String, current: String): Boolean {
        fun parts(v: String): List<Int>? = v.removePrefix("v").split('.').map { it.toIntOrNull() ?: return null }
        val a = parts(tag) ?: return false
        val b = parts(current) ?: return false
        for (i in 0 until maxOf(a.size, b.size)) {
            val d = a.getOrElse(i) { 0 } - b.getOrElse(i) { 0 }
            if (d != 0) return d > 0
        }
        return false
    }
}

/** Lo que responde Android al instalar. */
class UpdateReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) = Updater.onResult(i)
}
