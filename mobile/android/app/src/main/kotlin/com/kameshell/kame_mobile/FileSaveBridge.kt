package com.kameshell.kame_mobile

import android.content.ContentValues
import android.content.Context
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

class FileSaveBridge(private val context: Context, messenger: BinaryMessenger) {
    private val channel = MethodChannel(messenger, "com.kameshell.kame_mobile/files")
    private val executor = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())

    init {
        channel.setMethodCallHandler(::handleCall)
    }

    fun dispose() {
        channel.setMethodCallHandler(null)
        executor.shutdown()
    }

    private fun handleCall(call: MethodCall, result: MethodChannel.Result) {
        if (call.method != "saveToDownloads") {
            result.notImplemented()
            return
        }
        val path = call.argument<String>("path")
        val name = call.argument<String>("name")
        val mimeType = call.argument<String>("mimeType") ?: "application/octet-stream"
        if (path.isNullOrBlank() || name.isNullOrBlank()) {
            result.error("INVALID_ARGS", "File path and name are required.", null)
            return
        }
        executor.execute {
            try {
                val source = File(path)
                require(source.isFile) { "Source file missing" }
                val savedName = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    saveWithMediaStore(source, name, mimeType)
                } else {
                    saveLegacy(source, name)
                }
                mainHandler.post { result.success(mapOf("name" to savedName)) }
            } catch (e: Exception) {
                mainHandler.post { result.error("SAVE_FAILED", e.message, null) }
            }
        }
    }

    private fun saveWithMediaStore(source: File, name: String, mimeType: String): String {
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, mimeType.ifBlank { "application/octet-stream" })
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: error("Could not create Download entry")
        try {
            resolver.openOutputStream(uri)?.use { output ->
                source.inputStream().buffered().use { input ->
                    input.copyTo(output)
                }
            } ?: error("Could not open Download output stream")
            val done = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
            resolver.update(uri, done, null, null)
            return resolver.query(
                uri,
                arrayOf(MediaStore.Downloads.DISPLAY_NAME),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            } ?: name
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
    }

    @Suppress("DEPRECATION")
    private fun saveLegacy(source: File, name: String): String {
        val dir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        if (!dir.exists() && !dir.mkdirs()) {
            error("Could not create Downloads directory")
        }
        var target = File(dir, name)
        if (target.exists()) {
            val dot = name.lastIndexOf('.')
            val stem = if (dot > 0) name.substring(0, dot) else name
            val ext = if (dot > 0) name.substring(dot) else ""
            var index = 1
            while (target.exists()) {
                target = File(dir, "$stem ($index)$ext")
                index++
            }
        }
        source.inputStream().buffered().use { input ->
            target.outputStream().buffered().use { output ->
                input.copyTo(output)
            }
        }
        return target.name
    }
}
