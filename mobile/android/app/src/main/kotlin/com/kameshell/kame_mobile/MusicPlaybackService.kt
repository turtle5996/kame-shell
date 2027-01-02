package com.kameshell.kame_mobile

import android.app.Notification
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/**
 * Keeps the process, network, and playback timer alive while music plays in the
 * background so advancing to the next track succeeds when the screen is off.
 *
 * Everything here runs on the main thread.
 */
class MusicPlaybackService : Service() {

    companion object {
        const val NOTIFICATION_ID = 4723

        private var instance: MusicPlaybackService? = null
        private var active = false
        private var pendingNotification: Notification? = null

        val isRunning: Boolean
            get() = instance != null

        fun start(context: Context, notification: Notification): Boolean {
            active = true
            pendingNotification = notification
            if (instance != null) {
                return try {
                    instance?.promote(notification)
                    true
                } catch (_: Exception) {
                    false
                }
            }
            return try {
                ContextCompat.startForegroundService(
                    context,
                    Intent(context, MusicPlaybackService::class.java),
                )
                true
            } catch (e: Exception) {
                android.util.Log.w("MusicPlaybackService", "Could not start service", e)
                false
            }
        }

        fun stop() {
            active = false
            pendingNotification = null
            instance?.shutDown()
        }
    }

    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val notification = pendingNotification
        if (notification == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        try {
            promote(notification)
        } catch (e: Exception) {
            android.util.Log.w("MusicPlaybackService", "Could not enter the foreground", e)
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
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kame-shell:music-playback")
                .apply {
                    setReferenceCounted(false)
                    acquire()
                }
        }
        return START_NOT_STICKY
    }

    private fun promote(notification: Notification) {
        ServiceCompat.startForeground(
            this,
            NOTIFICATION_ID,
            notification,
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            } else {
                0
            },
        )
    }

    private fun shutDown() {
        releaseWakeLock()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
        if (instance === this) instance = null
    }

    private fun releaseWakeLock() {
        try {
            wakeLock?.let { if (it.isHeld) it.release() }
        } catch (_: Exception) {
        }
        wakeLock = null
    }

    override fun onDestroy() {
        releaseWakeLock()
        if (instance === this) instance = null
        super.onDestroy()
    }
}
