package io.github.anxo0.reflex.webcam.ui

import android.app.Activity
import android.graphics.SurfaceTexture
import android.os.SystemClock
import android.view.TextureView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import io.github.anxo0.reflex.webcam.Engine
import io.github.anxo0.reflex.webcam.Look
import io.github.anxo0.reflex.webcam.Near
import io.github.anxo0.reflex.webcam.Stage
import io.github.anxo0.reflex.webcam.Store
import io.github.anxo0.reflex.webcam.Updater
import io.github.anxo0.reflex.webcam.Webcam
import io.github.anxo0.reflex.webcam.t
import kotlinx.coroutines.delay
import java.util.Locale

/** El permiso de la cámara: si ya se ha dicho que no, y cómo volver a pedirlo. */
class Asking(val denied: Boolean, val again: () -> Unit)

@Composable
fun App(allowed: Boolean, dimmed: Boolean, asking: Asking, onDim: () -> Unit, bars: (Boolean) -> Unit) {
    val p = palette(Store.look)
    val assets = LocalContext.current.assets
    val type = remember { Type(assets) }
    var settings by rememberSaveable { mutableStateOf(false) }
    CompositionLocalProvider(LocalPalette provides p, LocalType provides type) {
        val stage = Engine.stage
        val seen = Engine.status.run { seen && !covered }
        LaunchedEffect(p, stage is Stage.Live, seen, Engine.status.covered, settings, dimmed) {
            bars(if (stage is Stage.Live && dimmed && !settings) false else if (stage is Stage.Live && !settings) if (seen) true else Engine.status.covered && p.light else p.light)
        }
        Box(Modifier.fillMaxSize().background(p.peer)) {
            when {
                !allowed -> Permission(asking)
                settings -> { BackHandler { settings = false }; Settings { settings = false } }
                stage is Stage.Live -> Live(stage, dimmed, onDim)
                stage is Stage.Connecting -> Frame({ settings = true }) { Connecting(stage) }
                stage is Stage.Number -> Frame({ settings = true }) { Number(stage) }
                stage is Stage.Refused -> Frame({ settings = true }) { Refused(stage) }
                else -> {
                    Frame({ settings = true }) { Choose() }
                    Update()
                }
            }
        }
    }
}

/** Aviso de versión nueva al abrir la app, y cómo va hasta que Android la instala. */
@Composable
private fun Update() {
    val s = Updater.state
    val activity = LocalContext.current as? Activity
    if (s == Updater.State.Idle || activity == null) return
    val (p, type) = LocalPalette.current to LocalType.current
    val (title, note) = when (s) {
        is Updater.State.Available -> t("Hay una versión nueva", "New version available") to t("Es la ${s.release.version}. Android te pedirá que lo confirmes.", "It is ${s.release.version}. Android will ask you to confirm.")
        is Updater.State.Downloading -> t("Descargando la ${s.version}", "Downloading ${s.version}") to "${(s.progress * 100).toInt()} %"
        is Updater.State.Allow -> t("Falta un permiso", "One permission left") to t("Activa «Permitir de esta fuente» para Reflex Webcam y vuelve atrás. Solo hay que hacerlo una vez.", "Turn on “Allow from this source” for Reflex Webcam and go back. You only do this once.")
        else -> t("No se pudo actualizar", "Could not update") to t("Comprueba la conexión y vuelve a abrir la app.", "Check your connection and open the app again.")
    }
    Dialog({ if (s !is Updater.State.Downloading) Updater.later() }) {
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp)).background(p.band).padding(24.dp), Arrangement.spacedBy(10.dp)) {
            Label(title, type.head, p.onPeer)
            Label(note, type.body, p.ink)
            Gap(h = 4.dp)
            when (s) {
                is Updater.State.Available -> Pill(t("Actualizar", "Update"), true) { Updater.update(activity, s.release) }
                is Updater.State.Allow -> Pill(t("Abrir ajustes", "Open settings"), true) { Updater.allow(activity) }
                else -> {}
            }
            if (s !is Updater.State.Downloading) Pill(if (s == Updater.State.Failed) t("Vale", "OK") else t("Más tarde", "Later")) { Updater.later() }
        }
    }
}

