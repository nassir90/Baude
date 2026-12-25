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

/** One foreground microphone, owned by a call or a single dictation target.
 * Never put the draft or recognized words on the lock screen. */
class VoiceService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // The system can deliver an earlier start or Stop after a handoff.
        if (intent?.getIntExtra("session", -1) != session) {
            if (Voice.call == null && Dictating.now == null) stopSelfResult(startId)
            return START_NOT_STICKY
        }
        if (intent.action == STOP) {
            Dictating.cancel()
            Voice.stop()
            stopSelf()
            return START_NOT_STICKY
        }
        val show = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
        val stop = Intent(this, VoiceService::class.java).setAction(STOP).putExtra("session", session)
        val chat = intent.getStringExtra("chat").orEmpty()
        val host = intent.getStringExtra("host")
        val n = NotificationCompat.Builder(this, channel())
            .setSmallIcon(R.drawable.ic_baude)
            .setContentTitle(if (host == null) chat else Wording.Voice.onTitle(chat = chat))
            .setContentText(if (host != null) Wording.Voice.onBody(host = host)
                else if (intent.getBooleanExtra("paused", false)) Wording.Speech.paused else Wording.Speech.dictating)
            .setContentIntent(PendingIntent.getActivity(this, 4, show, PendingIntent.FLAG_IMMUTABLE))
            .addAction(0, if (host == null) Wording.Speech.stop else Wording.Voice.stopTip,
                PendingIntent.getService(this, session, stop, PendingIntent.FLAG_IMMUTABLE))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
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
            nm.createNotificationChannel(android.app.NotificationChannel(CHANNEL, Wording.Deps.voice,
                android.app.NotificationManager.IMPORTANCE_LOW))
        return CHANNEL
    }

    companion object {
        private const val CHANNEL = "voice"
        private const val STOP = "dev.baude.android.VOICE_STOP"

        private var session = 0

        internal fun dictate(ctx: Context, target: VoiceInput, paused: Boolean) =
            keep(ctx, target.title, null, paused)

        fun keep(ctx: Context, chat: String, host: String?, paused: Boolean = false) {
            session++
            try {
                ctx.startForegroundService(Intent(ctx, VoiceService::class.java)
                    .putExtra("session", session).putExtra("chat", chat).putExtra("host", host).putExtra("paused", paused))
            } catch (_: Exception) { // Android may only allow foreground use here.
            }
        }

        fun drop(ctx: Context) {
            session++
            ctx.stopService(Intent(ctx, VoiceService::class.java))
        }
    }
}
