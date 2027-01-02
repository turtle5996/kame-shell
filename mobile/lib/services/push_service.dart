import 'dart:async';
import 'dart:io';

import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';

import 'notification_service.dart';
import 'storage.dart';

@pragma('vm:entry-point')
Future<void> backgroundPush(RemoteMessage message) async {
  // Notification payloads already have a system tray entry.
  if (message.notification != null || !message.data.containsKey('title')) {
    return;
  }
  final event = pushNotification(message);
  final storage = PrefsAppStorage();
  if (await storage.loadConnection() == null ||
      !event.enabledBy(await storage.loadNotificationPrefs())) {
    return;
  }
  final local = LocalNotificationService();
  try {
    await local.initialize(requestPermission: false);
    await local.show(event);
  } finally {
    local.dispose();
  }
}

AppNotification pushNotification(RemoteMessage message) {
  final data = message.data;
  final kind = switch (data['event_type'] ?? data['kind'] ?? data['type']) {
    'reply_done' || 'message.done' => KameNotificationKind.replyDone,
    'worker_done' ||
    'worker.updated' ||
    'automation' => KameNotificationKind.workerResult,
    'node_offline' || 'node.offline' => KameNotificationKind.nodeOffline,
    'calendar' || 'calendar_reminder' => KameNotificationKind.calendarReminder,
    'google' when data['google_type'] == 'calendar' =>
      KameNotificationKind.calendarReminder,
    'google' || 'mail' || 'new_mail' => KameNotificationKind.newMail,
    _ => KameNotificationKind.toolApproval,
  };
  final tab = switch (kind) {
    KameNotificationKind.workerResult || KameNotificationKind.nodeOffline => 0,
    KameNotificationKind.calendarReminder || KameNotificationKind.newMail => 2,
    _ => 1,
  };
  return AppNotification(
    id:
        data['id']?.toString() ??
        message.messageId ??
        'push-${message.sentTime}',
    kind: kind,
    title:
        message.notification?.title ??
        data['title']?.toString() ??
        'kame-shell',
    body: message.notification?.body ?? data['body']?.toString() ?? '',
    targetTab: int.tryParse('${data['target_tab']}') ?? tab,
    sessionId: data['session_id']?.toString(),
  );
}

class PushService {
  final _subscriptions = <StreamSubscription>[];
  bool _disposed = false;
  FirebaseMessaging? _messaging;

  Future<void> initialize({
    required void Function(String) onToken,
    required void Function(AppNotification) onMessage,
    required void Function(AppNotification) onTap,
  }) async {
    if (!Platform.isAndroid && !Platform.isIOS) return;
    try {
      await Firebase.initializeApp();
      if (_disposed) return;
      FirebaseMessaging.onBackgroundMessage(backgroundPush);
      final messaging = _messaging = FirebaseMessaging.instance;
      _subscriptions.addAll([
        FirebaseMessaging.onMessage.listen(
          (message) => onMessage(pushNotification(message)),
        ),
        FirebaseMessaging.onMessageOpenedApp.listen(
          (message) => onTap(pushNotification(message)),
        ),
        // The push API accepts registration tokens. onRegistered returns a FID.
        // ignore: deprecated_member_use
        messaging.onTokenRefresh.listen(onToken, onError: (Object _) {}),
      ]);
      final launch = await messaging.getInitialMessage();
      if (_disposed) return;
      if (launch != null) onTap(pushNotification(launch));
      await messaging.requestPermission();
      await refresh(onToken);
    } catch (_) {
      debugPrint('Firebase 푸시를 사용할 수 없습니다. 로컬 알림을 유지합니다.');
    }
  }

  Future<void> refresh(void Function(String) onToken) async {
    try {
      // Keep the token API paired with onTokenRefresh until the server accepts FIDs.
      // ignore: deprecated_member_use
      final token = await _messaging?.getToken();
      if (!_disposed && token != null && token.isNotEmpty) onToken(token);
    } catch (_) {
      // APNs or network access may not be ready until the next resume.
    }
  }

  void dispose() {
    _disposed = true;
    for (final sub in _subscriptions) {
      unawaited(sub.cancel());
    }
  }
}
