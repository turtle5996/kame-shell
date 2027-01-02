import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/kame_ws.dart';
import 'package:kame_mobile/services/live_audio_bridge.dart';
import 'package:kame_mobile/state/live_call_controller.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

class FakeLiveAudioBridge implements LiveAudioBridge {
  final StreamController<LiveAudioMicEvent> micController =
      StreamController<LiveAudioMicEvent>.broadcast();

  bool permissionResult = true;
  int requestPermissionCalls = 0;
  int startCalls = 0;
  int stopCalls = 0;
  int cancelNotificationCalls = 0;
  final List<(String title, String body)> shownNotifications = [];

  /// Runs inside [start], as native events may arrive before it returns.
  void Function()? onStart;
  int clearPlaybackCalls = 0;
  int? lastInputRate;
  int? lastOutputRate;
  bool? lastSpeakerphone;
  final List<bool> muteHistory = [];
  final List<bool> speakerHistory = [];
  final List<(Uint8List data, int sampleRate)> playedPcm = [];
  final List<(Uint8List data, String mimeType)> playedFiles = [];

  @override
  Stream<LiveAudioMicEvent> get micEvents => micController.stream;

  @override
  Future<bool> requestPermission() async {
    requestPermissionCalls++;
    return permissionResult;
  }

  @override
  Future<void> start({
    int inputSampleRate = 16000,
    int outputSampleRate = 24000,
    bool speakerphone = true,
  }) async {
    startCalls++;
    lastInputRate = inputSampleRate;
    lastOutputRate = outputSampleRate;
    lastSpeakerphone = speakerphone;
    onStart?.call();
  }

  @override
  Future<void> playPcm(Uint8List data, {int sampleRate = 24000}) async {
    playedPcm.add((data, sampleRate));
  }

  @override
  Future<void> playAudioFile(
    Uint8List data, {
    String mimeType = 'audio/mpeg',
  }) async {
    playedFiles.add((data, mimeType));
  }

  @override
  Future<void> clearPlayback() async {
    clearPlaybackCalls++;
  }

  @override
  Future<void> setMuted(bool muted) async {
    muteHistory.add(muted);
  }

  @override
  Future<void> setSpeakerphone(bool enabled) async {
    speakerHistory.add(enabled);
  }

  @override
  Future<void> stop() async {
    stopCalls++;
  }

  @override
  Future<void> showCallNotification({
    required String title,
    required String body,
  }) async {
    shownNotifications.add((title, body));
  }

  @override
  Future<void> cancelCallNotification() async {
    cancelNotificationCalls++;
  }

  @override
  void dispose() {
    micController.close();
  }
}

class FakeWsChannel implements WebSocketChannel {
  FakeWsChannel() : _incoming = StreamController<dynamic>();

  final StreamController<dynamic> _incoming;
  final List<String> sentFrames = [];
  bool closed = false;
  int? sentCloseCode;
  String? sentCloseReason;

  void emitJson(Map<String, dynamic> msg) {
    _incoming.add(jsonEncode(msg));
  }

  void closeFromServer() {
    if (!_incoming.isClosed) _incoming.close();
  }

  List<Map<String, dynamic>> get decodedSent =>
      sentFrames.map((s) => jsonDecode(s) as Map<String, dynamic>).toList();

  @override
  Stream<dynamic> get stream => _incoming.stream;

  @override
  WebSocketSink get sink => _FakeWsSink(
    onAdd: (event) {
      if (event is String) sentFrames.add(event);
    },
    onClose: (code, reason) {
      sentCloseCode = code;
      sentCloseReason = reason;
      closed = true;
      closeFromServer();
    },
  );

  @override
  int? get closeCode => closed ? 1000 : null;

  @override
  String? get closeReason => null;

  @override
  String? get protocol => null;