/** Los segundos que pasan, para las cuentas. */
@Composable
private fun clock(every: Long = 250): Long {
    var now by remember { mutableLongStateOf(SystemClock.elapsedRealtime()) }
    LaunchedEffect(Unit) { while (true) { now = SystemClock.elapsedRealtime(); delay(every) } }
    return now
}

@Composable
private fun Frame(onSettings: (() -> Unit)?, content: @Composable ColumnScope.() -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    Column(Modifier.fillMaxSize().systemBarsPadding()) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(start = 20.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(28.dp).clip(RoundedCornerShape(6.dp)).background(Brush.linearGradient(listOf(Color(0xFF2447E0), Color(0xFF001489)))), Alignment.Center) {
                Iris(20.dp, Color.White, Color(0xFFA9BFFF))
            }
            Gap(w = 10.dp)
            Label("Reflex Webcam", type.section, p.onPeer, Modifier.weight(1f))
            onSettings?.let { Round(Glyph.SLIDERS, t("Ajustes", "Settings"), 44.dp, Color.Transparent, p.onPeer, it) }
        }
        // Si no cabe (letra grande, móvil pequeño), se desplaza.
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            Column(Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).height(androidx.compose.foundation.layout.IntrinsicSize.Max).padding(20.dp, 16.dp, 20.dp, 20.dp), content = content)
        }
    }
}

@Composable
private fun Head(title: String, note: String? = null) {
    val (p, type) = LocalPalette.current to LocalType.current
    Label(title, type.page, p.onPeer)
    note?.let {
        Gap(h = 10.dp)
        Label(it, type.body, p.onPeer, Modifier.widthIn(max = 420.dp))
    }
}

@Composable
private fun ColumnScope.Choose() {
    val (p, type) = LocalPalette.current to LocalType.current
    val saved = Store.pcs
    val near = Engine.pcs
    val far = saved.filter { s -> near.none { it.id == s.id } }
    // Unos segundos antes de decir que no hay ninguno.
    var waited by remember { mutableStateOf(false) }
    LaunchedEffect(near.isEmpty()) { waited = false; delay(5000); waited = true }
    val none = near.isEmpty() && waited && far.isEmpty()
    when {
        none -> Head(
            t("No aparece ningún PC", "No PC found"),
            t("Abre Reflex Webcam en el PC. Los dos tienen que estar en el mismo wifi.", "Open Reflex Webcam on the PC. Both have to be on the same Wi-Fi."),
        )
        saved.isNotEmpty() -> Head(t("Elige un PC", "Choose a PC"), t("El que elijas será el que se conecte solo la próxima vez.", "The one you choose will connect on its own next time."))
        else -> Head(t("¿Qué PC necesita cámara?", "Which PC needs a camera?"))
    }
    Gap(h = 24.dp)
    Waiting(if (near.isEmpty()) t("Buscando tu PC…", "Looking for your PC…") else t("Buscando otros PC…", "Looking for other PCs…"), p.onPeer)
    Gap(h = 14.dp)
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for (pc in near) key(pc.id) { PcRow(pc, saved.any { it.id == pc.id }) }
        for (pc in far) key(pc.id) {
            Column(Modifier.fillMaxWidth().heightIn(min = 84.dp).clip(RoundedCornerShape(20.dp)).background(p.peerSlot).padding(20.dp, 12.dp), Arrangement.Center) {
                Label(pc.name, type.pc, p.onPeer, lines = 1)
                Label(t("Abre Reflex Webcam en este PC", "Open Reflex Webcam on this PC"), type.small, p.onPeer.copy(alpha = 0.86f))
            }
        }
    }
    if (none) {
        Spacer(Modifier.weight(1f))
        Icon(Glyph.WIFI_OFF, 96.dp, p.ice, Modifier.align(Alignment.CenterHorizontally))
        Spacer(Modifier.weight(1f))
    } else if (near.isEmpty() || saved.isEmpty()) {
        Spacer(Modifier.weight(1f))
        Gap(h = 20.dp)
        Label(t("¿No sale tu PC? Abre en él Reflex Webcam y comprueba que está en el mismo wifi que el móvil.", "Can’t see your PC? Open Reflex Webcam on it and check that it is on the same Wi-Fi as the phone."), type.small, p.sub)
    }
}

