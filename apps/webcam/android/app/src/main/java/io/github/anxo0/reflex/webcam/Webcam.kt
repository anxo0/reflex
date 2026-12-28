package io.github.anxo0.reflex.webcam

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.CaptureResult
import android.hardware.camera2.TotalCaptureResult
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.util.Range
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.setValue

/** Una cámara del móvil y lo que sabe hacer. */
data class Eye(val id: String, val front: Boolean, val fps: List<Int>, val zoom: Pair<Float, Float>, val sizes: List<Pair<Int, Int>>, val sensor: Int, val torch: Boolean)

/** Lo que pide el PC. */
data class Order(val camera: String, val w: Int, val h: Int, val fps: Int, val bitrate: Int, val zoom: Float, val torch: Boolean)

/** La cámara y el vídeo. La cámara escribe directamente en el codificador: la imagen no pasa por la app. */
class Webcam(
    ctx: Context,
    private val eyes: List<Eye>,
    private val config: (ByteArray) -> Unit,
    private val frame: (Long, Boolean, ByteArray) -> Unit,
    private val trouble: (String) -> Unit,
) {
    private val manager = ctx.getSystemService(CameraManager::class.java)
    private val thread = HandlerThread("camara").apply { start() }
    private val coding = HandlerThread("video").apply { start() }
    private val handler = Handler(thread.looper)
    private var order: Order? = null
    private var device: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var codec: MediaCodec? = null
    private var into: Surface? = null
    private var view: Surface? = null
    private var showing = false
    private var closed = false
    /** Cambia con cada apertura: lo que llegue tarde de la anterior no cuenta. */
    private var round = 0

    /** Lo que se ve en el móvil. Es suyo, y no de la pantalla, para poder salir y volver sin cortar el vídeo. */
    val picture = SurfaceTexture(false)

    fun open(o: Order) = post {
        order = o
        start()
    }

    /** El zoom con el que está hecha la imagen que llega ahora: el que se pide tarda un poco en verse. */
    var zoom by mutableFloatStateOf(1f)
        private set

    fun adjust(zoom: Float, torch: Boolean) = post {
        val o = order ?: return@post
        if (o.zoom == zoom && o.torch == torch) return@post
        order = o.copy(zoom = zoom, torch = torch)
        ask()
    }

    /** Si nadie mira la pantalla, la cámara solo trabaja para el PC. */
    fun show(on: Boolean) = post {
        showing = on
        ask()
    }

    fun bitrate(to: Int) = post { runCatching { codec?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, to) }) } }

    fun close() = post {
        closed = true
        shut()
        picture.release()
        thread.quitSafely()
        coding.quitSafely()
    }

    private fun post(what: () -> Unit) { handler.post { if (!closed) what() } }

    private fun shut() {
        round++
        runCatching { session?.close() }
        runCatching { device?.close() }
        runCatching { codec?.stop() }
        runCatching { codec?.release() }
        into?.release()
        view?.release()
        session = null; device = null; codec = null; into = null; view = null
    }

    private fun failed(why: String) {
        Log.w("ReflexWebcam", why)
        trouble(why)
        shut()
        // Otra app puede haber cogido la cámara: se vuelve a probar.
        val now = round
        handler.postDelayed({ if (!closed && now == round) start() }, 2000)
    }

    @SuppressLint("MissingPermission")
    private fun start() {
        val o = order ?: return
        shut()
        val now = round
        try {
            val coder = encoder(o, now)
            codec = coder
            picture.setDefaultBufferSize(o.w, o.h)
            val screen = Surface(picture).also { view = it }
            manager.openCamera(o.camera, object : CameraDevice.StateCallback() {
                override fun onOpened(d: CameraDevice) {
                    if (closed || now != round) return d.close()
                    device = d
                    try {
                        @Suppress("DEPRECATION")
                        d.createCaptureSession(listOf(into, screen), object : CameraCaptureSession.StateCallback() {
                            override fun onConfigured(s: CameraCaptureSession) {
                                if (closed || now != round) return
                                session = s
                                ask()
                            }

                            override fun onConfigureFailed(s: CameraCaptureSession) {
                                if (now == round) failed("la cámara no acepta ${o.w}x${o.h}")
                            }
                        }, handler)
                    } catch (e: Exception) {
                        failed("no se pudo preparar la cámara: $e")
                    }
                }

                override fun onDisconnected(d: CameraDevice) {
                    d.close()
                    if (now == round) failed("otra app usa la cámara")
                }

                override fun onError(d: CameraDevice, error: Int) {
                    d.close()
                    if (now == round) failed("error $error de la cámara")
                }
            }, handler)
        } catch (e: Exception) {
            failed("no se pudo abrir la cámara: $e")
        }
    }

    private fun ask() {
        val (s, d, o) = Triple(session ?: return, device ?: return, order ?: return)
        val eye = eyes.first { it.id == o.camera }
        try {
            val r = d.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
            into?.let(r::addTarget)
            if (showing) view?.let(r::addTarget)
            r.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, rate(o))
            r.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
            if (eye.torch) r.set(CaptureRequest.FLASH_MODE, if (o.torch) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF)
            val zoom = o.zoom.coerceIn(eye.zoom.first, eye.zoom.second)
            if (Build.VERSION.SDK_INT >= 30) {
                r.set(CaptureRequest.CONTROL_ZOOM_RATIO, zoom)
            } else {
                manager.getCameraCharacteristics(o.camera).get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)?.let {
                    val (w, h) = (it.width() / zoom / 2).toInt() to (it.height() / zoom / 2).toInt()
                    val (x, y) = it.width() / 2 to it.height() / 2
                    r.set(CaptureRequest.SCALER_CROP_REGION, Rect(x - w, y - h, x + w, y + h))
                }
            }
            s.setRepeatingRequest(r.build(), object : CameraCaptureSession.CaptureCallback() {
                override fun onCaptureCompleted(s: CameraCaptureSession, q: CaptureRequest, done: TotalCaptureResult) {
                    val at = (if (Build.VERSION.SDK_INT >= 30) done.get(CaptureResult.CONTROL_ZOOM_RATIO) else null) ?: zoom
                    if (at > 0f && at != this@Webcam.zoom) this@Webcam.zoom = at
                }
            }, handler)
        } catch (e: Exception) {
            failed("la cámara se ha parado: $e")
        }
    }

    private fun rate(o: Order): Range<Int> {
        val all = manager.getCameraCharacteristics(o.camera).get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES).orEmpty()
        return all.filter { it.upper == o.fps }.maxByOrNull { it.lower } ?: all.maxBy { it.upper }
    }

    private fun encoder(o: Order, now: Int): MediaCodec {
        fun format(plain: Boolean) = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, o.w, o.h).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, o.bitrate)
            setInteger(MediaFormat.KEY_FRAME_RATE, o.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            if (!plain) {
                // Que cada imagen salga en cuanto entra.
                setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline)
                setInteger(MediaFormat.KEY_LEVEL, MediaCodecInfo.CodecProfileLevel.AVCLevel42)
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                setInteger(MediaFormat.KEY_LATENCY, 1)
                if (Build.VERSION.SDK_INT >= 29) setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            }
        }

        fun make(plain: Boolean): MediaCodec {
            val c = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            try {
                c.setCallback(object : MediaCodec.Callback() {
                    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit

                    override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                        val data = try {
                            ByteArray(info.size).also { b ->
                                codec.getOutputBuffer(index)?.apply { position(info.offset) }?.get(b)
                                codec.releaseOutputBuffer(index, false)
                            }
                        } catch (_: IllegalStateException) {
                            return // se está cerrando
                        }
                        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                            config(data)
                        } else if (data.isNotEmpty()) {
                            frame(info.presentationTimeUs, info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0, data)
                        }
                    }

                    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit

                    override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
                        handler.post { if (!closed && now == round) failed("el vídeo se ha parado: $e") }
                    }
                }, Handler(coding.looper))
                c.configure(format(plain), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                into = c.createInputSurface()
                c.start()
                return c
            } catch (e: Exception) {
                c.release()
                throw e
            }
        }
        return runCatching { make(false) }.getOrElse { make(true) }
    }

    companion object {
        /** La primera de cada lado: es la principal, y las otras lentes salen con el zoom. */
        fun eyes(ctx: Context): List<Eye> {
            val manager = ctx.getSystemService(CameraManager::class.java)
            return manager.cameraIdList.mapNotNull { id -> runCatching { eye(manager, id) }.getOrNull() }.distinctBy { it.front }
        }

        private fun eye(manager: CameraManager, id: String): Eye? {
            val c = manager.getCameraCharacteristics(id)
            val front = c.get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_FRONT
            val map = c.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return null
            val sizes = map.getOutputSizes(SurfaceTexture::class.java)?.map { it.width to it.height }.orEmpty()
            if (sizes.isEmpty()) return null
            val tops = c.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES).orEmpty().map { it.upper }
            val zoom = if (Build.VERSION.SDK_INT >= 30) c.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)?.let { it.lower to it.upper } else null
            val most = c.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1f
            return Eye(
                id, front, listOf(30, 60).filter { it in tops }.ifEmpty { listOf(30) }, zoom ?: (1f to most), sizes,
                c.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90, c.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true,
            )
        }
    }
}
