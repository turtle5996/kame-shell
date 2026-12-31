import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/app.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/voice/live_call_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/live_audio_bridge.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/state/live_call_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import 'support/fake_live_files.dart';

class _MemStorage implements AppStorage {
  _MemStorage({this.connection});
  ServerConnection? connection;
  NotificationPrefs prefs = const NotificationPrefs();

  @override
  Future<void> clearConnection() async => connection = null;
  @override
  Future<ServerConnection?> loadConnection() async => connection;
  @override
  Future<NotificationPrefs> loadNotificationPrefs() async => prefs;
  @override
  Future<void> saveConnection(ServerConnection value) async =>
      connection = value;
  @override
  Future<void> saveNotificationPrefs(NotificationPrefs value) async =>
      prefs = value;
}

class _FakeAudio implements LiveAudioBridge {
  final StreamController<LiveAudioMicEvent> _mic =
      StreamController<LiveAudioMicEvent>.broadcast();
  int stopCalls = 0;
  int shownNotifications = 0;
  int cancelledNotifications = 0;

  void emit(LiveAudioMicEvent event) => _mic.add(event);

  @override
  Stream<LiveAudioMicEvent> get micEvents => _mic.stream;
  @override
  Future<bool> requestPermission() async => true;
  @override
  Future<void> start({
    int inputSampleRate = 16000,
    int outputSampleRate = 24000,
    bool speakerphone = true,
  }) async {}
  @override
  Future<void> playPcm(Uint8List data, {int sampleRate = 24000}) async {}
  @override
  Future<void> playAudioFile(
    Uint8List data, {
    String mimeType = 'audio/mpeg',
  }) async {}
  @override
  Future<void> clearPlayback() async {}
  @override
  Future<void> setMuted(bool muted) async {}
  @override
  Future<void> setSpeakerphone(bool enabled) async {}
  @override
  Future<void> stop() async => stopCalls++;
  @override
  Future<void> showCallNotification({
    required String title,
    required String body,
  }) async {
    shownNotifications++;
  }

  @override
  Future<void> cancelCallNotification() async {
    cancelledNotifications++;
  }
  @override
  void dispose() => _mic.close();
}

class _FakeWs implements WebSocketChannel {
  final StreamController<dynamic> _in = StreamController<dynamic>();
  final StreamController<dynamic> _out = StreamController<dynamic>();
  final List<String> sent = [];

  _FakeWs() {
    _out.stream.listen((e) {
      if (e is String) sent.add(e);
    });
  }

  void emitJson(Map<String, dynamic> map) => _in.add(jsonEncode(map));
  void drop() => _in.close();

  @override
  Stream<dynamic> get stream => _in.stream;
  @override
  WebSocketSink get sink => _Sink(_out, () {
    if (!_in.isClosed) _in.close();
  });
  @override
  int? get closeCode => null;
  @override
  String? get closeReason => null;
  @override
  String? get protocol => null;
  @override
  Future<void> get ready => Future<void>.value();

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Sink implements WebSocketSink {
  _Sink(this._out, this._onClose);
  final StreamController<dynamic> _out;
  final void Function() _onClose;

  @override
  void add(dynamic data) => _out.add(data);
  @override
  void addError(Object error, [StackTrace? stackTrace]) =>
      _out.addError(error, stackTrace);
  @override
  Future<dynamic> addStream(Stream<dynamic> stream) => _out.addStream(stream);
  @override
  Future<dynamic> close([int? closeCode, String? closeReason]) async {
    _onClose();
    if (!_out.isClosed) await _out.close();
  }
  @override
  Future<dynamic> get done => _out.done;
}

class _FakeVoiceApi with FakeLiveFiles implements KameApi {
  final List<LiveCallSummary> storedCalls = [
    const LiveCallSummary(
      id: 'call-1',
      backend: 'gemini_live',
      model: 'gemini-2.5-flash',
      startedAt: '2026-12-31T01:00:00Z',
      endedAt: '2026-12-31T01:03:00Z',
      entryCount: 2,
      preview: '서버 상태 어때?',
    ),
  ];

