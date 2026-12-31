package com.kameshell.kame_mobile

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine

class MainActivity : FlutterActivity() {
    private var liveAudioBridge: LiveAudioBridge? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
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
        liveAudioBridge?.dispose()
        liveAudioBridge = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onDestroy() {
        liveAudioBridge?.dispose()
        liveAudioBridge = null
        super.onDestroy()
    }
}