@Composable
private fun PcRow(pc: Near, known: Boolean) {
    val (p, type) = LocalPalette.current to LocalType.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 84.dp).clip(RoundedCornerShape(20.dp)).background(p.brandScreen).clickable(role = Role.Button) { Engine.choose(pc.id, pc.name) }.padding(20.dp, 12.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Label(pc.name, type.pc, p.onBrand, lines = 1)
            Label(if (known) t("Listo. Toca para usarlo", "Ready. Tap to use it") else t("El PC te preguntará una vez", "The PC will ask you once"), type.small, p.onBrand.copy(alpha = 0.86f))
        }
        Icon(Glyph.RIGHT, 20.dp, p.onBrand)
    }
}

@Composable
private fun ColumnScope.Connecting(stage: Stage.Connecting) {
    val p = LocalPalette.current
    // Si tarda, se dice qué mirar.
    var slow by remember(stage) { mutableStateOf(false) }
    LaunchedEffect(stage) { delay(8000); slow = true }
    val known = Store.pcs.firstOrNull()?.name == stage.name
    Head(
        t("Conectando con ${stage.name}", "Connecting to ${stage.name}"),
        when {
            slow -> t("No contesta. Abre Reflex Webcam en ese PC y comprueba que los dos están en el mismo wifi.", "It is not answering. Open Reflex Webcam on that PC and check that both are on the same Wi-Fi.")
            stage.lost -> t("Se ha cortado. Vuelve solo en cuanto lo encuentre.", "The connection dropped. It will come back on its own.")
            known -> t("Es el último PC que usaste. No tienes que hacer nada.", "It is the last PC you used. You do not have to do anything.")
            else -> t("El PC te preguntará si quieres usar este móvil.", "The PC will ask if you want to use this phone.")
        },
    )
    Gap(h = 20.dp)
    Waiting(t("Un momento…", "One moment…"), p.onPeer)
    Box(Modifier.weight(1f).fillMaxWidth().heightIn(min = 240.dp), Alignment.Center) {
        Box(Modifier.size(240.dp).clip(CircleShape).background(p.brandScreen), Alignment.Center) { Iris(200.dp, Color.White, Color(0xFFA9BFFF)) }
    }
    Pill(t("Elegir otro PC", "Choose another PC")) { Engine.leave() }
}

@Composable
private fun ColumnScope.Number(stage: Stage.Number) {
    val (p, type) = LocalPalette.current to LocalType.current
    val left = ((stage.until - clock() + 999) / 1000).coerceIn(0, 30)
    Head(t("Acepta en ${stage.name}", "Accept on ${stage.name}"), t("Comprueba que el PC enseña este mismo número. Solo pasa la primera vez.", "Check that the PC shows this same number. It only happens the first time."))
    Gap(h = 22.dp)
    val digits = String.format(Locale.ROOT, "%06d", stage.number).chunked(3).joinToString("\u2009")
    // En un móvil estrecho, el número se encoge para no partirse.
    val room = LocalConfiguration.current.screenWidthDp - 40
    val scale = LocalDensity.current.fontScale
    Label(digits, type.number.copy(fontSize = (minOf(64f, room / 4.4f) / scale).sp), p.onPeer, lines = 1)
    Column(Modifier.weight(1f).fillMaxWidth().padding(vertical = 28.dp), Arrangement.Center, Alignment.CenterHorizontally) {
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp)).background(p.brandScreen).padding(22.dp, 20.dp)) {
            Label(t("¿Usar este móvil como cámara?", "Use this phone as the camera?"), type.pc, p.onBrand)
            Gap(h = 18.dp)
            Box(Modifier.clip(CircleShape).background(p.onBrand).padding(18.dp, 9.dp)) { Label(t("Usar este móvil", "Use this phone"), type.smallMedium, p.brandScreen) }
        }
        Box(Modifier.size(64.dp, 26.dp).background(p.ice))
        Box(Modifier.size(150.dp, 12.dp).clip(CircleShape).background(p.ice))
    }
    Waiting(t("Esperando respuesta, $left s", "Waiting for an answer, $left s"), p.onPeer)
    Gap(h = 10.dp)
    Pill(t("Cancelar", "Cancel")) { Engine.leave() }
}