  @override
  Future<HealthInfo> health() async =>
      const HealthInfo(service: 'kame-core', version: '0.5.3');
  @override
  Future<Node> getOwnNode() async => const Node(
    id: 'n1',
    name: 'turtleserver',
    os: 'linux',
    isMainHost: true,
    mode: 'hub',
    accentColor: '#4db08c',
  );
  @override
  Future<List<Node>> listNodes() async => [await getOwnNode()];
  @override
  Future<NodePingResult> pingNode(String id) async =>
      const NodePingResult(ok: true, status: 'ok', latencyMs: 10, message: 'ok');
  @override
  Future<WolResult> wakeNode(String id) async => throw UnimplementedError();
  @override
  Future<List<Worker>> listWorkers() async => const [];
  @override
  Future<Worker> getWorker(String id) async => throw UnimplementedError();
  @override
  Future<Worker> cancelWorker(String id) async => throw UnimplementedError();
  @override
  Future<List<Project>> listProjects() async => const [];
  @override
  Future<List<AiProfile>> listProfiles() async => const [];
  @override
  Future<List<Session>> listSessions({String? projectId, String? nodeId}) async =>
      const [];
  @override
  Future<Session> createSession({
    required String aiProfileId,
    String? projectId,
    String? worktreeId,
  }) async => throw UnimplementedError();
  @override
  Future<Session> switchSessionModel(
    String sessionId, {
    String? aiProfileId,
    String? model,
    String? effort,
  }) async => throw UnimplementedError();
  @override
  Future<CompactResult> compactSession(String sessionId) async =>
      const CompactResult(compacted: false);
  @override
  Future<void> deleteSession(String sessionId) async {}
  @override
  Future<List<ChatMessage>> listMessages(String sessionId) async => const [];
  @override
  Future<ChatMessage> postMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  }) async => throw UnimplementedError();
  @override
  Future<void> cancelSession(String sessionId) async {}
  @override
  Future<List<PermissionRequest>> listPendingPermissions() async => const [];
  @override
  Future<void> decidePermission(String id, String decision) async {}
  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async =>
      const QuotaSnapshot(nodeId: 'n1', fetchedAt: '2026-12-31T01:00:00Z');
  @override
  Future<QuotaSnapshot> getNodeQuotas(String nodeId, {bool refresh = false}) =>
      getQuotas(refresh: refresh);
  @override
  Future<GoogleAccount> getGoogleAccount() async => const GoogleAccount(
    hasClientSecret: false,
    connected: false,
    calendar: false,
    mail: false,
    drive: false,
  );
  @override
  Future<GoogleReply> googleAction(Map<String, dynamic> body) async =>
      const GoogleReply(text: '');
  @override
  Future<List<Automation>> listAutomations() async => const [];
  @override
  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  }) async => throw UnimplementedError();
  @override
  Future<void> deleteAutomation(String id) async {}
  @override
  Future<AutomationRun> runAutomation(String id) async =>
      throw UnimplementedError();
  @override
  Future<List<AutomationRun>> listAutomationRuns(String id) async => const [];
  @override
  Future<List<LiveCallSummary>> listLiveCalls() async =>
      List<LiveCallSummary>.of(storedCalls);
  @override
  Future<LiveCallDetail> getLiveCall(String id) async => LiveCallDetail(
    call: storedCalls.firstWhere((c) => c.id == id),
    entries: const [
      LiveCallEntry(
        id: 1,
        kind: 'transcript',
        role: 'user',
        text: '서버 상태 어때?',
        createdAt: '2026-12-31T01:00:05Z',
      ),
      LiveCallEntry(
        id: 2,
        kind: 'transcript',
        role: 'assistant',
        text: '모든 노드가 정상입니다.',
        createdAt: '2026-12-31T01:00:08Z',
      ),
    ],
  );
  @override
  Future<void> deleteLiveCall(String id) async {
    storedCalls.removeWhere((c) => c.id == id);
  }
  @override
  Future<MediaPayload> downloadDriveMedia(String fileId) async =>
      throw UnimplementedError();
  @override
  Future<MediaPayload> downloadMailAttachment(
    String mailId,
    String attachmentId, {
    String? mimeType,
  }) async => throw UnimplementedError();
  @override
  void close() {}
}

