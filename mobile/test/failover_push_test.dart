import 'dart:async';
import 'dart:convert';

import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/kame_ws.dart';
import 'package:kame_mobile/services/notification_service.dart';
import 'package:kame_mobile/services/push_service.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'live_call_controller_test.dart' show FakeWsChannel;

class _FakePush extends PushService {
  late void Function(String) rotate;
  @override
  Future<void> initialize({
    required void Function(String) onToken,
    required void Function(AppNotification) onMessage,
    required void Function(AppNotification) onTap,
  }) async {
    rotate = onToken;
    rotate('first');
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const current = ServerConnection(url: 'https://hub', token: 'key');
  late PrefsAppStorage storage;
  late AppController app;
  late _FakePush push;
  late Map<String, FakeWsChannel> sockets;
  late List<http.Request> requests;
  late bool offline;

  setUp(() async {
    SharedPreferences.setMockInitialValues({});
    storage = PrefsAppStorage();
    await storage.saveConnection(current);
    requests = [];
    sockets = {};
    push = _FakePush();
    offline = false;
    final client = MockClient((request) async {
      requests.add(request);
      final host = request.url.host;
      final path = request.url.path;
      if (offline && host == 'hub') throw http.ClientException('offline');
      if (path.endsWith('/health')) {
        return http.Response('{"service":"kame-core","version":"1"}', 200);
      }
      expect(request.headers['Authorization'], 'Bearer key');
      if (host == 'denied') return http.Response('unauthorized', 401);
      final json = switch (path) {
        '/api/v1/failover/servers' => {
          'servers': [
            for (final id in ['hub', 'denied', 'peer', 'last'])
              {
                'url': 'https://$id/',
                'name': id,
                'node_id': id,
                'is_hub': id == 'hub',
                'online': true,
              },
            {'url': 'ws://invalid'},
          ],
        },
        '/api/v1/node' => {'id': host, 'name': host},
        '/api/v1/push/status' => {'configured': true, 'device_count': 1},
        '/api/v1/push/register' => {'ok': true},
        _ => [],
      };
      return http.Response(jsonEncode(json), 200);
    });
    app = AppController(
      storage: storage,
      pushService: push,
      apiFactory: (c) =>
          HttpKameApi(baseUrl: c.url, token: c.token, client: client),
      wsFactory: (c) => KameWsClient(
        baseUrl: c.url,
        token: c.token,
        connector: (uri) => sockets[uri.host] = FakeWsChannel(),
      ),
    );
    await app.initialize();
    await app.startPush(await storage.deviceId());
    await pumpEventQueue();
  });

  tearDown(() => app.dispose());

  for (final source in ['http', 'ws']) {
    test(
      '$source loss switches once in order, reconnects and registers the token',
      () async {
        expect(app.connection!.servers.map((s) => s.name), [
          'hub',
          'denied',
          'peer',
          'last',
        ]);
        expect(app.connection!.servers.first.isHub, isTrue);
        requests.clear();
        offline = true;
        if (source == 'ws') {
          sockets['hub']!.closeFromServer();
        } else {
          await app.refreshAll();
        }
        await pumpEventQueue();
        expect(app.connection!.url, 'https://peer');
        expect(app.connection!.token, 'key');
        expect(app.ownNode!.id, 'peer');
        expect(app.linkState, WsLinkState.online);
        expect(sockets.keys, ['hub', 'peer']);
        expect(sockets['hub']!.closed, isTrue);
        expect(
          requests.where(
            (r) => r.url.host == 'denied' && r.url.path.endsWith('/health'),
          ),
          hasLength(1),
        );
        expect(requests.where((r) => r.url.host == 'last'), isEmpty);
        expect(await storage.loadConnection(), app.connection);
        final push = requests.singleWhere(
          (r) => r.url.path.endsWith('/push/register'),
        );
        expect(push.url.host, 'peer');
        expect(jsonDecode(push.body)['token'], 'first');
      },
    );
  }

  test('removals survive discovery and manual order is persisted', () async {
    await app.removeServer('https://denied');
    await app.removeServer('https://hub');
    await app.addServer(
      parseEndpoint({'url': 'https://manual/', 'name': 'Other'})!,
    );
    await app.moveServer(3, 0);
    await app.discoverServers();
    final saved = await storage.loadConnection();
    expect(saved!.servers.map((s) => s.name), ['Other', 'hub', 'peer', 'last']);
    sockets['hub']!.closeFromServer();
    await pumpEventQueue();
    expect(app.connection!.url, 'https://manual');
  });

  test(
    'refresh, preferences and unregister share the installation ID',
    () async {
      final device = await PrefsAppStorage().deviceId();
      push.rotate('second');
      await app.updateNotificationPrefs(
        const NotificationPrefs(
          toolApproval: false,
          replyDone: false,
          workerResult: true,
          nodeOffline: true,
          newMail: false,
          calendarReminder: false,
        ),
      );
      final posts = requests.where(
        (r) => r.method == 'POST' && r.url.path.endsWith('/push/register'),
      );
      expect(jsonDecode(posts.last.body), {
        'device_id': device,
        'token': 'second',
        'platform': 'android',
        'prefs': {
          'permissions': false,
          'reply_done': false,
          'worker_done': true,
          'node_offline': true,
          'muted_nodes': [],
          'google': false,
        },
      });
      expect(jsonDecode(posts.first.body)['device_id'], device);
      await app.clearConnection();
      expect(
        jsonDecode(requests.singleWhere((r) => r.method == 'DELETE').body),
        {'device_id': device},
      );
      expect(await storage.loadConnection(), isNull);
    },
  );

  test(
    'remote taps preserve session and tab through local notification payload',
    () {
      final event = pushNotification(
        const RemoteMessage(
          data: {'type': 'reply_done', 'session_id': 'chat', 'title': '답변'},
        ),
      );
      final restored = AppNotification.fromPayload(event.toPayload())!;
      expect(restored.kind, KameNotificationKind.replyDone);
      expect(restored.targetTab, 1);
      expect(restored.sessionId, 'chat');
      expect(
        pushNotification(
          const RemoteMessage(data: {'kind': 'google'}),
        ).targetTab,
        2,
      );
    },
  );

  test('only transport failures trigger an unreachable signal', () async {
    var signals = 0;
    final api = HttpKameApi(
      baseUrl: current.url,
      token: 't',
      requestTimeout: const Duration(milliseconds: 5),
      client: MockClient((r) async {
        if (r.url.path.endsWith('/health')) {
          return Completer<http.Response>().future;
        }
        return http.Response('bad', 503);
      }),
    )..onUnreachable = () => signals++;
    await expectLater(api.listNodes(), throwsA(isA<ApiException>()));
    expect(signals, 0);
    await expectLater(api.health(), throwsA(isA<ApiException>()));
    expect(signals, 1);
    api.close();
  });
}