  @override
  Future<void> get ready => Future<void>.value();

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _FakeWsSink implements WebSocketSink {
  _FakeWsSink({required this.onAdd, required this.onClose});

  final void Function(dynamic data) onAdd;
  final void Function(int? code, String? reason) onClose;
  final Completer<void> _done = Completer<void>();

  @override
  void add(dynamic data) => onAdd(data);

  @override
  void addError(Object error, [StackTrace? stackTrace]) {}

  @override
  Future<dynamic> addStream(Stream<dynamic> stream) =>
      stream.forEach(onAdd);

  @override
  Future<dynamic> close([int? closeCode, String? closeReason]) async {
    onClose(closeCode, closeReason);
    if (!_done.isCompleted) {
      _done.complete();
    }
  }

  @override
  Future<dynamic> get done => _done.future;
}

Uint8List _pcmBytes(int sampleCount, int value) {
  final bytes = Uint8List(sampleCount * 2);
  final view = ByteData.sublistView(bytes);
  for (var i = 0; i < sampleCount; i++) {
    view.setInt16(i * 2, value, Endian.little);
  }
  return bytes;
}

Future<void> _pumpMicrotasks() => Future<void>.delayed(Duration.zero);

void main() {
  test('buildLiveVoiceWsUri builds ws/wss URL with speech=1 and optional context', () {
    final ws = buildLiveVoiceWsUri(
      'http://100.64.0.10:7878/',
      'tok+1',
      nodeId: 'node-a',
      projectId: 'proj-1',
    );
    expect(ws.scheme, 'ws');
    expect(ws.path, '/ws/voice/live');
    expect(ws.queryParameters, {
      'token': 'tok+1',
      'speech': '1',
      'node_id': 'node-a',
      'project_id': 'proj-1',
    });

    final wss = buildLiveVoiceWsUri('https://hub.example.com', 'secret');
    expect(wss.scheme, 'wss');
    expect(wss.path, '/ws/voice/live');
    expect(wss.queryParameters, {'token': 'secret', 'speech': '1'});
  });

  test('computePcm16Level returns 0 for silence and clamps loudness to 1.0', () {
    expect(computePcm16Level(Uint8List(0)), 0.0);
    expect(computePcm16Level(_pcmBytes(100, 0)), 0.0);
    expect(computePcm16Level(_pcmBytes(100, 3276)), closeTo(0.5, 0.02));
    expect(computePcm16Level(_pcmBytes(100, 20000)), 1.0);
  });

  test('denies call before opening WebSocket when mic permission is denied', () async {
    final audio = FakeLiveAudioBridge()..permissionResult = false;
    var wsOpened = false;
    final controller = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
      apiProvider: () => null,
      audioBridge: audio,
      wsConnector: (_) {
        wsOpened = true;
        return FakeWsChannel();
      },
    );
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });

    await controller.startCall();
    expect(audio.requestPermissionCalls, 1);
    expect(wsOpened, isFalse);
    expect(controller.status, LiveCallStatus.error);
    expect(controller.error, isNotNull);
  });

  test('connects, handles ready, chunks mic PCM to 3200 bytes, and sends audio', () async {
    final audio = FakeLiveAudioBridge();
    late FakeWsChannel ws;
    Uri? connectedUri;

    final controller = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 't1'),
      apiProvider: () => null,
      audioBridge: audio,
      wsConnector: (uri) {
        connectedUri = uri;
        ws = FakeWsChannel();
        return ws;
      },
    );
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });

    await controller.startCall(nodeId: 'n1', projectId: 'p1');
    expect(controller.status, LiveCallStatus.connecting);
    expect(audio.startCalls, 0);
    expect(connectedUri?.queryParameters['node_id'], 'n1');
    expect(connectedUri?.queryParameters['project_id'], 'p1');
    expect(connectedUri?.queryParameters['speech'], '1');

    ws.emitJson({
      'type': 'ready',
      'backend': 'gemini_live',
      'model': 'gemini-2.5-flash',
      'sample_rate': 24000,
    });
    await _pumpMicrotasks();

    expect(controller.status, LiveCallStatus.live);
    expect(controller.backend, 'gemini_live');
    expect(controller.backendLabel, 'Gemini Live');
    expect(controller.model, 'gemini-2.5-flash');
    expect(audio.startCalls, 1);
    expect(audio.lastInputRate, 16000);
    expect(audio.lastOutputRate, 24000);

    // Emit two 1600-byte (half-chunk) buffers -> should batch into 1 3200-byte frame.
    final half = _pcmBytes(800, 1000);
    audio.micController.add(LiveAudioMicEvent.mic(pcm: half, level: 0.4));
    await _pumpMicrotasks();
    expect(ws.decodedSent, isEmpty);

    audio.micController.add(LiveAudioMicEvent.mic(pcm: half, level: 0.5));
    await _pumpMicrotasks();
    expect(ws.decodedSent, hasLength(1));
    expect(ws.decodedSent.first['type'], 'audio');
    final decoded = base64Decode(ws.decodedSent.first['data'] as String);
    expect(decoded.length, 3200);

    // Emit a 6400-byte buffer -> should split into 2 3200-byte frames.
    final doubleChunk = _pcmBytes(3200, 500);
    audio.micController.add(LiveAudioMicEvent.mic(pcm: doubleChunk, level: 0.3));
    await _pumpMicrotasks();
    expect(ws.decodedSent, hasLength(3));
    for (final frame in ws.decodedSent) {
      expect(base64Decode(frame['data'] as String).length, 3200);
    }
  });

  test('handles audio, speech, interrupted, transcript, tool_status, expression, and screen_stream', () async {
    final audio = FakeLiveAudioBridge();
    late FakeWsChannel ws;

    final controller = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 't1'),
      apiProvider: () => null,
      audioBridge: audio,
      wsConnector: (_) => ws = FakeWsChannel(),
    );
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });

    await controller.startCall();
    ws.emitJson({
      'type': 'ready',
      'backend': 'openai_realtime',
      'model': 'gpt-4o-realtime',
      'sample_rate': 24000,
    });
    await _pumpMicrotasks();

    // Incoming PCM audio.
    final aiPcm = _pcmBytes(400, 4000);
    ws.emitJson({
      'type': 'audio',
      'data': base64Encode(aiPcm),
      'sample_rate': 24000,
    });
    await _pumpMicrotasks();
    expect(audio.playedPcm, hasLength(1));
    expect(audio.playedPcm.first.$1, aiPcm);
    expect(audio.playedPcm.first.$2, 24000);
    expect(controller.aiLevel, greaterThan(0.2));

    // Incoming TTS speech file.
    final mp3Bytes = Uint8List.fromList([1, 2, 3, 4]);
    ws.emitJson({
      'type': 'speech',
      'mime_type': 'audio/mpeg',
      'data': base64Encode(mp3Bytes),
    });
    await _pumpMicrotasks();
    expect(audio.playedFiles, hasLength(1));
    expect(audio.playedFiles.first.$1, mp3Bytes);
    expect(audio.playedFiles.first.$2, 'audio/mpeg');

    // Barge-in interrupted flushes playback and resets AI level.
    ws.emitJson({'type': 'interrupted'});
    await _pumpMicrotasks();
    expect(audio.clearPlaybackCalls, 1);
    expect(controller.aiLevel, 0.0);

    // Transcripts.
    ws.emitJson({'type': 'transcript', 'role': 'user', 'text': '안녕'});
    ws.emitJson({'type': 'transcript', 'role': 'assistant', 'text': '반가워요'});
    await _pumpMicrotasks();
    expect(controller.entries, hasLength(2));
    expect(controller.entries[0].isUser, isTrue);
    expect(controller.entries[1].isAssistant, isTrue);

    // Tool status running -> done.
    ws.emitJson({
      'type': 'tool_status',
      'name': 'kame_ask_node',
      'status': 'running',
    });
    await _pumpMicrotasks();
    expect(controller.runningTools, ['kame_ask_node']);
    expect(liveToolChipLabel('kame_ask_node'), contains('서버에 요청 중'));

    ws.emitJson({
      'type': 'tool_status',
      'name': 'kame_ask_node',
      'status': 'done',
      'summary': '완료됨',
    });
    await _pumpMicrotasks();
    expect(controller.runningTools, isEmpty);
    expect(controller.entries.last.isTool, isTrue);
    expect(controller.entries.last.text, '완료됨');

    // Expression is ignored gracefully.
    ws.emitJson({'type': 'expression', 'expression': 'happy'});
    await _pumpMicrotasks();
    expect(controller.status, LiveCallStatus.live);

    // Screen stream request is auto-declined.
    ws.emitJson({'type': 'screen_stream', 'active': true});
    await _pumpMicrotasks();
    expect(ws.decodedSent.last, {'type': 'screen_stream', 'active': false});

    // Direct CU request is auto-declined on mobile so spectator mode does not block CU tools.
    ws.emitJson({'type': 'direct_cu', 'active': true});
    await _pumpMicrotasks();
    expect(ws.decodedSent.last, {'type': 'spectator_mode', 'active': false});
  });

  test('toggleMute sends end_turn, sendText sends text, ended vs error exit cleanly', () async {
    final audio = FakeLiveAudioBridge();
    late FakeWsChannel ws;

    final controller = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 't1'),
      apiProvider: () => null,
      audioBridge: audio,
      wsConnector: (_) => ws = FakeWsChannel(),
    );
    addTearDown(() {
      controller.dispose();
      audio.dispose();
    });

    await controller.startCall();
    ws.emitJson({
      'type': 'ready',
      'backend': 'gemini_live',
      'model': 'gemini',
      'sample_rate': 24000,
    });
    await _pumpMicrotasks();

    // Send text.
    expect(controller.sendText('  확인해 줘  '), isTrue);
    expect(ws.decodedSent.last, {'type': 'text', 'text': '확인해 줘'});
    expect(controller.entries.last.text, '확인해 줘');
    expect(controller.sendText('   '), isFalse);

    // Mute sends end_turn and sets native mute flag.
    await controller.toggleMute();
    expect(controller.muted, isTrue);
    expect(audio.muteHistory, [true]);
    expect(ws.decodedSent.last, {'type': 'end_turn'});

    // Unmute does not send end_turn.
    final beforeCount = ws.decodedSent.length;
    await controller.toggleMute();
    expect(controller.muted, isFalse);
    expect(audio.muteHistory, [true, false]);
    expect(ws.decodedSent.length, beforeCount);

    // Speakerphone toggle.
    await controller.toggleSpeakerphone();
    expect(controller.speakerphone, isFalse);
    expect(audio.speakerHistory, [false]);

    // Clean server hangup (`ended`) returns to idle without error.
    ws.emitJson({'type': 'ended'});
    ws.closeFromServer();
    await _pumpMicrotasks();
    expect(controller.status, LiveCallStatus.idle);
    expect(controller.error, isNull);
    expect(audio.stopCalls, greaterThanOrEqualTo(1));

    // Second call ending with server `error` surfaces the error and stops audio.
    final stopsBefore = audio.stopCalls;
    await controller.startCall();
    ws.emitJson({'type': 'error', 'message': 'API 키가 올바르지 않습니다.'});
    ws.closeFromServer();
    await _pumpMicrotasks();
    expect(controller.status, LiveCallStatus.error);
    expect(controller.error, 'API 키가 올바르지 않습니다.');
    expect(audio.stopCalls, greaterThan(stopsBefore));
  });

  group('native events', () {
    late FakeLiveAudioBridge audio;
    late FakeWsChannel ws;
    late LiveCallController controller;

    setUp(() {
      audio = FakeLiveAudioBridge();
      controller = LiveCallController(
        connectionProvider: () =>
            const ServerConnection(url: 'http://100.64.0.10:7878', token: 't1'),
        apiProvider: () => null,
        audioBridge: audio,
        wsConnector: (_) => ws = FakeWsChannel(),
      );
    });
    tearDown(() {
      controller.dispose();
      audio.dispose();
    });

    Future<void> goLive() async {
      await controller.startCall();
      ws.emitJson({
        'type': 'ready',
        'backend': 'gemini_live',
        'model': 'gemini',
        'sample_rate': 24000,
      });
      await _pumpMicrotasks();
    }

    test('mic frames emitted while the audio starts are sent', () async {
      var listeningAtStart = false;
      audio.onStart = () {
        listeningAtStart = audio.micController.hasListener;
        audio.micController.add(
          LiveAudioMicEvent.mic(pcm: _pcmBytes(1600, 1000), level: 0.4),
        );
      };
      await goLive();

      expect(listeningAtStart, isTrue);
      expect(controller.micReceiving, isTrue);
      expect(ws.decodedSent.map((f) => f['type']), ['audio']);
    });

    test('an error emitted while the audio starts ends the call', () async {
      audio.onStart = () =>
          audio.micController.add(LiveAudioMicEvent.error('마이크 사용 불가'));
      await goLive();

      expect(controller.status, LiveCallStatus.error);
      expect(controller.error, '마이크 사용 불가');
      expect(ws.closed, isTrue);
    });

    test('notification actions mute, unmute, open the UI and hang up', () async {
      await goLive();
      var opened = 0;
      final sub = controller.openCallUiRequests.listen((_) => opened++);
      addTearDown(sub.cancel);

      audio.micController.add(LiveAudioMicEvent.control('toggle_mute'));
      await _pumpMicrotasks();
      expect(controller.muted, isTrue);
      audio.micController.add(LiveAudioMicEvent.control('toggle_mute'));
      await _pumpMicrotasks();
      expect(controller.muted, isFalse);
      // The native side is told, which updates its notification.
      expect(audio.muteHistory, [true, false]);

      audio.micController.add(LiveAudioMicEvent.control('open_call_ui'));
      await _pumpMicrotasks();
      expect(opened, 1);
      expect(controller.status, LiveCallStatus.live);

      audio.micController.add(LiveAudioMicEvent.control('end_call'));
      await _pumpMicrotasks();
      expect(controller.status, LiveCallStatus.idle);
      expect(controller.error, isNull);
      expect(audio.stopCalls, 1);
      expect(ws.closed, isTrue);
    });

    test('call notification needs a call and goes away with it', () async {
      await controller.showCallNotification();
      expect(audio.shownNotifications, isEmpty);

      await goLive();
      await controller.showCallNotification();
      await controller.showCallNotification();
      expect(audio.shownNotifications, [
        ('라이브 통화 진행 중', '탭하여 통화 화면으로 돌아가기'),
      ]);

      controller.endCall();
      await _pumpMicrotasks();
      expect(audio.cancelNotificationCalls, 1);
    });
  });

  group('reconnect', () {
    late FakeLiveAudioBridge audio;
    late List<FakeWsChannel> sockets;
    late List<Uri> uris;
    late LiveCallController controller;

    setUp(() {
      audio = FakeLiveAudioBridge();
      sockets = [];
      uris = [];
      controller = LiveCallController(
        connectionProvider: () =>
            const ServerConnection(url: 'http://100.64.0.10:7878', token: 't1'),
        apiProvider: () => null,
        audioBridge: audio,
        wsConnector: (uri) {
          uris.add(uri);
          sockets.add(FakeWsChannel());
          return sockets.last;
        },
        reconnectDelays: const [Duration(milliseconds: 5), Duration(milliseconds: 5)],
        connectTimeout: const Duration(milliseconds: 50),
      );
    });
    tearDown(() {
      controller.dispose();
      audio.dispose();
    });

    Future<void> wait([int ms = 20]) =>
        Future<void>.delayed(Duration(milliseconds: ms));

    Future<void> goLive() async {
      await controller.startCall();
      sockets.last.emitJson({'type': 'ready', 'backend': 'gemini_live'});
      await _pumpMicrotasks();
    }

    test('resumes with the same call_id and keeps the call going', () async {
      await goLive();
      sockets.last.emitJson({'type': 'transcript', 'role': 'user', 'text': '안녕'});
      await _pumpMicrotasks();

      sockets.last.closeFromServer();
      await _pumpMicrotasks();
      expect(controller.reconnecting, isTrue);
      expect(controller.status, LiveCallStatus.connecting);
      expect(controller.isActive, isTrue);
      expect(audio.stopCalls, 0);
      expect(controller.entries, hasLength(1));

      await wait();
      expect(sockets, hasLength(2));
      sockets.last.emitJson({'type': 'ready', 'backend': 'gemini_live'});
      await _pumpMicrotasks();
      expect(controller.status, LiveCallStatus.live);
      expect(controller.reconnecting, isFalse);
      expect(audio.startCalls, 1);
      expect(audio.stopCalls, 0);
      expect(uris[0].queryParameters['call_id'], isNotEmpty);
      expect(uris[1].queryParameters['call_id'], uris[0].queryParameters['call_id']);

      audio.micController.add(
        LiveAudioMicEvent.mic(pcm: _pcmBytes(1600, 1000), level: 0.4),
      );
      await _pumpMicrotasks();
      expect(sockets.last.decodedSent.single['type'], 'audio');

      controller.endCall();
      await wait();
      expect(sockets.last.sentCloseCode, 1000);
      expect(sockets.last.sentCloseReason, 'user_hangup');
      expect(sockets, hasLength(2));

      await controller.startCall();
      expect(
        uris.last.queryParameters['call_id'],
        isNot(uris.first.queryParameters['call_id']),
      );
    });

    for (final type in ['error', 'ended']) {
      test('a server $type does not reconnect', () async {
        await goLive();
        sockets.last.emitJson({'type': type, 'message': 'x'});
        sockets.last.closeFromServer();
        await wait();
        expect(sockets, hasLength(1));
        expect(controller.isActive, isFalse);
        expect(audio.stopCalls, 1);
      });
    }

    test('a drop before the first ready does not reconnect', () async {
      await controller.startCall();
      sockets.last.closeFromServer();
      await wait();
      expect(sockets, hasLength(1));
      expect(controller.status, LiveCallStatus.error);
    });

    test('fails once the retries, hung ones included, run out', () async {
      await goLive();
      sockets.last.closeFromServer();
      await wait(200);
      expect(sockets, hasLength(3));
      expect(controller.status, LiveCallStatus.error);
      expect(controller.reconnecting, isFalse);
      expect(audio.stopCalls, 1);
    });

    test('hanging up while reconnecting cancels the retry', () async {
      await goLive();
      sockets.last.closeFromServer();
      await _pumpMicrotasks();
      audio.micController.add(LiveAudioMicEvent.control('end_call'));
      await wait();
      expect(sockets, hasLength(1));
      expect(controller.status, LiveCallStatus.idle);
      expect(controller.reconnecting, isFalse);
      expect(audio.stopCalls, 1);
    });
  });

  test('HttpKameApi and controller handle live call history REST API', () async {
    final requests = <http.Request>[];
    final mockClient = MockClient((request) async {
      requests.add(request);
      if (request.method == 'GET' && request.url.path == '/api/v1/voice/live/calls') {
        return http.Response(
          jsonEncode([
            {
              'id': 'c1',
              'backend': 'gemini_live',
              'model': 'gemini-2.5-flash',
              'started_at': '2026-12-31T02:00:00Z',
              'ended_at': '2026-12-31T02:05:00Z',
              'end_reason': null,
              'entry_count': 2,
              'preview': '오늘 일정 알려줘',
            },
          ]),
          200,
          headers: {'content-type': 'application/json; charset=utf-8'},
        );
      }
      if (request.method == 'GET' && request.url.path == '/api/v1/voice/live/calls/c1') {
        return http.Response(
          jsonEncode({
            'call': {
              'id': 'c1',
              'backend': 'gemini_live',
              'model': 'gemini-2.5-flash',
              'started_at': '2026-12-31T02:00:00Z',
              'entry_count': 2,
              'preview': '오늘 일정 알려줘',
            },
            'entries': [
              {
                'id': 1,
                'kind': 'transcript',
                'role': 'user',
                'tool_name': null,
                'text': '오늘 일정 알려줘',
                'created_at': '2026-12-31T02:00:01Z',
              },
              {
                'id': 2,
                'kind': 'tool',
                'role': 'result',
                'tool_name': 'kame_ask_node',
                'text': '회의 1건',
                'created_at': '2026-12-31T02:00:02Z',
              },
            ],
          }),
          200,
          headers: {'content-type': 'application/json; charset=utf-8'},
        );
      }
      if (request.method == 'DELETE' && request.url.path == '/api/v1/voice/live/calls/c1') {
        return http.Response('', 204);
      }
      return http.Response(jsonEncode({'error': 'not found'}), 404);
    });

    final api = HttpKameApi(
      baseUrl: 'http://100.64.0.10:7878',
      token: 'tok',
      client: mockClient,
    );
    final audio = FakeLiveAudioBridge();
    final controller = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
      apiProvider: () => api,
      audioBridge: audio,
    );
    addTearDown(() {
      controller.dispose();
      audio.dispose();
      api.close();
    });

    await controller.loadCallHistory();
    expect(controller.calls, hasLength(1));
    expect(controller.calls.single.id, 'c1');
    expect(controller.calls.single.backendLabel, 'Gemini Live');

    final detail = await controller.loadCallDetail('c1');
    expect(detail.entries, hasLength(2));
    expect(detail.entries[0].isUser, isTrue);
    expect(detail.entries[1].isTool, isTrue);

    await controller.deleteCall('c1');
    expect(controller.calls, isEmpty);
    expect(requests.last.method, 'DELETE');
  });
}
