import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/voice/live_call_screen.dart';
import 'package:kame_mobile/screens/voice/live_files_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/live_audio_bridge.dart';
import 'package:kame_mobile/services/live_file_picker.dart';
import 'package:kame_mobile/state/live_call_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';
import 'package:kame_mobile/widgets/kame_markdown.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import 'support/fake_live_files.dart';

final Uint8List _png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk'
  'YPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
);

const _note = {
  'id': 'n/1',
  'name': 'idea.md',
  'title': '아이디어',
  'kind': 'note',
  'source': 'dictation',
  'mime_type': 'text/markdown',
  'size_bytes': 2048,
  'created_at': '2026-12-31T01:00:00Z',
  'updated_at': '2026-12-31T01:05:00Z',
  'project': 'kame-shell',
  'node': 'node-a',
  'preview': '첫 줄 미리보기',
};

const _zip = {
  'id': 'f1',
  'name': 'logs.zip',
  'title': null,
  'kind': 'file',
  'source': 'ai',
  'mime_type': 'application/zip',
  'size_bytes': 10,
  'created_at': '2026-12-31T01:00:00Z',
  'updated_at': '2026-12-31T01:00:00Z',
  'project': null,
  'node': null,
  'preview': null,
};

const _projects = [
  Project(
    id: 'p1',
    nodeId: 'node-a',
    name: 'kame-shell',
    rootPath: '/a',
    kind: 'git',
  ),
  Project(id: 'p2', nodeId: 'node-a', name: 'other', rootPath: '/b', kind: 'git'),
];

class _Api with FakeLiveFiles implements KameApi {
  _Api() {
    liveFiles.addAll([LiveFileItem.fromJson(_note), LiveFileItem.fromJson(_zip)]);
    liveTexts['n/1'] = '# 제목\n본문';
  }

