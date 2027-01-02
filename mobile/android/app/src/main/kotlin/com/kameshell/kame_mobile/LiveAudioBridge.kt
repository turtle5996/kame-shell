package com.kameshell.kame_mobile

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AutomaticGainControl
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.min
import kotlin.math.sqrt

class LiveAudioBridge(
    private val activity: Activity,
    messenger: BinaryMessenger,
) : MethodChannel.MethodCallHandler, EventChannel.StreamHandler {

    companion object {
        private const val METHOD_CHANNEL = "com.kameshell.kame_mobile/live_audio"
        private const val EVENT_CHANNEL = "com.kameshell.kame_mobile/live_audio_mic"
        private const val PERMISSION_REQUEST_CODE = 4721
        private const val DEFAULT_INPUT_RATE = 16000
        private const val DEFAULT_OUTPUT_RATE = 24000
    }

    private data class PcmChunk(val data: ByteArray, val sampleRate: Int, val generation: Int)
    private data class AudioFileItem(val data: ByteArray, val mimeType: String, val generation: Int)

    private val mainHandler = Handler(Looper.getMainLooper())
    private val audioManager = activity.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val methodChannel = MethodChannel(messenger, METHOD_CHANNEL)
    private val eventChannel = EventChannel(messenger, EVENT_CHANNEL)

    @Volatile
    private var eventSink: EventChannel.EventSink? = null
    private var pendingPermissionResult: MethodChannel.Result? = null

    private val running = AtomicBoolean(false)
    @Volatile private var userOutputVolume = 1f
    @Volatile private var outputMuted = false
    private val effectiveOutputVolume: Float
        get() = if (outputMuted) 0f else userOutputVolume
    private val trackOutputVolume: Float
        get() = min(1f, effectiveOutputVolume)
    private val muted = AtomicBoolean(false)
    private val playbackGeneration = AtomicInteger(0)

    /** Only the API 26+ request needs to be kept to give the focus back. */
    private var focusRequest: AudioFocusRequest? = null
    private var hasAudioFocus = false
    // A short loss (a notification sound) must not end or pause a call.
    private val focusListener = AudioManager.OnAudioFocusChangeListener { }

    @Volatile
    private var output: AudioDeviceInfo? = null
    /** Communication mode is what makes phones cancel the echo of their own speaker. */
    @Volatile
    private var communicationMode = false
    private val devicesChanged = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) {
            if (running.get()) updateCommunicationMode()
        }

        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) {
            if (running.get() && removed.any { it.id == output?.id }) {
                route(null)
                emitControl("output_reset")
            } else if (running.get()) {
                updateCommunicationMode()
            }
        }
    }

    private var inputSampleRate = DEFAULT_INPUT_RATE
    private var outputSampleRate = DEFAULT_OUTPUT_RATE

    @Volatile
    private var audioRecord: AudioRecord? = null
    private var echoCanceler: AcousticEchoCanceler? = null
    private var noiseSuppressor: NoiseSuppressor? = null
    private var automaticGainControl: AutomaticGainControl? = null
    private var captureThread: Thread? = null

    private val pcmQueue = LinkedBlockingQueue<PcmChunk>()
    private var playbackThread: Thread? = null
    private val trackLock = Any()
    private var audioTrack: AudioTrack? = null
    private var audioTrackSampleRate = 0

    private val fileLock = Any()
    private val fileQueue = ArrayDeque<AudioFileItem>()
    private var mediaPlayer: MediaPlayer? = null
    private var currentTempFile: File? = null
    private var isPlayingFile = false

    init {
        methodChannel.setMethodCallHandler(this)
        eventChannel.setStreamHandler(this)
    }

    fun dispose() {
        stopInternal()
        pendingPermissionResult?.error("disposed", "Activity destroyed before permission result", null)
        pendingPermissionResult = null
        methodChannel.setMethodCallHandler(null)
        eventChannel.setStreamHandler(null)
        eventSink = null
    }

    override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
        eventSink = events
    }

    override fun onCancel(arguments: Any?) {
        eventSink = null
    }

    fun onRequestPermissionsResult(requestCode: Int, grantResults: IntArray): Boolean {
        if (requestCode != PERMISSION_REQUEST_CODE) return false
        val granted = grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED
        pendingPermissionResult?.success(granted)
        pendingPermissionResult = null
        return true
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "requestPermission" -> handleRequestPermission(result)
            "start" -> {
                val inRate = call.argument<Int>("inputSampleRate") ?: DEFAULT_INPUT_RATE
                val outRate = call.argument<Int>("outputSampleRate") ?: DEFAULT_OUTPUT_RATE
                try {
                    startInternal(inRate, outRate)
                    result.success(null)
                } catch (e: Exception) {
                    stopInternal()
                    result.error("audio_start_failed", e.message ?: "Failed to start audio", null)
                }
            }
            "playPcm" -> {
                val data = call.argument<ByteArray>("data")
                val sampleRate = call.argument<Int>("sampleRate") ?: outputSampleRate
                if (data != null && data.isNotEmpty() && running.get()) {
                    pcmQueue.offer(PcmChunk(data, sampleRate, playbackGeneration.get()))
                }
                result.success(null)
            }
            "playAudioFile" -> {
                val data = call.argument<ByteArray>("data")
                val mimeType = call.argument<String>("mimeType") ?: "audio/mpeg"
                if (data != null && data.isNotEmpty() && running.get()) {
                    enqueueAudioFile(data, mimeType)
                }
                result.success(null)
            }
            "clearPlayback" -> {
                clearPlaybackInternal()
                result.success(null)
            }
            "setMuted" -> {
                val isMuted = call.arguments as? Boolean ?: false
                muted.set(isMuted)
                if (running.get()) LiveCallForegroundService.setMuted(isMuted)
                result.success(null)
            }
            "setOutputVolume" -> {
                val volume = (call.arguments as? Number)?.toFloat() ?: 1f
                userOutputVolume = volume.coerceIn(0f, 2f)
                val v = trackOutputVolume
                synchronized(trackLock) { audioTrack?.setVolume(v) }
                synchronized(fileLock) { mediaPlayer?.setVolume(v, v) }
                result.success(null)
            }
            "listOutputs" -> result.success(outputs().map { device ->
                mapOf("id" to device.id, "label" to label(device))
            })
            "selectOutput" -> {
                val id = call.arguments as? Int ?: 0
                val device = outputs().firstOrNull { it.id == id }
                result.success(running.get() && (id == 0 || device != null) && route(device))
            }
            "stop" -> {
                stopInternal()
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    private fun handleRequestPermission(result: MethodChannel.Result) {
        val hasPermission = ContextCompat.checkSelfPermission(
            activity,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        if (hasPermission) {
            result.success(true)
            return
        }
        pendingPermissionResult?.success(false)
        pendingPermissionResult = result
        ActivityCompat.requestPermissions(
            activity,
            arrayOf(Manifest.permission.RECORD_AUDIO),
            PERMISSION_REQUEST_CODE,
        )
    }

    private fun startInternal(inRate: Int, outRate: Int) {
        stopInternal()

        val hasPermission = ContextCompat.checkSelfPermission(
            activity,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        if (!hasPermission) {
            throw SecurityException("RECORD_AUDIO permission not granted")
        }

        inputSampleRate = inRate
        outputSampleRate = outRate
        muted.set(false)

        // Without it Android silences the microphone once the app is in the background.
        LiveCallForegroundService.start(activity, ::emitControl)
        requestAudioFocus()

        updateCommunicationMode()
        audioManager.registerAudioDeviceCallback(devicesChanged, mainHandler)

        val minBuf = AudioRecord.getMinBufferSize(
            inputSampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            throw IllegalStateException("AudioRecord unsupported for sample rate $inputSampleRate")
        }
        val chunkBytes = (inputSampleRate / 10) * 2 // 100ms of 16-bit mono PCM (3200 bytes at 16kHz)
        val recordBufSize = maxOf(minBuf * 2, chunkBytes * 2)

        val record = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION,
            inputSampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
            recordBufSize,
        )
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            throw IllegalStateException("Failed to initialize AudioRecord")
        }

        val sessionId = record.audioSessionId
        if (AcousticEchoCanceler.isAvailable()) {
            echoCanceler = AcousticEchoCanceler.create(sessionId)?.apply { enabled = true }
        }
        if (NoiseSuppressor.isAvailable()) {
            noiseSuppressor = NoiseSuppressor.create(sessionId)?.apply { enabled = true }
        }
        if (AutomaticGainControl.isAvailable()) {
            automaticGainControl = AutomaticGainControl.create(sessionId)?.apply { enabled = true }
        }

        audioRecord = record
        running.set(true)
        playbackGeneration.incrementAndGet()

        ensureAudioTrack(outputSampleRate)
        record.startRecording()
        if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
            throw IllegalStateException("마이크를 사용할 수 없습니다. 다른 앱이 사용 중인지 확인해 주세요.")
        }

        captureThread = Thread({ captureLoop(record, chunkBytes) }, "kame-live-capture").apply {
            isDaemon = true
            start()
        }
        playbackThread = Thread({ playbackLoop() }, "kame-live-playback").apply {
            isDaemon = true
            start()
        }
    }

    private fun captureLoop(record: AudioRecord, chunkBytes: Int) {
        val chunk = ByteArray(chunkBytes)
        val readBuf = ByteArray(min(chunkBytes, 1024))
        var offset = 0

        // A thread that outlives its call must not report errors to the next one.
        fun isCurrent() = running.get() && audioRecord === record
        try {
            while (isCurrent()) {
                val read = record.read(readBuf, 0, min(readBuf.size, chunkBytes - offset))
                if (read > 0) {
                    System.arraycopy(readBuf, 0, chunk, offset, read)
                    offset += read
                    if (offset >= chunkBytes) {
                        val isMuted = muted.get()
                        val payload = if (isMuted) ByteArray(chunkBytes) else chunk.copyOf()
                        val level = if (isMuted) 0.0 else computeLevel(payload)
                        emitEvent(mapOf("type" to "mic", "pcm" to payload, "level" to level))
                        offset = 0
                    }
                } else if (read < 0) {
                    if (isCurrent()) {
                        emitEvent(mapOf("type" to "error", "message" to "AudioRecord read error: $read"))
                    }
                    break
                }
            }
        } catch (e: Exception) {
            if (isCurrent()) {
                emitEvent(mapOf("type" to "error", "message" to (e.message ?: "Microphone capture failed")))
            }
        }
    }

    private fun ensureAudioTrack(sampleRate: Int): AudioTrack? {
        synchronized(trackLock) {
            val current = audioTrack
            if (current != null && audioTrackSampleRate == sampleRate && current.state == AudioTrack.STATE_INITIALIZED) {
                if (current.playState != AudioTrack.PLAYSTATE_PLAYING) {
                    try {
                        current.play()
                    } catch (_: Exception) {
                    }
                }
                return current
            }
            releaseAudioTrackLocked()

            val minBuf = AudioTrack.getMinBufferSize(
                sampleRate,
                AudioFormat.CHANNEL_OUT_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            if (minBuf <= 0) return null
            val bufferSize = maxOf(minBuf * 2, (sampleRate / 5) * 2)
            val track = AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(voiceUsage())
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build(),
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(sampleRate)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                        .build(),
                )
                .setBufferSizeInBytes(bufferSize)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build()
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                return null
            }
            track.setPreferredDevice(output)
            track.setVolume(trackOutputVolume)
            track.play()
            audioTrack = track
            audioTrackSampleRate = sampleRate
            return track
        }
    }

    private fun releaseAudioTrackLocked() {
        val track = audioTrack ?: return
        audioTrack = null
        audioTrackSampleRate = 0
        try {
            track.pause()
            track.flush()
            track.stop()
        } catch (_: Exception) {
        }
        try {
            track.release()
        } catch (_: Exception) {
        }
    }

    private fun playbackLoop() {
        try {
            while (running.get()) {
                val chunk = pcmQueue.poll(100, TimeUnit.MILLISECONDS) ?: continue
                if (chunk.generation != playbackGeneration.get()) continue
                val track = ensureAudioTrack(chunk.sampleRate) ?: continue
                val gain = effectiveOutputVolume
                val pcmData = if (gain > 1.001f) applyPcmGain(chunk.data, gain) else chunk.data
                var written = 0
                while (running.get() && chunk.generation == playbackGeneration.get() && written < pcmData.size) {
                    val activeTrack = synchronized(trackLock) { audioTrack }
                    if (activeTrack !== track) break
                    val res = try {
                        track.write(pcmData, written, pcmData.size - written)
                    } catch (_: Exception) {
                        break
                    }
                    if (res <= 0) break
                    written += res
                }
            }
        } catch (_: InterruptedException) {
            // Normal shutdown.
        }
    }

    private fun enqueueAudioFile(data: ByteArray, mimeType: String) {
        val gen = playbackGeneration.get()
        synchronized(fileLock) {
            fileQueue.addLast(AudioFileItem(data, mimeType, gen))
            if (!isPlayingFile) {
                playNextFileLocked()
            }
        }
    }

    private fun playNextFileLocked() {
        while (fileQueue.isNotEmpty()) {
            val item = fileQueue.removeFirst()
            if (item.generation != playbackGeneration.get() || !running.get()) {
                continue
            }
            val ext = extensionForMime(item.mimeType)
            val tempFile = try {
                File.createTempFile("kame_tts_", ext, activity.cacheDir).apply {
                    writeBytes(item.data)
                }
            } catch (e: Exception) {
                emitEvent(mapOf("type" to "error", "message" to "Failed to buffer speech audio: ${e.message}"))
                continue
            }
            releaseMediaPlayerLocked()
            currentTempFile = tempFile
            isPlayingFile = true

            try {
                val player = MediaPlayer().apply {
                    setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(voiceUsage())
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                            .build(),
                    )
                    // MediaPlayer only implements AudioRouting from API 28.
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) setPreferredDevice(output)
                    setDataSource(tempFile.absolutePath)
                    setOnCompletionListener {
                        synchronized(fileLock) {
                            releaseMediaPlayerLocked()
                            isPlayingFile = false
                            playNextFileLocked()
                        }
                    }
                    setOnErrorListener { _, _, _ ->
                        synchronized(fileLock) {
                            releaseMediaPlayerLocked()
                            isPlayingFile = false
                            playNextFileLocked()
                        }
                        true
                    }
                    prepareAsync()
                    setOnPreparedListener { mp ->
                        if (running.get() && item.generation == playbackGeneration.get()) {
                            val v = trackOutputVolume
                            mp.setVolume(v, v)
                            mp.start()
                        } else {
                            synchronized(fileLock) {
                                releaseMediaPlayerLocked()
                                isPlayingFile = false
                            }
                        }
                    }
                }
                mediaPlayer = player
                return
            } catch (e: Exception) {
                releaseMediaPlayerLocked()
                isPlayingFile = false
                emitEvent(mapOf("type" to "error", "message" to "Speech playback failed: ${e.message}"))
            }
        }
        isPlayingFile = false
    }

    private fun releaseMediaPlayerLocked() {
        val player = mediaPlayer
        mediaPlayer = null
        if (player != null) {
            try {
                player.stop()
            } catch (_: Exception) {
            }
            try {
                player.reset()
                player.release()
            } catch (_: Exception) {
            }
        }
        currentTempFile?.let { file ->
            try {
                file.delete()
            } catch (_: Exception) {
            }
        }
        currentTempFile = null
    }

    private fun clearPlaybackInternal() {
        playbackGeneration.incrementAndGet()
        pcmQueue.clear()
        synchronized(trackLock) {
            audioTrack?.let { track ->
                try {
                    track.pause()
                    track.flush()
                    if (running.get()) {
                        track.play()
                    }
                } catch (_: Exception) {
                }
            }
        }
        synchronized(fileLock) {
            fileQueue.clear()
            releaseMediaPlayerLocked()
            isPlayingFile = false
        }
    }

    private fun label(device: AudioDeviceInfo): String? = when (device.type) {
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "스피커"
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "수화기"
        AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> "유선 이어폰"
        AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE -> "USB · ${device.productName}"
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLE_HEADSET,
        AudioDeviceInfo.TYPE_BLE_SPEAKER, AudioDeviceInfo.TYPE_HEARING_AID -> "블루투스 · ${device.productName}"
        else -> null
    }

    private fun outputs() = audioManager.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
        .filter { label(it) != null }

    private fun route(device: AudioDeviceInfo?): Boolean {
        synchronized(trackLock) {
            if (audioTrack?.setPreferredDevice(device) == false) return false
            synchronized(fileLock) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
                    mediaPlayer?.setPreferredDevice(device) == false
                ) {
                    audioTrack?.setPreferredDevice(output)
                    return false
                }
                output = device
            }
        }
        updateCommunicationMode()
        return true
    }

    private fun voiceUsage() =
        if (communicationMode) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_MEDIA

    private fun isBuiltIn(device: AudioDeviceInfo) =
        device.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER ||
            device.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE

    /**
     * Uses communication mode only while the call is heard from the phone itself. With
     * headphones there is no echo, and the mode could force Bluetooth from A2DP to SCO,
     * even for other players.
     */
    private fun updateCommunicationMode() {
        val selected = output
        val builtIn = if (selected != null) isBuiltIn(selected) else outputs().all(::isBuiltIn)
        if (!builtIn) {
            leaveCommunicationMode()
            return
        }
        val type = selected?.type ?: AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
        audioManager.mode = AudioManager.MODE_IN_COMMUNICATION
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            audioManager.availableCommunicationDevices.firstOrNull { it.type == type }
                ?.let { audioManager.setCommunicationDevice(it) }
        } else {
            @Suppress("DEPRECATION")
            audioManager.isSpeakerphoneOn = type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
        }
        setVoiceUsage(communication = true)
    }

    private fun leaveCommunicationMode() {
        if (!communicationMode) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            audioManager.clearCommunicationDevice()
        } else {
            @Suppress("DEPRECATION")
            audioManager.isSpeakerphoneOn = false
        }
        audioManager.mode = AudioManager.MODE_NORMAL
        setVoiceUsage(communication = false)
    }

    /** The usage of a track is fixed, so the next chunk of speech opens a new one. */
    private fun setVoiceUsage(communication: Boolean) {
        synchronized(trackLock) {
            if (communicationMode == communication) return
            communicationMode = communication
            releaseAudioTrackLocked()
        }
    }

    private fun requestAudioFocus() {
        val result = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build(),
                )
                .setOnAudioFocusChangeListener(focusListener, mainHandler)
                .build()
            focusRequest = request
            audioManager.requestAudioFocus(request)
        } else {
            @Suppress("DEPRECATION")
            audioManager.requestAudioFocus(
                focusListener,
                AudioManager.STREAM_MUSIC,
                AudioManager.AUDIOFOCUS_GAIN_TRANSIENT,
            )
        }
        hasAudioFocus = result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
    }

    private fun abandonAudioFocus() {
        val request = focusRequest
        focusRequest = null
        if (!hasAudioFocus) return
        hasAudioFocus = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            request?.let { audioManager.abandonAudioFocusRequest(it) }
        } else {
            @Suppress("DEPRECATION")
            audioManager.abandonAudioFocus(focusListener)
        }
    }

    private fun stopInternal() {
        LiveCallForegroundService.stop()
        outputMuted = false
        abandonAudioFocus()
        running.set(false)
        muted.set(false)
        playbackGeneration.incrementAndGet()
        pcmQueue.clear()

        val record = audioRecord
        audioRecord = null
        if (record != null) {
            try {
                record.stop()
            } catch (_: Exception) {
            }
        }

        captureThread?.interrupt()
        captureThread = null
        playbackThread?.interrupt()
        playbackThread = null

        echoCanceler?.release()
        echoCanceler = null
        noiseSuppressor?.release()
        noiseSuppressor = null
        automaticGainControl?.release()
        automaticGainControl = null

        record?.release()

        synchronized(trackLock) {
            releaseAudioTrackLocked()
        }
        synchronized(fileLock) {
            fileQueue.clear()
            releaseMediaPlayerLocked()
            isPlayingFile = false
        }

        audioManager.unregisterAudioDeviceCallback(devicesChanged)
        output = null
        leaveCommunicationMode()
    }

    private fun computeLevel(pcm: ByteArray): Double {
        val sampleCount = pcm.size / 2
        if (sampleCount == 0) return 0.0
        var sumSq = 0.0
        var i = 0
        while (i + 1 < pcm.size) {
            val lo = pcm[i].toInt() and 0xFF
            val hi = pcm[i + 1].toInt()
            val sample = ((hi shl 8) or lo).toShort()
            val normalized = sample / 32768.0
            sumSq += normalized * normalized
            i += 2
        }
        val rms = sqrt(sumSq / sampleCount)
        return min(1.0, rms * 5.0)
    }

    private fun extensionForMime(mimeType: String): String {
        val lower = mimeType.lowercase()
        return when {
            lower.contains("wav") -> ".wav"
            lower.contains("ogg") -> ".ogg"
            lower.contains("opus") -> ".opus"
            lower.contains("aac") || lower.contains("mp4") || lower.contains("m4a") -> ".m4a"
            lower.contains("flac") -> ".flac"
            lower.contains("webm") -> ".webm"
            else -> ".mp3"
        }
    }

    private fun applyPcmGain(pcm: ByteArray, gain: Float): ByteArray {
        val out = pcm.copyOf()
        var i = 0
        while (i + 1 < out.size) {
            val lo = out[i].toInt() and 0xFF
            val hi = out[i + 1].toInt()
            val sample = ((hi shl 8) or lo).toShort()
            val scaled = (sample * gain).toInt().coerceIn(-32768, 32767)
            out[i] = (scaled and 0xFF).toByte()
            out[i + 1] = ((scaled shr 8) and 0xFF).toByte()
            i += 2
        }
        return out
    }

    // Only attenuate call playback. Keep the selected device and music volume intact.
    fun emitControl(action: String) {
        if (action == LiveCallForegroundService.CONTROL_TOGGLE_OUTPUT) {
            outputMuted = !outputMuted
            val v = trackOutputVolume
            synchronized(trackLock) { audioTrack?.setVolume(v) }
            synchronized(fileLock) { mediaPlayer?.setVolume(v, v) }
            LiveCallForegroundService.setOutputMuted(outputMuted)
            return
        }
        if (eventSink == null && action == LiveCallForegroundService.CONTROL_END_CALL) {
            stopInternal()
            return
        }
        emitEvent(mapOf("type" to "control", "action" to action))
    }

    private fun emitEvent(event: Map<String, Any>) {
        mainHandler.post {
            eventSink?.success(event)
        }
    }
}
