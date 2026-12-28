package io.github.anxo0.reflex.webcam.ui

import android.provider.Settings
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Los iconos del diseño (Lucide), en una caja de 24. */
object Glyph {
    const val SLIDERS = "M10 5H3m9 14H3M14 3v4m2 10v4m5-9h-9m9 7h-5m5-14h-7m-6 5v4m0-2H3"
    const val RIGHT = "m9 18l6-6l-6-6"
    const val LEFT = "m15 18l-6-6l6-6"
    const val CLOSE = "M18 6L6 18M6 6l12 12"
    const val WIFI_OFF = "M12 20h.01M8.5 16.429a5 5 0 0 1 7 0M5 12.859a10 10 0 0 1 5.17-2.69m8.83 2.69a10 10 0 0 0-2.007-1.523M2 8.82a15 15 0 0 1 4.177-2.643M22 8.82a15 15 0 0 0-11.288-3.764M2 2l20 20"
    const val CAMERA = "M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4zM9 13a3 3 0 1 0 6 0a3 3 0 1 0-6 0"
    const val SWITCH = "M11 19H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h5m4 0h7a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-5M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0m9 10l-3-3l3-3M6 2l3 3l-3 3"
    const val DIM = "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0M12 4h.01M20 12h.01M12 20h.01M4 12h.01m13.647-5.657h.01m-.01 11.314h.01m-11.324 0h.01m-.01-11.314h.01"
}

@Composable
private fun path(data: String): Path = remember(data) { PathParser().parsePathString(data).toPath() }

@Composable
fun Icon(data: String, size: Dp, color: Color, modifier: Modifier = Modifier) {
    val path = path(data)
    Canvas(modifier.size(size)) {
        scale(this.size.width / 24f, pivot = androidx.compose.ui.geometry.Offset.Zero) {
            drawPath(path, color, style = Stroke(2f, cap = StrokeCap.Round, join = StrokeJoin.Round))
        }
    }
}

private val BLADES = listOf(
    "M100.79 83.75 L88.03 131.38 A52.00 52.00 0 0 0 124.29 107.25 Z", "M87.15 99.88 L39.52 112.64 A52.00 52.00 0 0 0 78.55 131.98 Z",
    "M66.36 96.13 L31.49 61.27 A52.00 52.00 0 0 0 34.26 104.73 Z", "M59.21 76.25 L71.97 28.62 A52.00 52.00 0 0 0 35.71 52.75 Z",
    "M72.85 60.12 L120.48 47.36 A52.00 52.00 0 0 0 81.45 28.02 Z", "M93.64 63.87 L128.51 98.73 A52.00 52.00 0 0 0 125.74 55.27 Z",
)

/** El diafragma de la app. */
@Composable
fun Iris(size: Dp, one: Color, two: Color) {
    val paths = remember { BLADES.map { PathParser().parsePathString(it).toPath() } }
    Canvas(Modifier.size(size)) {
        scale(this.size.width / 108f, pivot = androidx.compose.ui.geometry.Offset.Zero) {
            translate(-26f, -26f) {
                paths.forEachIndexed { i, p ->
                    val color = if (i % 2 == 0) one else two
                    drawPath(p, color)
                    drawPath(p, color, style = Stroke(4f, join = StrokeJoin.Round))
                }
            }
        }
    }
}

@Composable
fun Spinner(color: Color, size: Dp = 18.dp) {
    val ctx = LocalContext.current
    // Con las animaciones del móvil quitadas, se queda quieto.
    val still = remember { Settings.Global.getFloat(ctx.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    val turn = if (still) 0f else rememberInfiniteTransition("giro").animateFloat(0f, 360f, infiniteRepeatable(tween(900, easing = LinearEasing)), "giro").value
    Canvas(Modifier.size(size)) {
        val w = 2.5.dp.toPx()
        drawArc(color, turn + 45f, 270f, false, androidx.compose.ui.geometry.Offset(w / 2, w / 2), androidx.compose.ui.geometry.Size(this.size.width - w, this.size.height - w), style = Stroke(w))
    }
}

@Composable
fun Label(text: String, style: TextStyle, color: Color, modifier: Modifier = Modifier, lines: Int = Int.MAX_VALUE) {
    BasicText(text, modifier, style.copy(color = color), overflow = TextOverflow.Ellipsis, maxLines = lines)
}

@Composable
fun Waiting(text: String, color: Color, modifier: Modifier = Modifier) {
    Row(modifier, Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Spinner(color)
        Label(text, LocalType.current.medium, color)
    }
}

/** Botón ancho en cápsula. */
@Composable
fun Pill(text: String, main: Boolean = false, onClick: () -> Unit) {
    val p = LocalPalette.current
    Box(
        Modifier.fillMaxWidth().height(52.dp).clip(RoundedCornerShape(26.dp)).background(if (main) p.action else p.peerSlot).clickable(role = Role.Button, onClick = onClick),
        Alignment.Center,
    ) { Label(text, LocalType.current.semi, if (main) p.actionInk else p.onPeer) }
}

@Composable
fun Round(icon: String, name: String, size: Dp, back: Color, ink: Color, onClick: () -> Unit) {
    Box(
        Modifier.size(size).clip(CircleShape).background(back).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = name },
        Alignment.Center,
    ) { Icon(icon, 20.dp, ink) }
}

@Composable
fun Toggle(on: Boolean) {
    val p = LocalPalette.current
    Box(Modifier.size(44.dp, 26.dp).clip(CircleShape).background(if (on) p.brand else p.trackOff)) {
        Box(Modifier.padding(3.dp).offset(x = if (on) 18.dp else 0.dp).size(20.dp).clip(CircleShape).background(p.knob))
    }
}

@Composable
fun Switch(title: String, note: String?, on: Boolean, onChange: (Boolean) -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    Row(
        Modifier.fillMaxWidth().toggleable(on, role = Role.Switch, onValueChange = onChange).padding(18.dp, 8.dp).height(46.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.layout.Column(Modifier.weight(1f)) {
            Label(title, type.semi, p.ink)
            note?.let { Label(it, type.small, p.sub) }
        }
        Toggle(on)
    }
}

@Composable
fun RowScope.Segment(text: String, on: Boolean, onClick: () -> Unit) {
    val (p, type) = LocalPalette.current to LocalType.current
    Box(Modifier.weight(1f).height(36.dp).clip(CircleShape).background(if (on) p.action else Color.Transparent).clickable(role = Role.Tab, onClick = onClick), Alignment.Center) {
        Label(text, if (on) type.smallMedium.copy(fontWeight = type.semi.fontWeight) else type.smallMedium, if (on) p.actionInk else p.onPeer, lines = 1)
    }
}

@Composable
fun Gap(w: Dp = 0.dp, h: Dp = 0.dp) = Box(Modifier.width(w).height(h))