@Composable
private fun ColumnScope.Refused(stage: Stage.Refused) {
    val p = LocalPalette.current
    Head(
        t("${stage.name} no ha aceptado", "${stage.name} did not accept"),
        t("Alguien ha pulsado Rechazar o nadie ha contestado a tiempo. No se ha enviado ninguna imagen.", "Someone pressed Decline or nobody answered in time. No picture was sent."),
    )
    Box(Modifier.weight(1f).fillMaxWidth().heightIn(min = 230.dp), Alignment.Center) { Lid(190, p.ice, p.onPeer) }
    Pill(t("Preguntar otra vez", "Ask again"), main = true) { Engine.choose(stage.id, stage.name) }
    Gap(h = 10.dp)
    Pill(t("Elegir otro PC", "Choose another PC")) { Engine.leave() }
}

/** La tapa: un anillo con su raya. */
@Composable
private fun Lid(size: Int, ring: Color, bar: Color) {
    Box(Modifier.size(size.dp).border(18.dp, ring, CircleShape), Alignment.Center) { Box(Modifier.size(76.dp, 14.dp).clip(CircleShape).background(bar)) }
}

@Composable
private fun Permission(asking: Asking) {
    val (p, type) = LocalPalette.current to LocalType.current
    Frame(null) {
        Head(t("Un permiso y listo", "One permission and you’re set"), t("La imagen va directa a tu PC. No pasa por internet ni se guarda.", "The picture goes straight to your PC. It does not go through the internet and is not saved."))
        Gap(h = 28.dp)
        Row(Modifier.fillMaxWidth().heightIn(min = 92.dp).clip(RoundedCornerShape(20.dp)).background(p.band).padding(20.dp, 14.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
            Icon(Glyph.CAMERA, 28.dp, p.onPeer)
            Column {
                Label(t("Cámara", "Camera"), type.section, p.onPeer)
                Label(
                    if (asking.denied) t("Sin este permiso no se puede usar. Puedes darlo en los ajustes del móvil.", "It cannot work without this permission. You can give it in the phone settings.")
                    else t("Para que tu PC pueda verla", "So your PC can see it"),
                    type.small, p.sub,
                )
            }
        }
        Spacer(Modifier.weight(1f))
        Gap(h = 20.dp)
        Pill(t("Permitir la cámara", "Allow the camera"), main = true, onClick = asking.again)
    }
}

@Composable
private fun Live(stage: Stage.Live, dimmed: Boolean, onDim: () -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    val s = Engine.status
    val seen = s.seen && !s.covered
    val (back, ink, ghost) = when {
        s.covered -> Triple(p.cap, p.onCap, p.peer)
        seen -> Triple(p.onair, p.onOnair, p.onairGhost)
        else -> Triple(p.brandScreen, p.onBrand, p.onBrandGhost)
    }
    val watcher = s.by?.let { t("$it te está viendo", "$it can see you") } ?: t("Te están viendo", "You are being watched")
    Box(Modifier.fillMaxSize().background(back)) {
        Column(Modifier.fillMaxSize().systemBarsPadding()) {
            Box(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 10.dp)) {
                Box(Modifier.fillMaxSize().clip(RoundedCornerShape(28.dp)), Alignment.Center) {
                    Engine.webcam?.let { cam -> key(cam) { Finder(cam, s.front) } }
                    if (!s.covered) Lenses(s.front, s.zoom, Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp))
                }
                if (s.covered) Box(Modifier.fillMaxSize().background(back), Alignment.Center) { Lid(220, p.capRing, ink) }
            }
            Column(Modifier.padding(20.dp, 18.dp, 20.dp, 10.dp)) {
                Label(if (s.covered) t("Cámara tapada", "Camera covered") else if (seen) watcher else t("Lista en ${stage.name}", "Ready on ${stage.name}"), type.state, ink, lines = 2)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    val note = when {
                        s.covered -> t("Pulsa el botón y te verán", "Press the button and they will see you")
                        seen -> t("En ${stage.name}", "On ${stage.name}")
                        else -> t("Aún no te ve nadie", "Nobody can see you yet")
                    }
                    Label(note, type.body, ink, Modifier.weight(1f))
                    Box(Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) { Engine.leave() }.padding(start = 12.dp), Alignment.Center) {
                        Label(t("Cambiar de PC", "Change PC"), type.semi.copy(textDecoration = TextDecoration.Underline), ink)
                    }
                }
                Gap(h = 10.dp)
                Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                    if (Engine.eyes.size > 1) {
                        Round(Glyph.SWITCH, t("Cambiar de cámara", "Switch camera"), 56.dp, ghost, ink) { Engine.flip() }
                    } else {
                        Gap(56.dp, 56.dp)
                    }
                    val name = if (s.covered) t("Destapar la cámara", "Uncover the camera") else t("Tapar la cámara", "Cover the camera")
                    Box(
                        Modifier.size(84.dp).clip(CircleShape).border(6.dp, ink, CircleShape).clickable(role = Role.Button) { Engine.cover(!s.covered) }.semantics { contentDescription = name },
                        Alignment.Center,
                    ) { if (s.covered) Box(Modifier.size(40.dp, 9.dp).clip(CircleShape).background(ink)) else Box(Modifier.size(60.dp).clip(CircleShape).background(ink)) }
                    Round(Glyph.DIM, t("Atenuar la pantalla", "Dim the screen"), 56.dp, ghost, ink, onDim)
                }
            }
        }
        if (dimmed) Night(if (s.covered) t("Cámara tapada", "Camera covered") else if (seen) watcher else t("Lista en ${stage.name}", "Ready on ${stage.name}"), if (s.seen) s.since else null)
    }
}