  @override
  Future<List<Project>> listProjects() async => _projects;

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Audio implements LiveAudioBridge {
  @override
  Stream<LiveAudioMicEvent> get micEvents => const Stream.empty();
  @override
  Future<bool> requestPermission() async => true;
  @override
  Future<void> start({
    int inputSampleRate = 16000,
    int outputSampleRate = 24000,
    bool speakerphone = true,
  }) async {}
  @override
  Future<void> stop() async {}
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Ws implements WebSocketChannel {
  final StreamController<dynamic> _in = StreamController<dynamic>();
  final List<Map<String, dynamic>> sent = [];

  void emit(Map<String, dynamic> json) => _in.add(jsonEncode(json));

  @override
  Stream<dynamic> get stream => _in.stream;
  @override
  late final WebSocketSink sink = _Sink(sent);
  @override
  Future<void> get ready async {}
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Sink implements WebSocketSink {
  _Sink(this.sent);
  final List<Map<String, dynamic>> sent;

  @override
  void add(dynamic data) =>
      sent.add(jsonDecode(data as String) as Map<String, dynamic>);
  @override
  Future<dynamic> close([int? closeCode, String? closeReason]) async {}
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Rig {
  _Rig() {
    call = LiveCallController(
      connectionProvider: () =>
          const ServerConnection(url: 'http://100.64.0.10:7878', token: 't'),
      apiProvider: () => api,
      audioBridge: _Audio(),
      wsConnector: (_) => ws,
    );
    addTearDown(call.dispose);
  }

  final _Api api = _Api();
  final _Ws ws = _Ws();
  late final LiveCallController call;

  Future<void> goLive() async {
    await call.startCall();
    ws.emit({'type': 'ready', 'backend': 'gemini_live', 'model': 'm'});
  }
}

Future<void> _show(WidgetTester tester, Widget home) async {
  tester.view.physicalSize = const Size(420, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(MaterialApp(theme: buildKameTheme(), home: home));
  await tester.pumpAndSettle();
}

PickedLocalFile _picked(String name, String mime, [Uint8List? bytes]) =>
    PickedLocalFile(name: name, mimeType: mime, bytes: bytes ?? _png);

Finder _key(String key) => find.byKey(Key(key));

void main() {
  test('models read all fields and tolerate missing ones', () {
    final note = LiveFileItem.fromJson(_note);
    expect(note.toJson(), _note);
    expect(note.isNote, isTrue);
    expect(note.displayName, '아이디어');
    expect(note.sourceLabel, '받아쓰기');
    expect(LiveFileItem.fromJson(_zip).displayName, 'logs.zip');
    expect(LiveFileItem.fromJson(const {}).sizeBytes, 0);
    expect(LiveFileDetail.fromJson({'item': _zip, 'text': null}).text, isNull);
    final sent = DispatchLiveFileResponse.fromJson(const {
      'mode': 'worker',
      'worker_id': 'w1',
      'message': 'ok',
    });
    expect((sent.mode, sent.workerId, sent.sessionId), ('worker', 'w1', null));
  });

  test('API calls follow the contract', () async {
    final requests = <http.Request>[];
    final api = HttpKameApi(
      baseUrl: 'http://100.64.0.10:7878',
      token: 'tok',
      client: MockClient((request) async {
        requests.add(request);
        final path = request.url.path;
        if (request.method == 'DELETE') return http.Response('', 204);
        if (path.endsWith('/download')) return http.Response.bytes(_png, 200);
        final Object body = path.endsWith('/dispatch')
            ? {'mode': 'chat', 'session_id': 's1', 'message': 'ok'}
            : path.endsWith('/files')
            ? (request.method == 'GET' ? [_note] : _zip)
            : {'item': _note, 'text': 'x'};
        return http.Response.bytes(utf8.encode(jsonEncode(body)), 200);
      }),
    );
    expect((await api.listLiveFiles()).single.id, 'n/1');
    expect((await api.getLiveFile('n/1')).text, 'x');
    await api.uploadLiveFile(name: 'a.png', mimeType: 'image/png', bytes: _png);
    await api.updateLiveFile('n/1', 'new');
    expect(await api.downloadLiveFileBytes('n/1'), _png);
    await api.deleteLiveFile('n/1');
    final sent = await api.dispatchLiveFile('n/1', projectId: 'p1');
    expect(sent.sessionId, 's1');

    const root = '/api/v1/voice/live/files';
    expect(
      [for (final r in requests) '${r.method} ${r.url.path}'],
      [
        'GET $root',
        'GET $root/n%2F1',
        'POST $root',
        'PUT $root/n%2F1',
        'GET $root/n%2F1/download',
        'DELETE $root/n%2F1',
        'POST $root/n%2F1/dispatch',
      ],
    );
    expect(
      requests.every((r) => r.headers['Authorization'] == 'Bearer tok'),
      isTrue,
    );
    expect(jsonDecode(requests[2].body), {
      'name': 'a.png',
      'mime_type': 'image/png',
      'data_base64': base64Encode(_png),
    });
    expect(jsonDecode(requests[3].body), {'content': 'new'});
    expect(jsonDecode(requests[6].body), {'project_id': 'p1', 'mode': 'chat'});
  });

  group('LiveCallController', () {
    test('follows note_recording until the call ends', () async {
      final rig = _Rig();
      await rig.goLive();
      rig.ws.emit({
        'type': 'note_recording',
        'active': true,
        'target': 'kame-shell',
      });
      await pumpEventQueue();
      expect(rig.call.noteRecording, isTrue);
      expect(rig.call.noteTarget, 'kame-shell');

      rig.ws.emit({'type': 'note_recording', 'active': false, 'target': 'x'});
      await pumpEventQueue();
      expect(rig.call.noteRecording, isFalse);
      expect(rig.call.noteTarget, isNull);

      rig.ws.emit({'type': 'note_recording', 'active': true});
      await pumpEventQueue();
      expect(rig.call.noteRecording, isTrue);
      rig.call.endCall();
      expect(rig.call.noteRecording, isFalse);
    });

    test('counts each new file once, and not those of this device', () async {
      final rig = _Rig();
      await rig.goLive();
      rig.ws.emit({'type': 'file_added', 'file': _note});
      rig.ws.emit({'type': 'file_added', 'file': _note});
      rig.ws.emit({'type': 'file_added', 'file': 'broken'});
      await pumpEventQueue();
      expect(rig.call.unreadFileCount, 1);
      expect(rig.call.latestFile?.id, 'n/1');
      rig.call.clearUnreadFiles();
      expect(rig.call.unreadFileCount, 0);

      // The event may come before or after the file is sent.
      final own = {..._zip, 'source': 'user'};
      rig.ws.emit({'type': 'file_added', 'file': own});
      await pumpEventQueue();
      expect(rig.call.unreadFileCount, 1);
      expect(rig.call.sendFileToCall(LiveFileItem.fromJson(own)), isTrue);
      expect(rig.call.unreadFileCount, 0);
      rig.ws.emit({'type': 'file_added', 'file': own});
      await pumpEventQueue();
      expect(rig.call.unreadFileCount, 0);

      // More was dictated into a note that had been sent.
      expect(rig.call.sendFileToCall(LiveFileItem.fromJson(_note)), isTrue);
      rig.ws.emit({'type': 'file_added', 'file': _note});
      await pumpEventQueue();
      expect(rig.call.unreadFileCount, 1);
    });

    test('sends small images themselves, and mentions other files', () async {
      final rig = _Rig();
      final image = LiveFileItem.fromJson({
        ..._zip,
        'name': 'a.png',
        'mime_type': 'image/png',
      });
      expect(rig.call.sendFileToCall(image, imageBytes: _png), isFalse);
      await rig.goLive();
      await pumpEventQueue();

      expect(
        rig.call.sendFileToCall(image, text: '이거 봐', imageBytes: _png),
        isTrue,
      );
      expect(rig.ws.sent[0], {
        'type': 'image',
        'mime_type': 'image/png',
        'data': base64Encode(_png),
        'name': 'a.png',
      });
      expect(rig.ws.sent[1]['type'], 'text');
      expect(rig.ws.sent[1]['text'], allOf(contains('f1'), contains('이거 봐')));
      expect(rig.call.entries.last.text, '📎 a.png\n이거 봐');

      rig.ws.sent.clear();
      final large = Uint8List(LiveCallController.maxCallImageBytes + 1);
      expect(rig.call.sendFileToCall(image, imageBytes: large), isTrue);
      expect(rig.ws.sent.single['type'], 'text');
    });

    test('labels the live file tools', () {
      expect(liveToolChipLabel('kame_voice_note'), '⚡ 음성 메모 처리 중…');
      expect(liveToolChipLabel('kame_live_file'), '⚡ 라이브 파일 처리 중…');
    });
  });

  group('LiveFilesScreen', () {
    testWidgets('lists and filters', (tester) async {
      final rig = _Rig();
      await _show(tester, LiveFilesScreen(liveCall: rig.call));
      expect(find.text('라이브 보관함'), findsOneWidget);
      expect(find.text('아이디어'), findsOneWidget);
      expect(find.text('받아쓰기'), findsOneWidget);
      expect(find.text('kame-shell'), findsOneWidget);
      expect(find.text('첫 줄 미리보기'), findsOneWidget);
      expect(find.textContaining('2.0KB'), findsOneWidget);
      expect(_key('live_files.in_call_strip'), findsNothing);

      await tester.tap(_key('live_files.filter.file'));
      await tester.pumpAndSettle();
      expect(find.text('아이디어'), findsNothing);
      expect(find.text('logs.zip'), findsOneWidget);
      await tester.tap(_key('live_files.filter.note'));
      await tester.pumpAndSettle();
      expect(find.text('아이디어'), findsOneWidget);
      expect(find.text('logs.zip'), findsNothing);
    });

    testWidgets('uploads, and refuses what is too large', (tester) async {
      final rig = _Rig();
      PickedLocalFile? next = _picked('a.txt', 'text/plain');
      await _show(
        tester,
        LiveFilesScreen(liveCall: rig.call, pickFile: () async => next),
      );
      await tester.tap(_key('live_files.upload_button'));
      await tester.pumpAndSettle();
      expect(find.text('a.txt'), findsOneWidget);
      expect(rig.ws.sent, isEmpty);

      next = _picked('big.bin', 'x/y', Uint8List(maxLiveFileBytes + 1));
      await tester.tap(_key('live_files.upload_button'));
      await tester.pumpAndSettle();
      expect(find.textContaining(liveFileTooLargeMessage), findsOneWidget);
      expect(rig.api.liveFiles, hasLength(3));

      next = null;
      await tester.tap(_key('live_files.upload_button'));
      await tester.pumpAndSettle();
      expect(rig.api.liveFiles, hasLength(3));
    });

    testWidgets('uploads into a live call and shows files as they arrive', (
      tester,
    ) async {
      final rig = _Rig();
      await rig.goLive();
      await _show(
        tester,
        LiveFilesScreen(
          liveCall: rig.call,
          pickFile: () async => _picked('a.png', 'image/png'),
        ),
      );
      expect(_key('live_files.in_call_strip'), findsOneWidget);
      await tester.tap(_key('live_files.upload_button'));
      await tester.pumpAndSettle();
      expect([for (final m in rig.ws.sent) m['type']], ['image', 'text']);

      final added = {..._zip, 'id': 'f9', 'name': 'report.pdf'};
      rig.api.liveFiles.add(LiveFileItem.fromJson(added));
      rig.ws.emit({'type': 'file_added', 'file': added});
      await tester.pumpAndSettle();
      expect(find.text('report.pdf'), findsOneWidget);
      expect(rig.call.unreadFileCount, 0);
      // Stops its timers.
      rig.call.endCall();
    });

    testWidgets('edits a note, and asks before dropping changes', (
      tester,
    ) async {
      final rig = _Rig();
      await _show(tester, LiveFilesScreen(liveCall: rig.call));
      await tester.tap(find.text('아이디어'));
      await tester.pumpAndSettle();
      expect(find.byType(KameMarkdown), findsOneWidget);
      expect(_key('live_file.send_to_call_button'), findsNothing);

      await tester.tap(_key('live_file.edit_button'));
      await tester.pumpAndSettle();
      await tester.enterText(_key('live_file.editor'), '새 내용');
      await tester.pump();
      await tester.tap(find.byType(BackButton));
      await tester.pumpAndSettle();
      expect(find.text('저장하지 않은 내용이 사라집니다.'), findsOneWidget);
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.text('취소'),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(_key('live_file.save_button'));
      await tester.pumpAndSettle();
      expect(rig.api.liveTexts['n/1'], '새 내용');
      expect(_key('live_file.editor'), findsNothing);
      expect(tester.widget<KameMarkdown>(find.byType(KameMarkdown)).data, '새 내용');
    });

    testWidgets('copies the text', (tester) async {
      final rig = _Rig();
      String? copied;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method == 'Clipboard.setData') {
            copied = (call.arguments as Map)['text'] as String;
          }
          return null;
        },
      );
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          SystemChannels.platform,
          null,
        ),
      );
      await _show(
        tester,
        LiveFileDetailScreen(
          liveCall: rig.call,
          item: rig.api.liveFiles.first,
        ),
      );
      await tester.tap(_key('live_file.copy_button'));
      await tester.pumpAndSettle();
      expect(copied, '# 제목\n본문');
    });

    testWidgets('dispatches to a project', (tester) async {
      final rig = _Rig();
      await _show(
        tester,
        LiveFileDetailScreen(
          liveCall: rig.call,
          item: rig.api.liveFiles.first,
        ),
      );
      await tester.tap(_key('live_file.dispatch_button'));
      await tester.pumpAndSettle();
      // The project of the note is chosen already.
      expect(find.byIcon(Icons.check), findsWidgets);
      await tester.tap(_key('live_file.dispatch.project.p2'));
      await tester.tap(find.text('워커'));
      await tester.enterText(_key('live_file.dispatch.instruction'), ' 정리해 줘 ');
      await tester.pumpAndSettle();
      await tester.tap(_key('live_file.dispatch.submit'));
      await tester.pumpAndSettle();
      expect(rig.api.dispatched.single, {
        'id': 'n/1',
        'project_id': 'p2',
        'node_id': 'node-a',
        'mode': 'worker',
        'instruction': '정리해 줘',
      });
      expect(find.text('전달했습니다'), findsOneWidget);
    });

    testWidgets('shows metadata of binaries and deletes after confirmation', (
      tester,
    ) async {
      final rig = _Rig();
      await _show(tester, LiveFilesScreen(liveCall: rig.call));
      await tester.tap(find.text('logs.zip'));
      await tester.pumpAndSettle();
      expect(_key('live_file.metadata'), findsOneWidget);
      expect(_key('live_file.edit_button'), findsNothing);
      expect(_key('live_file.copy_button'), findsNothing);

      await tester.tap(_key('live_file.delete_button'));
      await tester.pumpAndSettle();
      expect(rig.api.liveFiles, hasLength(2));
      await tester.tap(find.widgetWithText(FilledButton, '삭제'));
      await tester.pumpAndSettle();
      expect(rig.api.liveFiles.single.id, 'n/1');
      expect(find.text('라이브 보관함'), findsOneWidget);
      expect(find.text('logs.zip'), findsNothing);
    });

    testWidgets('shows an image and sends it into the call', (tester) async {
      final rig = _Rig();
      await rig.goLive();
      final item = await rig.api.uploadLiveFile(
        name: 'a.png',
        mimeType: 'image/png',
        bytes: _png,
      );
      await _show(tester, LiveFileDetailScreen(liveCall: rig.call, item: item));
      expect(_key('live_file.image'), findsOneWidget);
      expect(find.byType(InteractiveViewer), findsOneWidget);
      await tester.tap(_key('live_file.send_to_call_button'));
      await tester.pumpAndSettle();
      expect([for (final m in rig.ws.sent) m['type']], ['image', 'text']);
      // Stops its timers.
      rig.call.endCall();
    });
  });

