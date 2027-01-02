package com.kameshell.kame_mobile

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.Executors

class AppUpdateBridge(private val context: Context, messenger: BinaryMessenger) {
    private val channel = MethodChannel(messenger, "com.kameshell.kame_mobile/update")
    private val verifier = Executors.newSingleThreadExecutor()

    init {
        channel.setMethodCallHandler(::handleCall)
    }

    fun dispose() {
        channel.setMethodCallHandler(null)
        verifier.shutdown()
    }

    @Suppress("DEPRECATION")
    private fun handleCall(call: MethodCall, result: MethodChannel.Result) {
        val manager = context.packageManager
        val packageName = context.packageName
        try {
            when (call.method) {
                "getAppVersion" -> {
                    val info = manager.getPackageInfo(packageName, 0)
                    val code = if (Build.VERSION.SDK_INT >= 28) info.longVersionCode else info.versionCode.toLong()
                    result.success(mapOf("versionName" to info.versionName, "versionCode" to code))
                }
                "canRequestPackageInstalls" ->
                    result.success(Build.VERSION.SDK_INT < 26 || manager.canRequestPackageInstalls())
                "openUnknownSourcesSettings" -> {
                    if (Build.VERSION.SDK_INT >= 26) {
                        context.startActivity(
                            Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        )
                    }
                    result.success(null)
                }
                "verifySha256" -> {
                    val path = requireNotNull(call.argument<String>("path"))
                    val expected = requireNotNull(call.argument<String>("expectedHex"))
                    verifier.execute {
                        try {
                            result.success(verifySha256(File(path), expected))
                        } catch (e: Exception) {
                            result.error("VERIFY_FAILED", e.message, null)
                        }
                    }
                }
                "installApk" -> {
                    val file = File(requireNotNull(call.argument<String>("path")))
                    require(file.isFile) { "APK file missing" }
                    val uri = FileProvider.getUriForFile(context, "$packageName.fileprovider", file)
                    context.startActivity(
                        Intent(Intent.ACTION_VIEW)
                            .setDataAndType(uri, "application/vnd.android.package-archive")
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                    )
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        } catch (e: Exception) {
            result.error("UPDATE_FAILED", e.message, null)
        }
    }

    private fun verifySha256(file: File, expectedHex: String): Boolean {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
            }
        }
        val actual = digest.digest().joinToString("") { "%02x".format(it) }
        return actual.equals(expectedHex.trim(), ignoreCase = true)
    }
}