void main() {
  testWidgets(
      'LiveCallScreen renders idle/live states, transcript, tools, text send, and history sheet at 375x812 @ 1.2x',
      (tester) async {
    tester.view.physicalSize = const Size(375, 812);
    tester.view.devicePixelRatio = 1.0;
    tester.platformDispatcher.textScaleFactorTestValue = 1.2;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
      tester.platformDispatcher.clearTextScaleFactorTestValue();
    });

    final api = _FakeVoiceApi();
    final audio = _FakeAudio();
    late _FakeWs ws;
    final storage = _MemStorage(
      connection: const ServerConnection(
        url: 'http://100.64.0.10:7878',
        token: 'tok',
      ),
    );
    final controller = AppController(
      storage: storage,
      apiFactory: (_) => api,
      initialConnection: storage.connection,
      liveAudioBridge: audio,
      liveWsConnector: (_) => ws = _FakeWs(),
    );
    await controller.initialize();
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });

    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();

    // Mini-bar hidden when idle.
    expect(find.byKey(const Key('app.live_call_minibar')), findsNothing);

    // Open LiveCallScreen from Servers tab.
    await tester.tap(find.byKey(const Key('servers.live_call_button')));
    await tester.pumpAndSettle();
    expect(find.byType(LiveCallScreen), findsOneWidget);
    expect(find.text('라이브 통화'), findsOneWidget);

    // Start call.
    await tester.tap(find.byKey(const Key('live_call.call_button')));
    await tester.pump();
    ws.emitJson({
      'type': 'ready',
      'backend': 'gemini_live',
      'model': 'gemini-2.5-flash',
      'sample_rate': 24000,
    });
    ws.emitJson({
      'type': 'transcript',
      'role': 'assistant',
      'text': '안녕하세요! 무엇을 도와드릴까요?',
    });
    ws.emitJson({
      'type': 'tool_status',
      'name': 'kame_ask_node',
      'status': 'running',
    });
    await tester.pumpAndSettle();

    expect(find.text('Gemini Live'), findsOneWidget);
    expect(find.text('안녕하세요! 무엇을 도와드릴까요?'), findsOneWidget);
    expect(find.text('⚡ 서버에 요청 중…'), findsOneWidget);

    // Send in-call text message.
    await tester.enterText(find.byKey(const Key('live_call.text_input')), '상태 알려줘');
    await tester.tap(find.byKey(const Key('live_call.send_text_button')));
    await tester.pumpAndSettle();
    expect(find.text('상태 알려줘'), findsOneWidget);
    expect(jsonDecode(ws.sent.last), {'type': 'text', 'text': '상태 알려줘'});

    // Open call history bottom sheet, view detail, then delete.
    await tester.tap(find.byKey(const Key('live_call.history_button')));
    await tester.pumpAndSettle();
    expect(find.text('통화 기록'), findsOneWidget);
    expect(find.text('서버 상태 어때?'), findsOneWidget);

    await tester.tap(find.byKey(const Key('live_call.history_item.call-1')));
    await tester.pumpAndSettle();
    expect(find.text('모든 노드가 정상입니다.'), findsOneWidget);

    await tester.tap(find.byTooltip('목록으로'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('live_call.history_delete.call-1')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('삭제'));
    await tester.pumpAndSettle();
    expect(find.text('저장된 통화 기록이 없습니다'), findsOneWidget);
    await tester.tap(find.byTooltip('닫기'));
    await tester.pumpAndSettle();

    // Navigate back while call is still active -> mini-bar is shown on home.
    Navigator.of(tester.element(find.byType(LiveCallScreen))).pop();
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('app.live_call_minibar')), findsOneWidget);

    // Chat tab also exposes Live Call entry button.
    await tester.tap(find.text('채팅'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('chat.live_call_button')), findsOneWidget);
    expect(find.byKey(const Key('app.live_call_minibar')), findsOneWidget);

    // Mute and hang up from mini-bar.
    await tester.tap(find.byKey(const Key('app.live_call_minibar.mute')));
    await tester.pump();
    expect(controller.liveCall.muted, isTrue);

    await tester.tap(find.byKey(const Key('app.live_call_minibar.end')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('app.live_call_minibar')), findsNothing);
    expect(tester.takeException(), isNull);
  });

  Future<(AppController, _FakeAudio, _FakeWs)> startCallInApp(
    WidgetTester tester,
  ) async {
    final audio = _FakeAudio();
    late _FakeWs ws;
    final storage = _MemStorage(
      connection: const ServerConnection(
        url: 'http://100.64.0.10:7878',
        token: 'tok',
      ),
    );
    final controller = AppController(
      storage: storage,
      apiFactory: (_) => _FakeVoiceApi(),
      initialConnection: storage.connection,
      liveAudioBridge: audio,
      liveWsConnector: (_) => ws = _FakeWs(),
    );
    await controller.initialize();
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });
    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();
    await controller.liveCall.startCall();
    ws.emitJson({
      'type': 'ready',
      'backend': 'gemini_live',
      'model': 'gemini',
      'sample_rate': 24000,
    });
    await tester.pumpAndSettle();
    return (controller, audio, ws);
  }

  testWidgets('open_call_ui opens the call screen once and uncovers it',
      (tester) async {
    final (controller, audio, _) = await startCallInApp(tester);
    expect(find.byType(LiveCallScreen), findsNothing);

    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();
    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();
    expect(find.byType(LiveCallScreen, skipOffstage: false), findsOneWidget);

    // A sheet on top of it is closed.
    await tester.tap(find.byKey(const Key('live_call.history_button')));
    await tester.pumpAndSettle();
    expect(find.text('통화 기록'), findsOneWidget);
    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();
    expect(find.text('통화 기록'), findsNothing);
    expect(find.byType(LiveCallScreen, skipOffstage: false), findsOneWidget);

    // One pushed by another screen counts as well.
    Navigator.of(tester.element(find.byType(LiveCallScreen))).pop();
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('servers.live_call_button')));
    await tester.pumpAndSettle();
    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();
    expect(find.byType(LiveCallScreen, skipOffstage: false), findsOneWidget);

    controller.liveCall.endCall();
    await tester.pumpAndSettle();
  });

  testWidgets('a call survives the background, announced by iOS only',
      (tester) async {
    final (controller, audio, _) = await startCallInApp(tester);
    final stops = audio.stopCalls;

    Future<void> backgroundAndResume() async {
      for (final state in [
        AppLifecycleState.inactive,
        AppLifecycleState.hidden,
        AppLifecycleState.paused,
        AppLifecycleState.hidden,
        AppLifecycleState.inactive,
        AppLifecycleState.resumed,
      ]) {
        tester.binding.handleAppLifecycleStateChanged(state);
        await tester.pump();
      }
      await tester.pumpAndSettle();
    }

    await backgroundAndResume();
    expect(controller.liveCall.isLive, isTrue);
    expect(audio.stopCalls, stops);
    final ios = defaultTargetPlatform == TargetPlatform.iOS;
    expect(audio.shownNotifications, ios ? 1 : 0);
    expect(audio.cancelledNotifications, ios ? 1 : 0);

    controller.liveCall.endCall();
    await tester.pumpAndSettle();
    await backgroundAndResume();
    expect(audio.shownNotifications, ios ? 1 : 0);
  }, variant: const TargetPlatformVariant({
    TargetPlatform.android,
    TargetPlatform.iOS,
  }));

  testWidgets('LiveCallScreen shows whether the microphone works and full errors',
      (tester) async {
    final (controller, audio, ws) = await startCallInApp(tester);
    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();
    expect(find.text('마이크 연결 중…'), findsOneWidget);

    audio.emit(LiveAudioMicEvent.mic(pcm: Uint8List(3200), level: 0));
    await tester.pumpAndSettle();
    expect(find.text('듣고 있습니다…'), findsOneWidget);

    ws.emitJson({'type': 'error', 'message': 'API 키가 올바르지 않습니다.'});
    await tester.pumpAndSettle();
    expect(find.text('API 키가 올바르지 않습니다.'), findsOneWidget);
    expect(controller.liveCall.status, LiveCallStatus.error);
  });

  testWidgets('LiveCallScreen says when a dropped call is reconnecting',
      (tester) async {
    final (controller, audio, ws) = await startCallInApp(tester);
    audio.emit(LiveAudioMicEvent.control('open_call_ui'));
    await tester.pumpAndSettle();

    ws.drop();
    await tester.pump();
    await tester.pump();
    expect(find.text('재연결 중…'), findsOneWidget);

    controller.liveCall.endCall();
    await tester.pumpAndSettle();
    expect(find.text('재연결 중…'), findsNothing);
  });

  testWidgets('LiveCallScreen caps width at 560dp on Fold unfolded (750x832)',
      (tester) async {
    tester.view.physicalSize = const Size(750, 832);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final api = _FakeVoiceApi();
    final audio = _FakeAudio();
    final liveCall = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
      apiProvider: () => api,
      audioBridge: audio,
      wsConnector: (_) => _FakeWs(),
    );
    addTearDown(() {
      liveCall.dispose();
      audio.dispose();
    });

    await tester.pumpWidget(
      MaterialApp(
        theme: buildKameTheme(),
        home: LiveCallScreen(liveCall: liveCall),
      ),
    );
    await tester.pumpAndSettle();

    final cardWidth = tester.getSize(find.byType(KameSectionCard).first).width;
    expect(cardWidth, lessThanOrEqualTo(560));
    expect(tester.takeException(), isNull);
  });
}
