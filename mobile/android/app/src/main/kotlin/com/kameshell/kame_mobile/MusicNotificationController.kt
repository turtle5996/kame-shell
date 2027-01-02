package com.kameshell.kame_mobile

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import android.util.LruCache
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.media.app.NotificationCompat.MediaStyle
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.net.URL
import java.util.concurrent.Executors
import java.util.concurrent.Future

/** Mirrors just_audio. Neither the session nor the buttons own audio routing or focus. */
class MusicNotificationController(private val context: Context, messenger: BinaryMessenger) {
    private companion object {
        const val CHANNEL = "kame_music"
        const val ID = MusicPlaybackService.NOTIFICATION_ID
        const val CONTROL = "com.kameshell.kame_mobile.MUSIC_CONTROL"
    }

    private data class Track(val title: String, val artist: String?, val duration: Long, val art: String?)

    private val channel = MethodChannel(messenger, "kame_shell/music_notification")
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val downloads = Executors.newSingleThreadExecutor()
    private val cache = LruCache<String, Bitmap>(4)
    private var download: Future<*>? = null
    private var session: MediaSessionCompat? = null
    private var track: Track? = null
    private var playing = false

    private fun send(action: String, position: Long? = null) {
        if (session != null) channel.invokeMethod(action, position)
    }

    private val controls = object : MediaSessionCompat.Callback() {
        override fun onPlay() = send("play")
        override fun onPause() = send("pause")
        override fun onSkipToPrevious() = send("prev")
        override fun onSkipToNext() = send("next")
        override fun onStop() = send("stop")
        override fun onSeekTo(pos: Long) = send("seek", pos)
    }

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            intent.getStringExtra("command")?.let { send(it) }
        }
    }

    init {
        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "update" -> update(
                    Track(
                        call.argument<String>("title").orEmpty(),
                        call.argument("artist"),
                        call.argument<Number>("duration")?.toLong() ?: -1L,
                        call.argument("art"),
                    ),
                    call.argument<Boolean>("playing") == true,
                    call.argument<Boolean>("advancing") == true,
                    call.argument<Number>("position")?.toLong() ?: 0L,
                )
                "clear" -> clear()
                else -> return@setMethodCallHandler result.notImplemented()
            }
            result.success(null)
        }
    }

    private fun createSession(): MediaSessionCompat {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, "음악 재생", NotificationManager.IMPORTANCE_LOW).apply {
                    setSound(null, null)
                    enableVibration(false)
                    setShowBadge(false)
                },
            )
        }
        ContextCompat.registerReceiver(context, receiver, IntentFilter(CONTROL), ContextCompat.RECEIVER_NOT_EXPORTED)
        return MediaSessionCompat(context, "KameMusic").apply {
            setCallback(controls, main)
            setSessionActivity(PendingIntent.getActivity(
                context, ID, Intent(context, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP),
                PendingIntent.FLAG_IMMUTABLE,
            ))
            isActive = true
        }
    }

    private fun update(item: Track, play: Boolean, advancing: Boolean, position: Long) {
        val current = session ?: createSession().also { session = it }
        val changed = track != item
        val redraw = changed || playing != play
        val artChanged = track?.art != item.art
        track = item
        playing = play
        val state = when {
            !play -> PlaybackStateCompat.STATE_PAUSED
            advancing -> PlaybackStateCompat.STATE_PLAYING
            else -> PlaybackStateCompat.STATE_BUFFERING
        }
        current.setPlaybackState(PlaybackStateCompat.Builder()
            .setActions(
                PlaybackStateCompat.ACTION_PLAY or PlaybackStateCompat.ACTION_PAUSE or
                    PlaybackStateCompat.ACTION_PLAY_PAUSE or PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS or
                    PlaybackStateCompat.ACTION_SKIP_TO_NEXT or PlaybackStateCompat.ACTION_SEEK_TO or
                    PlaybackStateCompat.ACTION_STOP,
            )
            .setState(state, position, if (advancing) 1f else 0f)
            .build())
        if (redraw) show(item, changed)
        if (artChanged) loadArt(item.art)
    }

    private fun button(command: String) = PendingIntent.getBroadcast(
        context, command.hashCode(),
        Intent(CONTROL).setPackage(context.packageName).putExtra("command", command),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    private fun show(item: Track, metadataChanged: Boolean) {
        val current = session ?: return
        val art = item.art?.let { cache.get(it) }
        if (metadataChanged) {
            current.setMetadata(MediaMetadataCompat.Builder().apply {
                putString(MediaMetadataCompat.METADATA_KEY_TITLE, item.title)
                putString(MediaMetadataCompat.METADATA_KEY_ARTIST, item.artist)
                putLong(MediaMetadataCompat.METADATA_KEY_DURATION, item.duration)
                if (art != null) putBitmap(MediaMetadataCompat.METADATA_KEY_ALBUM_ART, art)
            }.build())
        }
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentIntent(current.controller.sessionActivity)
            .setContentTitle(item.title)
            .setContentText(item.artist)
            .setLargeIcon(art)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setCategory(NotificationCompat.CATEGORY_TRANSPORT)
            .setShowWhen(false)
            .setOngoing(playing)
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .setDeleteIntent(button("stop"))
            .addAction(android.R.drawable.ic_media_previous, "이전 곡", button("prev"))
            .apply {
                if (playing) addAction(android.R.drawable.ic_media_pause, "일시정지", button("pause"))
                else addAction(android.R.drawable.ic_media_play, "재생", button("play"))
            }
            .addAction(android.R.drawable.ic_media_next, "다음 곡", button("next"))
            .addAction(android.R.drawable.ic_menu_close_clear_cancel, "정지", button("stop"))
            .setStyle(MediaStyle().setMediaSession(current.sessionToken).setShowActionsInCompactView(0, 1, 2))
            .build()
        if (playing) {
            if (!MusicPlaybackService.start(context, notification)) {
                manager.notify(ID, notification)
            }
        } else {
            manager.notify(ID, notification)
        }
    }

    private fun loadArt(url: String?) {
        download?.cancel(true)
        if (url == null || cache.get(url) != null) return
        download = downloads.submit {
            val bitmap = try {
                URL(url).openConnection().apply {
                    connectTimeout = 4000
                    readTimeout = 4000
                }.getInputStream().use { BitmapFactory.decodeStream(it) }
            } catch (_: Exception) {
                null
            } ?: return@submit
            main.post {
                val item = track ?: return@post
                if (item.art != url) return@post
                cache.put(url, bitmap)
                show(item, true)
            }
        }
    }

    private fun clear() {
        download?.cancel(true)
        download = null
        track = null
        session?.apply {
            isActive = false
            setCallback(null)
            release()
            context.unregisterReceiver(receiver)
        }
        session = null
        MusicPlaybackService.stop()
        manager.cancel(ID)
    }

    fun dispose() {
        channel.setMethodCallHandler(null)
        clear()
        downloads.shutdownNow()
        cache.evictAll()
    }
}