  group('LiveCallScreen', () {
    testWidgets('attaches a file to the call', (tester) async {
      final rig = _Rig();
      await _show(
        tester,
        LiveCallScreen(
          liveCall: rig.call,
          pickFile: () async => _picked('memo.pdf', 'application/pdf'),
        ),
      );
      expect(_key('live_call.attach_button'), findsNothing);
      await rig.goLive();
      await tester.pumpAndSettle();
      await tester.tap(_key('live_call.attach_button'));
      await tester.pumpAndSettle();
      expect(rig.api.liveFiles.first.name, 'memo.pdf');
      expect(rig.ws.sent.single['type'], 'text');
      expect(rig.ws.sent.single['text'], contains('memo.pdf'));
      expect(find.text('memo.pdf 파일을 통화로 보냈습니다.'), findsOneWidget);
      // Stops its timers.
      rig.call.endCall();
    });

    testWidgets('shows the MD badge, and unread files until they are seen', (
      tester,
    ) async {
      final rig = _Rig();
      await _show(tester, LiveCallScreen(liveCall: rig.call));
      await rig.goLive();
      rig.ws.emit({
        'type': 'note_recording',
        'active': true,
        'target': 'kame-shell',
      });
      rig.ws.emit({'type': 'file_added', 'file': _note});
      await tester.pumpAndSettle();
      expect(find.text('MD 기록 중 · kame-shell'), findsOneWidget);
      Badge badge() => tester.widget<Badge>(_key('live_call.files_badge'));
      expect(badge().isLabelVisible, isTrue);

      await tester.tap(_key('live_call.files_button'));
      await tester.pumpAndSettle();
      expect(find.byType(LiveFilesScreen), findsOneWidget);
      await tester.tap(find.byType(BackButton));
      rig.ws.emit({'type': 'note_recording', 'active': false});
      await tester.pumpAndSettle();
      expect(badge().isLabelVisible, isFalse);
      expect(_key('live_call.note_recording'), findsNothing);
      // Stops its timers.
      rig.call.endCall();
    });
  });
}