/** Casi todo negro: en una pantalla OLED, lo negro no gasta. */
@Composable
private fun Night(title: String, since: Long?) {
    val type = LocalType.current
    Column(Modifier.fillMaxSize().background(Color.Black).padding(24.dp), Arrangement.spacedBy(34.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Label(title, type.notice.copy(textAlign = TextAlign.Center), Color(0xFFDCE4FF))
        if (since != null) {
            val s = ((clock(1000) - since) / 1000).coerceAtLeast(0)
            Box(Modifier.size(210.dp).border(5.dp, Color(0xFF2E9A5E), CircleShape), Alignment.Center) {
                val time = if (s < 3600) "%02d:%02d".format(s / 60, s % 60) else "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60)
                Label(time, type.ring, Color(0xFF8CF0B5), lines = 1)
            }
        }
        Label(t("Pantalla atenuada para ahorrar batería.\nToca para encenderla.", "Screen dimmed to save battery.\nTap to turn it back on."), type.body.copy(textAlign = TextAlign.Center), Color(0xFFA3ABC8))
    }
}

/** Lo que ve la cámara, llenando el hueco. */
@Composable
private fun Finder(cam: Webcam, front: Boolean) {
    BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) {
        // La imagen llega de pie, de 9:16.
        val w = maxOf(maxWidth, maxHeight * 9f / 16f)
        AndroidView(
            factory = { ctx ->
                TextureView(ctx).apply {
                    surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                        override fun onSurfaceTextureAvailable(s: SurfaceTexture, w: Int, h: Int) = Unit
                        override fun onSurfaceTextureSizeChanged(s: SurfaceTexture, w: Int, h: Int) = Unit
                        override fun onSurfaceTextureUpdated(s: SurfaceTexture) = Unit
                        // Es de la cámara, que la sigue usando.
                        override fun onSurfaceTextureDestroyed(s: SurfaceTexture) = false
                    }
                    if (!cam.picture.isReleased) setSurfaceTexture(cam.picture)
                }
            },
            // Lo mismo que se ve en el PC, aunque la cámara esté abriendo más para poder mover la imagen.
            modifier = Modifier.requiredSize(w, w * 16f / 9f).graphicsLayer {
                val aim = Engine.aim
                val more = (aim.zoom / cam.zoom).coerceAtLeast(1f)
                scaleX = more
                scaleY = more
                // La cámara va tumbada: su horizontal es la vertical del móvil. La frontal se ve como en un espejo.
                translationX = aim.y * cam.zoom * more * size.width / 2
                translationY = (if (front) aim.x else -aim.x) * cam.zoom * more * size.height / 2
            },
        )
    }
}

