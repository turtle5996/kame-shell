import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';

import '../models/settings_models.dart';

/// Semantic notification categories matching all 7 [NotificationPrefs] toggles.
enum KameNotificationKind {
  toolApproval,
  replyDone,
  workerResult,
  nodeOffline,
  lowQuota,
  newMail,
  calendarReminder,
}

/// Payload delivered to both local OS notifications and in-app foreground banners.
class AppNotification {
  AppNotification({
    required this.id,
    required this.kind,
    required this.title,
    required this.body,
    required this.targetTab,
    this.sessionId,
    DateTime? timestamp,
  }) : timestamp = timestamp ?? DateTime.now();

  /// Unique deduplication key (e.g. `perm:<id>`, `reply:<msgId>`).
  final String id;
  final KameNotificationKind kind;
  final String title;
  final String body;

  /// Bottom navigation index: 0=서버, 1=채팅, 2=Google, 3=사용량, 4=설정.
  final int targetTab;

  /// Optional chat session ID to open when tapped.
  final String? sessionId;
  final DateTime timestamp;

  bool enabledBy(NotificationPrefs prefs) => switch (kind) {
    KameNotificationKind.toolApproval => prefs.toolApproval,
    KameNotificationKind.replyDone => prefs.replyDone,
    KameNotificationKind.workerResult => prefs.workerResult,
    KameNotificationKind.nodeOffline => prefs.nodeOffline,
    KameNotificationKind.lowQuota => prefs.lowQuota,
    KameNotificationKind.newMail => prefs.newMail,
    KameNotificationKind.calendarReminder => prefs.calendarReminder,
  };

  String toPayload() => jsonEncode({
    'id': id,
    'kind': kind.name,
    'title': title,
    'body': body,
    'target_tab': targetTab,
    if (sessionId != null) 'session_id': sessionId,
  });

  static AppNotification? fromPayload(String? raw) {
    if (raw == null || raw.isEmpty) return null;
    try {
      final map = jsonDecode(raw);
      if (map is! Map) return null;
      final kindName = map['kind'] as String?;
      final kind = KameNotificationKind.values.firstWhere(
        (k) => k.name == kindName,
        orElse: () => KameNotificationKind.toolApproval,
      );
      final targetTab = map['target_tab'] is int ? map['target_tab'] as int : 0;
      return AppNotification(
        id: map['id'] is String ? map['id'] as String : '',
        kind: kind,
        title: map['title'] is String ? map['title'] as String : '',
        body: map['body'] is String ? map['body'] as String : '',
        targetTab: targetTab,
        sessionId: map['session_id'] is String
            ? map['session_id'] as String
            : null,
      );
    } catch (_) {
      return null;
    }
  }
}

/// Injectable notification sink combining OS local notifications with
/// foreground in-app banner and tap streams.
abstract class NotificationService {
  Stream<AppNotification> get banners;
  Stream<AppNotification> get taps;

  Future<void> initialize();
  Future<void> show(AppNotification notification);
  void emitTap(AppNotification notification);
  void dispose();
}

/// Concrete implementation backed by `flutter_local_notifications` and a
/// broadcast stream for foreground banner overlays.
class LocalNotificationService implements NotificationService {
  LocalNotificationService({FlutterLocalNotificationsPlugin? plugin})
    : _plugin = plugin ?? FlutterLocalNotificationsPlugin();

  static const _androidChannelId = 'kame_shell_alerts';
  static const _androidChannelName = 'kame-shell 알림';
  static const _androidChannelDesc = '도구 승인, 답변 완료, 워커 결과 및 상태 알림';

  final FlutterLocalNotificationsPlugin _plugin;
  final StreamController<AppNotification> _bannerController =
      StreamController<AppNotification>.broadcast();
  final StreamController<AppNotification> _tapController =
      StreamController<AppNotification>.broadcast();

  bool _initialized = false;
  bool _pluginReady = false;
  bool _disposed = false;

  @override
  Stream<AppNotification> get banners => _bannerController.stream;

