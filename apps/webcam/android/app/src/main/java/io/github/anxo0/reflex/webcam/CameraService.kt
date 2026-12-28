package io.github.anxo0.reflex.webcam

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build

/** Mantiene la cámara en marcha aunque se cambie de app o se apague la pantalla. */
class CameraService : Service() {
    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val channel = NotificationChannel("camara", t("Cámara en marcha", "Camera running"), NotificationManager.IMPORTANCE_LOW)
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val name = intent?.getStringExtra("pc").orEmpty()
        val note = Notification.Builder(this, "camara")
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(t("Este móvil es la cámara de $name", "This phone is the camera of $name"))
            .setContentText(t("Toca para abrir Reflex Webcam", "Tap to open Reflex Webcam"))
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= 30) startForeground(1, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA) else startForeground(1, note)
        return START_NOT_STICKY
    }

    /** Se ha quitado la app de la lista de recientes. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        Engine.quit()
        stopSelf()
    }

    companion object {
        fun start(ctx: Context, pc: String) = ctx.startForegroundService(Intent(ctx, CameraService::class.java).putExtra("pc", pc))

        fun stop(ctx: Context) { ctx.stopService(Intent(ctx, CameraService::class.java)) }
    }
}
