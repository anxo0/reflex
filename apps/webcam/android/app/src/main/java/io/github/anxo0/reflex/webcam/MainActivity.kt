package io.github.anxo0.reflex.webcam

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.view.WindowCompat
import io.github.anxo0.reflex.webcam.ui.App
import io.github.anxo0.reflex.webcam.ui.Asking

class MainActivity : ComponentActivity() {
    private var allowed by mutableStateOf(false)
    private var denied by mutableStateOf(false)
    private var dimmed by mutableStateOf(false)
    private val main = Handler(Looper.getMainLooper())
    private val later = Runnable { if (Store.dim) dim(true) }

    private val ask = registerForActivityResult(ActivityResultContracts.RequestPermission()) { yes ->
        allowed = yes
        denied = !yes
        if (yes) Engine.show(this)
    }

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        enableEdgeToEdge()
        Store.load(this)
        // Con la app abierta la pantalla no se apaga sola: se atenúa, que gasta mucho menos.
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        setContent {
            val live = Engine.stage is Stage.Live
            // Al conectar, y al cortarse, la pantalla se enciende para que se vea.
            LaunchedEffect(live) { wake() }
            LaunchedEffect(Store.dim) { wake() }
            LaunchedEffect(live, dimmed) { Engine.view(live && !dimmed) }
            App(allowed, dimmed, Asking(denied, ::permit), onDim = { dim(true) }, bars = { light ->
                WindowCompat.getInsetsController(window, window.decorView).run {
                    isAppearanceLightStatusBars = light
                    isAppearanceLightNavigationBars = light
                }
            })
        }
    }

    private fun permit() {
        if (denied && !shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)) {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        } else {
            ask.launch(Manifest.permission.CAMERA)
        }
    }

    private fun wake() {
        if (dimmed) dim(false)
        main.removeCallbacks(later)
        main.postDelayed(later, 60_000)
    }

    private fun dim(on: Boolean) {
        dimmed = on
        window.attributes = window.attributes.apply { screenBrightness = if (on) 0.01f else WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE }
    }

    private var waking = false
    private var opened = true

    override fun dispatchTouchEvent(e: MotionEvent): Boolean {
        if (e.actionMasked == MotionEvent.ACTION_DOWN) {
            waking = dimmed // el toque que enciende la pantalla no pulsa nada
            wake()
        }
        return waking || super.dispatchTouchEvent(e)
    }

    override fun onStart() {
        super.onStart()
        Updater.onStart(this, opened)
        opened = false
        allowed = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        if (allowed) Engine.show(this)
        wake()
    }

    override fun onStop() {
        super.onStop()
        Updater.onStop(this)
        main.removeCallbacks(later)
        if (allowed) Engine.hide()
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isFinishing && allowed) Engine.quit()
    }
}
