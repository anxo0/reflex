package io.github.anxo0.reflex.webcam

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** El texto en el idioma del móvil. */
fun t(es: String, en: String) = if (Locale.getDefault().language == "es") es else en

/** Un PC guardado. `day` es el último día que se usó, contado desde 1970. */
data class Pc(val id: String, val name: String, val key: String, val day: Long) {
    fun used(): String = when (val days = today() - day) {
        0L -> t("Hoy", "Today")
        1L -> t("Ayer", "Yesterday")
        else -> t("Hace $days días", "$days days ago")
    }
}

fun today() = System.currentTimeMillis() / 86_400_000

enum class Look { Auto, Light, Dark, Graphite }

/** Los ajustes y los PC guardados. */
object Store {
    private lateinit var prefs: SharedPreferences

    var pcs by mutableStateOf(listOf<Pc>())
        private set
    var dim by mutableStateOf(true)
        private set
    var startCovered by mutableStateOf(false)
        private set
    var look by mutableStateOf(Look.Auto)
        private set

    fun load(ctx: Context) {
        if (::prefs.isInitialized) return
        prefs = ctx.applicationContext.getSharedPreferences("ajustes", Context.MODE_PRIVATE)
        dim = prefs.getBoolean("atenuar", true)
        startCovered = prefs.getBoolean("empezar-tapada", false)
        look = Look.entries.getOrElse(prefs.getInt("tema", 0)) { Look.Auto }
        val all = JSONArray(prefs.getString("pc", "[]"))
        pcs = (0 until all.length()).map { all.getJSONObject(it) }.map { Pc(it.getString("id"), it.getString("name"), it.getString("key"), it.getLong("day")) }
    }

    fun dim(on: Boolean) { dim = on; prefs.edit().putBoolean("atenuar", on).apply() }
    fun startCovered(on: Boolean) { startCovered = on; prefs.edit().putBoolean("empezar-tapada", on).apply() }
    fun look(to: Look) { look = to; prefs.edit().putInt("tema", to.ordinal).apply() }

    /** El último usado va el primero: es el que se conecta solo. */
    @Synchronized
    fun remember(pc: Pc) = save(listOf(pc) + pcs.filter { it.id != pc.id })

    @Synchronized
    fun forget(id: String) = save(pcs.filter { it.id != id })

    private fun save(all: List<Pc>) {
        pcs = all
        val out = JSONArray()
        all.forEach { out.put(JSONObject().put("id", it.id).put("name", it.name).put("key", it.key).put("day", it.day)) }
        prefs.edit().putString("pc", out.toString()).apply()
    }
}
