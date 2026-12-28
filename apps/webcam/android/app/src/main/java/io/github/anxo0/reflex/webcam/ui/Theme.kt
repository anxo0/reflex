package io.github.anxo0.reflex.webcam.ui

import android.content.res.AssetManager
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.anxo0.reflex.webcam.Look

/** Los colores del diseño, con los nombres de sus variables. Los mismos que en apps/webcam/theme.rs. */
data class Palette(
    val light: Boolean,
    val peer: Color, val peerSlot: Color, val onPeer: Color, val brandScreen: Color, val brand: Color, val onBrand: Color, val onBrandGhost: Color,
    val actionInk: Color, val action: Color, val ice: Color, val band: Color, val ink: Color, val sub: Color, val trackOff: Color, val knob: Color,
    val live: Color, val onair: Color, val onOnair: Color, val onairGhost: Color, val cap: Color, val onCap: Color, val capRing: Color,
)

private val Light = Palette(
    light = true,
    peer = Color(0xFFF6F8FC), peerSlot = Color(0xFFDCE2F0), onPeer = Color(0xFF001489), brandScreen = Color(0xFF001489), brand = Color(0xFF001489),
    onBrand = Color.White, onBrandGhost = Color(0x24FFFFFF), actionInk = Color.White, action = Color(0xFF001489), ice = Color(0xFFA9BFFF),
    band = Color.White, ink = Color(0xFF0B0E1A), sub = Color(0xFF4A5170), trackOff = Color(0xFFA9B2CC), knob = Color.White, live = Color(0xFF1D7A46),
    onair = Color(0xFF6EE7A0), onOnair = Color(0xFF001489), onairGhost = Color(0x1F001489),
    cap = Color(0xFFDCE4FF), onCap = Color(0xFF001489), capRing = Color(0xFFA9BFFF),
)

private val Dark = Light.copy(
    light = false,
    peer = Color(0xFF0C101F), peerSlot = Color(0xFF1E274A), onPeer = Color(0xFFA9BFFF), brandScreen = Color(0xFF2447E0), brand = Color(0xFFA9BFFF),
    actionInk = Color(0xFF0B0E1A), action = Color(0xFFA9BFFF), band = Color(0xFF151A2E), ink = Color(0xFFEEF2FF), sub = Color(0xFFA3ABC8),
    trackOff = Color(0xFF3A477A), knob = Color(0xFF0B0E1A), live = Color(0xFF6EE7A0),
    cap = Color(0xFF1E274A), onCap = Color(0xFFA9BFFF), capRing = Color(0xFF3A477A),
)

private val Graphite = Dark.copy(
    peer = Color(0xFF2B2D31), peerSlot = Color(0xFF43464D), onPeer = Color(0xFFD9DBE0), brandScreen = Color(0xFF3A5AD9), brand = Color(0xFF8FA3FF),
    onBrand = Color(0xFFF1F3FA), onBrandGhost = Color(0x3D0F1012), actionInk = Color(0xFFF1F3FA), action = Color(0xFF3A5AD9), ice = Color(0xFF8FA3FF),
    band = Color(0xFF36393F), ink = Color(0xFFE4E6EA), sub = Color(0xFFB1B5BE), trackOff = Color(0xFF666A74), knob = Color(0xFF2B2D31),
    live = Color(0xFF8ADBAA), onair = Color(0xFF8ADBAA), onOnair = Color(0xFF14251C), onairGhost = Color(0x2414251C),
    cap = Color(0xFF43464D), onCap = Color(0xFFD9DBE0), capRing = Color(0xFF666A74),
)

@Composable
fun palette(look: Look): Palette = when (look) {
    Look.Light -> Light
    Look.Dark -> Dark
    Look.Graphite -> Graphite
    Look.Auto -> if (isSystemInDarkTheme()) Dark else Light
}

val LocalPalette = staticCompositionLocalOf { Light }
val LocalType = staticCompositionLocalOf<Type> { error("sin letras") }

/** Sora para títulos e Inter para lo demás. */
class Type(assets: AssetManager) {
    private val sora = FontFamily(Font("Sora-Bold.ttf", assets, FontWeight.Bold), Font("Sora-SemiBold.ttf", assets, FontWeight.SemiBold))
    private val inter = FontFamily(
        Font("Inter-Regular.ttf", assets, FontWeight.Normal), Font("Inter-Medium.ttf", assets, FontWeight.Medium), Font("Inter-SemiBold.ttf", assets, FontWeight.SemiBold),
    )

    private fun style(family: FontFamily, weight: FontWeight, size: Float, line: Float, spacing: Float, balance: Boolean = false) = TextStyle(
        fontFamily = family, fontWeight = weight, fontSize = size.sp, lineHeight = line.em, letterSpacing = spacing.em,
        lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
        lineBreak = if (balance) LineBreak.Heading else LineBreak.Paragraph,
    )

    val page = style(sora, FontWeight.Bold, 34f, 1.15f, -0.03f, true)
    val state = style(sora, FontWeight.Bold, 32f, 1.1f, -0.035f, true)
    val number = style(sora, FontWeight.Bold, 64f, 1f, -0.04f)
    val ring = style(sora, FontWeight.SemiBold, 44f, 1f, -0.03f).copy(fontFeatureSettings = "tnum")
    val pc = style(sora, FontWeight.SemiBold, 22f, 1.2f, -0.025f, true)
    val notice = style(sora, FontWeight.SemiBold, 22f, 1.3f, -0.015f, true)
    val section = style(sora, FontWeight.SemiBold, 20f, 1.3f, -0.02f)
    val head = style(sora, FontWeight.SemiBold, 16f, 1.3f, -0.01f)
    val lens = style(sora, FontWeight.Bold, 16f, 1f, 0f)
    val body = style(inter, FontWeight.Normal, 15f, 1.5f, 0f)
    val medium = style(inter, FontWeight.Medium, 15f, 1.5f, 0f)
    val semi = style(inter, FontWeight.SemiBold, 15f, 1.3f, 0f)
    val small = style(inter, FontWeight.Normal, 14f, 1.5f, 0f)
    val smallMedium = style(inter, FontWeight.Medium, 14f, 1.4f, 0f)
}