@Composable
private fun Lenses(front: Boolean, zoom: Float, modifier: Modifier) {
    val type = LocalType.current
    val (low, high) = Engine.eyes.firstOrNull { it.front == front }?.zoom ?: return
    val marks = (if (low < 0.95f) listOf(low) else emptyList()) + listOf(1f, 2f, 5f).filter { it in low..high }
    if (marks.size < 2) return
    val on = marks.indexOfLast { zoom >= it * 0.97f }.coerceAtLeast(0)
    Row(modifier.clip(CircleShape).background(Color(0xB80B0E1A)).padding(4.dp)) {
        marks.forEachIndexed { i, m ->
            val number = "%.1f".format(if (i == on) zoom else m).removeSuffix(",0").removeSuffix(".0")
            Box(
                Modifier.size(48.dp).clip(CircleShape).background(if (i == on) Color.White else Color.Transparent)
                    .clickable(role = Role.Button) { Engine.zoom(m) }.semantics { contentDescription = "Zoom $number×"; selected = i == on },
                Alignment.Center,
            ) { Label(if (i == on) "$number×" else number, type.lens, if (i == on) Color(0xFF001489) else Color.White, lines = 1) }
        }
    }
}

@Composable
private fun Settings(onBack: () -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    val ctx = LocalContext.current
    Column(Modifier.fillMaxSize().systemBarsPadding()) {
        Row(Modifier.fillMaxWidth().height(52.dp).padding(start = 8.dp, end = 12.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
            Round(Glyph.LEFT, t("Volver", "Back"), 44.dp, Color.Transparent, p.onPeer, onBack)
            Label(t("Ajustes", "Settings"), type.section, p.onPeer)
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(20.dp, 16.dp)) {
            Panel(t("Cámara", "Camera")) {
                Switch(t("Atenuar la pantalla", "Dim the screen"), t("Al minuto de no tocarla", "After a minute without touching it"), Store.dim) { Store.dim(it) }
                Switch(t("Empezar tapada", "Start covered"), null, Store.startCovered) { Store.startCovered(it) }
            }
            Panel(t("Tema", "Theme")) {
                Row(Modifier.padding(14.dp, 4.dp).fillMaxWidth().clip(CircleShape).background(p.peerSlot).padding(4.dp)) {
                    val names = listOf("Auto", t("Claro", "Light"), t("Oscuro", "Dark"), t("Grafito", "Graphite"))
                    Look.entries.forEach { look -> Segment(names[look.ordinal], Store.look == look) { Store.look(look) } }
                }
            }
            if (Store.pcs.isNotEmpty()) {
                Panel(t("PC guardados", "Saved PCs")) {
                    for (pc in Store.pcs) key(pc.id) {
                        Row(Modifier.fillMaxWidth().heightIn(min = 62.dp).padding(start = 18.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Label(pc.name, type.semi, p.ink, lines = 1)
                                Label(pc.used(), type.small, p.sub)
                            }
                            Round(Glyph.CLOSE, t("Olvidar ${pc.name}", "Forget ${pc.name}"), 44.dp, Color.Transparent, p.ink) { Engine.forget(pc.id) }
                        }
                    }
                }
            }
        }
        val version = remember { ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName }
        Label(t("Versión $version. Libre y open source", "Version $version. Free and open source"), type.small, p.sub, Modifier.padding(20.dp, 10.dp))
    }
}

@Composable
private fun Panel(title: String, content: @Composable ColumnScope.() -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    Label(title, type.head, p.onPeer)
    Gap(h = 8.dp)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp)).background(p.band).padding(vertical = 4.dp), content = content)
    Gap(h = 18.dp)
}
