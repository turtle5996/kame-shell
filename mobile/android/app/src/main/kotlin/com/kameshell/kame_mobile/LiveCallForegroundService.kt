package com.kameshell.kame_mobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/**
 * Keeps the microphone and the process alive while a live call is in the background, and
 * shows the call in the notification shade. The audio itself is run by [LiveAudioBridge].
 *
 * Everything here runs on the main thread.
 */
class LiveCallForegroundService : Service() {

    companion object {
        const val EXTRA_OPEN_LIVE_CALL = "open_live_call"
        const val CONTROL_TOGGLE_MUTE = "toggle_mute"
        const val CONTROL_TOGGLE_OUTPUT = "toggle_output"
        const val CONTROL_END_CALL = "end_call"
        const val CONTROL_OPEN_CALL_UI = "open_call_ui"

        private const val CHANNEL_ID = "kame_live_call"
        private const val NOTIFICATION_ID = 4722

        private var instance: LiveCallForegroundService? = null
        private var onControl: ((String) -> Unit)? = null
        private var active = false
        private var muted = false
        private var outputMuted = false
        private var startedAt = 0L

        /** Must be called while the app is visible, or Android refuses the microphone. */
        fun start(context: Context, onControl: (String) -> Unit) {
            this.onControl = onControl
            active = true
            muted = false
            outputMuted = false
            startedAt = System.currentTimeMillis()
            ContextCompat.startForegroundService(
                context,
                Intent(context, LiveCallForegroundService::class.java),
            )
        }

        fun setOutputMuted(value: Boolean) {
            outputMuted = value
            instance?.refreshNotification()
        }

        fun setMuted(value: Boolean) {
            muted = value
            instance?.refreshNotification()
        }

        /**
         * A service that was requested but is not running yet stops itself in [onStartCommand]:
         * Android crashes an app that takes such a request back before `startForeground`.
         */
        fun stop() {
            active = false
            onControl = null
            instance?.shutDown()
        }
    }

    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (val action = intent?.action) {
            CONTROL_TOGGLE_MUTE, CONTROL_TOGGLE_OUTPUT, CONTROL_END_CALL -> {
                if (active) onControl?.invoke(action) else stopSelf()
                return START_NOT_STICKY
            }
        }

        try {
            createChannel()
            ServiceCompat.startForeground(
                this,
                NOTIFICATION_ID,
                buildNotification(),
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                } else {
                    0
                },
            )
        } catch (e: Exception) {
            // The call still works while the app is open.
            android.util.Log.w("LiveCallService", "Could not enter the foreground", e)
            stopSelf()
            return START_NOT_STICKY
        }

        instance = this
        if (!active) {
            shutDown()
            return START_NOT_STICKY
        }
        if (wakeLock == null) {
            wakeLock = (getSystemService(Context.POWER_SERVICE) as PowerManager)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kame-shell:live-call")
                .apply { acquire() }
        }
        return START_NOT_STICKY
    }

    /** The app was swiped away, which hangs up. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        onControl?.invoke(CONTROL_END_CALL)
        shutDown()
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        releaseWakeLock()
        if (instance === this) instance = null
        super.onDestroy()
    }

    private fun shutDown() {
        if (instance === this) instance = null
        releaseWakeLock()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun releaseWakeLock() {
        wakeLock?.let { if (it.isHeld) it.release() }
        wakeLock = null
    }

    private fun refreshNotification() {
        notificationManager().notify(NOTIFICATION_ID, buildNotification())
    }

    private fun notificationManager() =
        getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val channel = NotificationChannel(CHANNEL_ID, "라이브 통화", NotificationManager.IMPORTANCE_LOW).apply {
            description = "진행 중인 라이브 통화 표시"
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
        }
        notificationManager().createNotificationChannel(channel)
    }

    @Suppress("DEPRECATION") // stat_sys_phone_call has no replacement.
    private fun buildNotification(): Notification {
        val openCall = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java)
                .putExtra(EXTRA_OPEN_LIVE_CALL, true)
                .addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or
                        Intent.FLAG_ACTIVITY_SINGLE_TOP or
                        Intent.FLAG_ACTIVITY_CLEAR_TOP,
                ),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val person = Person.Builder().setName("AI").build()
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_phone_call)
            .setContentTitle(person.name)
            .setStyle(NotificationCompat.CallStyle.forOngoingCall(person, actionIntent(CONTROL_END_CALL)))
            .setContentText(if (muted) "마이크 음소거됨" else "음성 연결됨")
            .setContentIntent(openCall)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setOngoing(true)
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .setWhen(startedAt)
            .setShowWhen(true)
            .setUsesChronometer(true)
            .addAction(
                android.R.drawable.ic_lock_silent_mode,
                if (muted) "음소거 해제" else "음소거",
                actionIntent(CONTROL_TOGGLE_MUTE),
            )
            .addAction(
                android.R.drawable.ic_lock_silent_mode_off,
                if (outputMuted) "통화 소리 켜기" else "통화 소리 끄기",
                actionIntent(CONTROL_TOGGLE_OUTPUT),
            )
            .build()
    }

    private fun actionIntent(action: String): PendingIntent = PendingIntent.getService(
        this,
        0,
        Intent(this, LiveCallForegroundService::class.java).setAction(action),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )
}
