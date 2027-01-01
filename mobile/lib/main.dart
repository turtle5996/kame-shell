import 'dart:async';

import 'package:flutter/material.dart';

import 'app.dart';
import 'services/kame_ws.dart';
import 'services/notification_service.dart';
import 'services/storage.dart';
import 'state/app_controller.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final storage = PrefsAppStorage();
  final notifications = LocalNotificationService();
  await notifications.initialize();
  final controller = AppController(
    storage: storage,
    wsFactory: (conn) => KameWsClient(baseUrl: conn.url, token: conn.token),
    notificationService: notifications,
  );
  await controller.initialize(waitForRefresh: false);
  runApp(KameApp(controller: controller));
  WidgetsBinding.instance.addPostFrameCallback((_) async {
    await notifications.handleLaunch();
    unawaited(controller.startPush(await storage.deviceId()));
  });
}