  @override
  Stream<AppNotification> get taps => _tapController.stream;

  @override
  Future<void> initialize({bool requestPermission = true}) async {
    if (_initialized || _disposed) return;
    _initialized = true;
    try {
      final settings = InitializationSettings(
        android: const AndroidInitializationSettings('@mipmap/ic_launcher'),
        iOS: DarwinInitializationSettings(
          requestAlertPermission: requestPermission,
          requestBadgePermission: requestPermission,
          requestSoundPermission: requestPermission,
        ),
        macOS: DarwinInitializationSettings(
          requestAlertPermission: requestPermission,
          requestBadgePermission: requestPermission,
          requestSoundPermission: requestPermission,
        ),
      );
      await _plugin.initialize(
        settings: settings,
        onDidReceiveNotificationResponse: (response) {
          final parsed = AppNotification.fromPayload(response.payload);
          if (parsed != null) {
            emitTap(parsed);
          }
        },
      );
      if (requestPermission &&
          !kIsWeb &&
          defaultTargetPlatform == TargetPlatform.android) {
        try {
          await _plugin
              .resolvePlatformSpecificImplementation<
                AndroidFlutterLocalNotificationsPlugin
              >()
              ?.requestNotificationsPermission();
        } catch (e) {
          debugPrint('Android notification permission request failed: $e');
        }
      }
      _pluginReady = true;
    } catch (e) {
      debugPrint('Local notifications unavailable: $e');
      _pluginReady = false;
    }
  }

  Future<void> handleLaunch() async {
    if (!_pluginReady) return;
    try {
      final launch = await _plugin.getNotificationAppLaunchDetails();
      if (launch?.didNotificationLaunchApp != true) return;
      final notification = AppNotification.fromPayload(
        launch?.notificationResponse?.payload,
      );
      if (notification != null) emitTap(notification);
    } catch (_) {
      // A local launch lookup must not prevent Firebase setup.
    }
  }

  @override
  Future<void> show(AppNotification notification) async {
    if (_disposed) return;
    if (!_bannerController.isClosed) {
      _bannerController.add(notification);
    }
    if (!_pluginReady) return;

    try {
      const details = NotificationDetails(
        android: AndroidNotificationDetails(
          _androidChannelId,
          _androidChannelName,
          channelDescription: _androidChannelDesc,
          importance: Importance.high,
          priority: Priority.high,
        ),
        iOS: DarwinNotificationDetails(),
        macOS: DarwinNotificationDetails(),
      );
      final id = notification.id.hashCode & 0x7fffffff;
      await _plugin.show(
        id: id,
        title: notification.title,
        body: notification.body,
        notificationDetails: details,
        payload: notification.toPayload(),
      );
    } catch (e) {
      debugPrint('Failed to display local notification: $e');
    }
  }

  @override
  void emitTap(AppNotification notification) {
    if (_disposed || _tapController.isClosed) return;
    _tapController.add(notification);
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _bannerController.close();
    _tapController.close();
  }
}

/// In-memory fake implementation for unit/widget tests and headless defaults.
class FakeNotificationService implements NotificationService {
  final List<AppNotification> shown = [];
  final StreamController<AppNotification> _bannerController =
      StreamController<AppNotification>.broadcast();
  final StreamController<AppNotification> _tapController =
      StreamController<AppNotification>.broadcast();
  bool initialized = false;
  bool _disposed = false;

  @override
  Stream<AppNotification> get banners => _bannerController.stream;

  @override
  Stream<AppNotification> get taps => _tapController.stream;

  @override
  Future<void> initialize() async {
    initialized = true;
  }

  @override
  Future<void> show(AppNotification notification) async {
    if (_disposed) return;
    shown.add(notification);
    if (!_bannerController.isClosed) {
      _bannerController.add(notification);
    }
  }

  @override
  void emitTap(AppNotification notification) {
    if (_disposed || _tapController.isClosed) return;
    _tapController.add(notification);
  }

  void clear() => shown.clear();

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _bannerController.close();
    _tapController.close();
  }
}
