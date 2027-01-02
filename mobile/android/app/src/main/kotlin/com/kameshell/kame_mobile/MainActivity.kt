package com.kameshell.kame_mobile

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine

class MainActivity : FlutterActivity() {
    private var appUpdateBridge: AppUpdateBridge? = null
    private var fileSaveBridge: FileSaveBridge? = null
    private var musicNotifications: MusicNotificationController? = null
    private var liveAudioBridge: LiveAudioBridge? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        appUpdateBridge?.dispose()
        appUpdateBridge = AppUpdateBridge(applicationContext, flutterEngine.dartExecutor.binaryMessenger)
        fileSaveBridge?.dispose()
        fileSaveBridge = FileSaveBridge(applicationContext, flutterEngine.dartExecutor.binaryMessenger)
        musicNotifications?.dispose()
        musicNotifications = MusicNotificationController(applicationContext, flutterEngine.dartExecutor.binaryMessenger)
        liveAudioBridge?.dispose()
        liveAudioBridge = LiveAudioBridge(this, flutterEngine.dartExecutor.binaryMessenger)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.getBooleanExtra(LiveCallForegroundService.EXTRA_OPEN_LIVE_CALL, false)) {
            liveAudioBridge?.emitControl(LiveCallForegroundService.CONTROL_OPEN_CALL_UI)
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        if (liveAudioBridge?.onRequestPermissionsResult(requestCode, grantResults) == true) {
            return
        }
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        appUpdateBridge?.dispose()
        appUpdateBridge = null
        fileSaveBridge?.dispose()
        fileSaveBridge = null
        liveAudioBridge?.dispose()
        liveAudioBridge = null
        musicNotifications?.dispose()
        musicNotifications = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onDestroy() {
        appUpdateBridge?.dispose()
        appUpdateBridge = null
        fileSaveBridge?.dispose()
        fileSaveBridge = null
        liveAudioBridge?.dispose()
        liveAudioBridge = null
        musicNotifications?.dispose()
        musicNotifications = null
        super.onDestroy()
    }
}
