package dev.baude.android

import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/** Kept running while voice is on (Voice.call), so the microphone goes on with the screen locked or the app out of
 * sight (Android cuts a backgrounded app's microphone otherwise): a quiet notification says so, its chat and the host
 * it goes through, with Stop. */
class VoiceService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) {
            Mesh.post { Voice.stop() }
            stopSelf()
            return START_NOT_STICKY
        }
        val show = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
        val stop = Intent(this, VoiceService::class.java).setAction(STOP)
        val n = NotificationCompat.Builder(this, channel())
            .setSmallIcon(R.drawable.ic_baude)
            .setContentTitle(Wording.Voice.onTitle(chat = intent?.getStringExtra("chat").orEmpty()))
            .setContentText(Wording.Voice.onBody(host = intent?.getStringExtra("host").orEmpty()))
            .setContentIntent(PendingIntent.getActivity(this, 4, show, PendingIntent.FLAG_IMMUTABLE))
            .addAction(0, Wording.Voice.stopTip, PendingIntent.getService(this, 5, stop, PendingIntent.FLAG_IMMUTABLE or
                PendingIntent.FLAG_UPDATE_CURRENT))
            .setOngoing(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .build()
        try {
            ServiceCompat.startForeground(this, 4, n,
                if (Build.VERSION.SDK_INT >= 30) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0)
        } catch (_: Exception) { // (Android won't have it now: the app gone behind meanwhile, or the microphone taken
            stopSelf()           // back; voice goes on while the app's in front)
        }
        return START_NOT_STICKY
    }

    /** Voice's own channel: low (no sound), but seen on the lock screen, its Stop with it. */
    private fun channel(): String {
        val nm = getSystemService(android.app.NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL) == null)
            nm.createNotificationChannel(android.app.NotificationChannel(CHANNEL, Wording.Voice.through,
                android.app.NotificationManager.IMPORTANCE_LOW))
        return CHANNEL
    }

    companion object {
        private const val CHANNEL = "voice"
        private const val STOP = "dev.baude.android.VOICE_STOP"

        /** As a call starts (the app in front: Android lets a microphone service start only then). */
        fun keep(ctx: Context, chat: String, host: String) {
            try {
                ctx.startForegroundService(Intent(ctx, VoiceService::class.java).putExtra("chat", chat).putExtra("host", host))
            } catch (_: Exception) { // (not allowed now: voice goes on while the app's in front)
            }
        }

        fun drop(ctx: Context) = ctx.stopService(Intent(ctx, VoiceService::class.java))
    }
}
