import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/app.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/voice/live_call_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/services/kame_ws.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';
import 'package:kame_mobile/widgets/computer_approval_banner.dart';

import 'live_call_controller_test.dart' show FakeWsChannel;
import 'support/fake_live_files.dart';

class _MemoryStorage implements AppStorage {
  _MemoryStorage({this.connection});

  ServerConnection? connection;
  NotificationPrefs prefs = const NotificationPrefs();

  @override
  Future<void> clearConnection() async {
    connection = null;
  }

  @override
  Future<ServerConnection?> loadConnection() async => connection;

  @override
  Future<NotificationPrefs> loadNotificationPrefs() async => prefs;

  @override
  Future<void> saveConnection(ServerConnection value) async {
    connection = value;
  }

  @override
  Future<void> saveNotificationPrefs(NotificationPrefs value) async {
    prefs = value;
  }
}

class _FakeApi with FakeLiveFiles implements KameApi {
  _FakeApi({
    List<Node>? nodes,
    List<Worker>? workers,
    List<PermissionRequest>? pendingPermissions,
    QuotaSnapshot? quotas,
  }) : nodes = nodes ?? _defaultNodes,
       workers = workers ?? _defaultWorkers,
       pendingPermissions = pendingPermissions ?? _defaultPermissions,
       quotas = quotas ?? _defaultQuotas;

  final List<Node> nodes;
  final List<Worker> workers;
  final List<PermissionRequest> pendingPermissions;
  final QuotaSnapshot quotas;

  final List<String> wokenIds = [];
  final List<String> pingedIds = [];
  int quotaRefreshCalls = 0;
  final computerControls = <(String, String, String?)>[];

  @override
  Future<void> controlComputer(
    String nodeId, {
    required String action,
    String? approvalId,
    String? instruction,
  }) async {
    computerControls.add((nodeId, action, approvalId));
  }

  static const List<Node> _defaultNodes = [
    Node(
      id: 'n1',
      name: 'turtleserver',
      os: 'linux',
      isMainHost: true,
      mode: 'hub',
      accentColor: '#4db08c',
    ),
    Node(
      id: 'n2',
      name: 'game_pc',
      os: 'windows',
      isMainHost: false,
      mode: 'offline',
      accentColor: '#4db08c',
      wolEnabled: true,
    ),
  ];

  static final List<Worker> _defaultWorkers = [
    Worker(
      id: 'w1',
      title: '메일 UI 검토',
      status: 'running',
      nodeId: 'n1',
      aiProfileId: 'claude',
      startedAt: DateTime.now()
          .subtract(const Duration(minutes: 3))
          .toUtc()
          .toIso8601String(),
    ),
  ];

  static const List<PermissionRequest> _defaultPermissions = [
    PermissionRequest(
      id: 'perm1',
      sessionId: 's1',
      nodeId: 'n1',
      aiProfileId: 'claude',
      toolName: 'bash',
      prompt: 'python -m pytest tests',
      status: 'pending',
      createdAt: '2026-12-30T09:00:00Z',
    ),
  ];

  static const QuotaSnapshot _defaultQuotas = QuotaSnapshot(
    nodeId: 'n1',
    fetchedAt: '2026-12-30T09:00:00Z',
    providers: [
      ProviderQuota(
        provider: 'anthropic',
        name: 'Claude',
        status: 'live',
        buckets: [
          QuotaWindow(
            id: 'c5',
            label: '5시간',
            window: '5h',
            usedPercent: 36,
            remainingPercent: 64,
            resetAt: '2026-12-30T13:20:00Z',
          ),
          QuotaWindow(
            id: 'cw',
            label: '주간',
            window: 'weekly',
            usedPercent: 88,
            remainingPercent: 12,
            resetAt: '2027-01-04T09:00:00Z',
          ),
        ],
      ),
      ProviderQuota(
        provider: 'openai',
        name: 'Codex',
        status: 'live',
        buckets: [
          QuotaWindow(
            id: 'o5',
            label: '5시간',
            window: '5h',
            usedPercent: 69,
            remainingPercent: 31,
            resetAt: '2026-12-30T12:05:00Z',
          ),
        ],
      ),
    ],
  );

  @override
  Future<HealthInfo> health() async =>
      const HealthInfo(service: 'kame-core', version: '0.5.3');

  @override
  Future<Node> getOwnNode() async => nodes.first;

  @override
  Future<List<Node>> listNodes() async => nodes;

  @override
  Future<NodePingResult> pingNode(String id) async {
    pingedIds.add(id);
    return const NodePingResult(
      ok: true,
      status: 'ok',
      latencyMs: 24,
      message: 'ok',
    );
  }

  @override
  Future<WolResult> wakeNode(String id) async {
    wokenIds.add(id);
    return const WolResult(
      ok: true,
      sentFrom: ['n1'],
      failed: [],
      message: 'game_pc 켜기 신호를 보냈습니다.',
    );
  }

  @override
  Future<List<Worker>> listWorkers() async => workers;

  @override
  Future<Worker> getWorker(String id) async =>
      workers.firstWhere((w) => w.id == id);

  @override
  Future<Worker> cancelWorker(String id) async =>
      throw UnimplementedError();

  @override
  Future<List<Project>> listProjects() async => const [];

  @override
  Future<List<AiProfile>> listProfiles() async => const [
    AiProfile(
      id: 'claude',
      name: 'Claude',
      color: '#4db08c',
      backendType: 'cli',
      provider: 'anthropic',
      model: 'sonnet',
    ),
  ];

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
  Future<List<PermissionRequest>> listPendingPermissions() async =>
      pendingPermissions;

  @override
  Future<void> decidePermission(String id, String decision) async {}

  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async {
    if (refresh) quotaRefreshCalls++;
    return quotas;
  }

  @override
  Future<QuotaSnapshot> getNodeQuotas(String nodeId, {bool refresh = false}) async =>
      quotas;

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
  Future<List<LiveCallSummary>> listLiveCalls() async => const [];

  @override
  Future<LiveCallDetail> getLiveCall(String id) async =>
      throw UnimplementedError();

  @override
  Future<void> deleteLiveCall(String id) async {}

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

Future<AppController> _pumpApp(WidgetTester tester, _FakeApi api, _MemoryStorage storage) async {
  final controller = AppController(
    storage: storage,
    apiFactory: (_) => api,
    initialConnection: storage.connection,
  );
  await controller.initialize();
  await tester.pumpWidget(KameApp(controller: controller));
  await tester.pumpAndSettle();
  return controller;
}

void main() {
  testWidgets('reconnecting restores the pending computer approval from the snapshot', (tester) async {
    const connection = ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok');
    final sockets = <FakeWsChannel>[];
    final api = _FakeApi();
    final controller = AppController(
      storage: _MemoryStorage(connection: connection),
      initialConnection: connection,
      apiFactory: (_) => api,
      wsFactory: (c) => KameWsClient(
        baseUrl: c.url,
        token: c.token,
        connector: (_) {
          final channel = FakeWsChannel();
          sockets.add(channel);
          return channel;
        },
      ),
    );
    await controller.initialize();
    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();
    const pending = {
      'type': 'computer.status',
      'data': {
        'node_id': 'n1',
        'state': 'confirming',
        'approval_id': 'pending',
        'confirm_prompt': '파일을 삭제할까요?',
      },
    };
    sockets.single.emitJson(pending);
    await tester.pumpAndSettle();
    expect(find.text('승인'), findsOneWidget);
    sockets.single.closeFromServer();
    await tester.pumpAndSettle();
    expect(find.text('승인'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(sockets, hasLength(2));
    sockets.last.emitJson(pending);
    await tester.pumpAndSettle();
    await tester.tap(find.text('승인'));
    await tester.pumpAndSettle();
    expect(api.computerControls, [('n1', 'approve', 'pending')]);
    await tester.pumpWidget(const SizedBox.shrink());
    controller.dispose();
  });

  testWidgets('the computer approval stays above pushed routes and the keyboard', (tester) async {
    tester.view
      ..devicePixelRatio = 1
      ..physicalSize = const Size(390, 844)
      ..padding = const FakeViewPadding(top: 47)
      ..viewPadding = const FakeViewPadding(top: 47);
    addTearDown(tester.view.reset);
    final api = _FakeApi();
    final controller = await _pumpApp(
      tester,
      api,
      _MemoryStorage(
        connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
      ),
    );
    final navigator = tester.state<NavigatorState>(find.byType(Navigator).first);
    navigator.push(
      MaterialPageRoute<void>(
        builder: (_) => LiveCallScreen(liveCall: controller.liveCall, appController: controller),
      ),
    );
    await tester.pumpAndSettle();
    final top = tester.getTopLeft(find.byType(LiveCallScreen)).dy;

    Future<void> ask(String id) async {
      controller.handleWsEvent(WsEvent(type: 'computer.status', data: {
        'node_id': 'n1',
        'state': 'confirming',
        'approval_id': id,
        'confirm_prompt': '메일 앱에서 보내기를 누를까요?',
      }));
      await tester.pumpAndSettle();
    }

    await ask('first');
    // The call screen is still open, and below the banner instead of under it.
    expect(find.byType(LiveCallScreen), findsOneWidget);
    expect(find.text('메일 앱에서 보내기를 누를까요?').hitTestable(), findsOneWidget);
    final banner = tester.getRect(find.byType(ComputerApprovalBanner));
    expect(tester.getTopLeft(find.byType(LiveCallScreen)).dy, banner.bottom);
    expect(tester.getTopLeft(find.text('turtleserver · 컴퓨터 작업 승인')).dy, greaterThan(47));
    await tester.tap(find.text('승인'));
    await tester.pump();
    // The server has not told the next state yet; a second tap sends nothing.
    await tester.tap(find.text('승인'));
    await tester.pumpAndSettle();
    expect(api.computerControls, [('n1', 'approve', 'first')]);

    tester.view.viewInsets = const FakeViewPadding(bottom: 336);
    await ask('second');
    expect(tester.takeException(), isNull);
    await tester.tap(find.text('거절'));
    await tester.pumpAndSettle();
    expect(api.computerControls.last, ('n1', 'reject', 'second'));
    tester.view.resetViewInsets();

    // A modal route does not cover it either.
    showDialog<void>(context: navigator.context, builder: (_) => const AlertDialog(title: Text('대화상자')));
    await ask('third');
    expect(find.text('대화상자'), findsOneWidget);
    await tester.tap(find.text('승인'));
    await tester.pumpAndSettle();
    expect(api.computerControls.last, ('n1', 'approve', 'third'));
    expect(find.text('대화상자'), findsOneWidget);

    controller.handleWsEvent(const WsEvent(type: 'computer.status', data: {'node_id': 'n1', 'state': 'aborted'}));
    await tester.pumpAndSettle();
    expect(find.text('승인'), findsNothing);
    expect(tester.getTopLeft(find.byType(LiveCallScreen)).dy, top);
  });

  testWidgets('Computer controls use the current approval and clear on idle', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage(
      connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
    );
    final controller = await _pumpApp(tester, api, storage);
    Future<void> show(String state, [String? id]) async {
      controller.handleWsEvent(WsEvent(type: 'computer.status', data: {
        'node_id': 'n1',
        'state': state,
        'approval_id': id,
        'confirm_prompt': '파일을 삭제할까요?',
        'status_text': '화면 확인 중',
      }));
      await tester.pumpAndSettle();
    }

    await show('confirming', 'first');
    expect(find.text('turtleserver · 컴퓨터 작업 승인'), findsOneWidget);
    expect(find.text('파일을 삭제할까요?'), findsOneWidget);
    await tester.tap(find.text('거절'));
    await show('confirming', 'next');
    await tester.tap(find.text('승인'));
    await show('running');
    await tester.tap(find.text('중단'));
    await show('idle');
    expect(find.text('turtleserver · 화면 확인 중'), findsOneWidget);
    await tester.tap(find.byIcon(Icons.close));
    await tester.pumpAndSettle();
    expect(find.text('turtleserver · 화면 확인 중'), findsNothing);
    expect(find.text('중단'), findsNothing);
    expect(api.computerControls, [
      ('n1', 'reject', 'first'),
      ('n1', 'approve', 'next'),
      ('n1', 'abort', null),
    ]);
  });

  testWidgets('5-tab shell renders Korean labels and pending approval badge', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage(
      connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
    );
    await _pumpApp(tester, api, storage);

    expect(find.text('서버'), findsWidgets);
    expect(find.text('채팅'), findsOneWidget);
    expect(find.text('라이프'), findsOneWidget);
    expect(find.text('사용량'), findsOneWidget);
    expect(find.text('설정'), findsOneWidget);
    expect(find.text('1'), findsOneWidget);
  });

  testWidgets('Server list shows online count and triggers WOL wake', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage(
      connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
    );
    await _pumpApp(tester, api, storage);

    expect(find.text('2대 중 1대 연결됨'), findsOneWidget);
    expect(find.text('turtleserver'), findsOneWidget);
    expect(find.text('메인 호스트, 작업 1개 실행 중'), findsOneWidget);
    expect(find.text('game_pc'), findsOneWidget);

    await tester.tap(find.text('켜기'));
    await tester.pumpAndSettle();

    expect(api.wokenIds, ['n2']);
    expect(find.text('game_pc 켜기 신호를 보냈습니다.'), findsOneWidget);
  });

  testWidgets('Server detail displays fallback metrics, workers, and runs ping', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage(
      connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
    );
    await _pumpApp(tester, api, storage);

    await tester.tap(find.text('turtleserver'));
    await tester.pumpAndSettle();

    expect(find.text('연결됨'), findsOneWidget);
    expect(find.text('0.5.3'), findsOneWidget);
    expect(find.text('서버 지표 준비 중'), findsOneWidget);
    expect(find.text('메일 UI 검토'), findsOneWidget);

    await tester.tap(find.text('연결 테스트'));
    await tester.pumpAndSettle();

    expect(api.pingedIds, ['n1']);
    expect(find.text('24ms'), findsOneWidget);
  });

  testWidgets('Quotas screen shows thresholds and refreshes', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage(
      connection: const ServerConnection(url: 'http://100.64.0.10:7878', token: 'tok'),
    );
    await _pumpApp(tester, api, storage);

    await tester.tap(find.text('사용량'));
    await tester.pumpAndSettle();

    expect(find.text('Claude'), findsOneWidget);
    expect(find.text('Codex'), findsOneWidget);
    expect(find.text('64% 남음'), findsOneWidget);
    expect(find.text('12% 남음'), findsOneWidget);
    expect(find.text('31% 남음'), findsOneWidget);
    expect(kameQuotaColor(64), KameColors.shell);
    expect(kameQuotaColor(31), KameColors.warn);
    expect(kameQuotaColor(12), KameColors.danger);

    await tester.tap(find.byTooltip('새로고침'));
    await tester.pumpAndSettle();
    expect(api.quotaRefreshCalls, 1);
  });

  testWidgets('Settings applies pairing code and persists all 7 notification toggles', (tester) async {
    final api = _FakeApi();
    final storage = _MemoryStorage();
    final controller = await _pumpApp(tester, api, storage);

    await tester.tap(find.text('설정'));
    await tester.pumpAndSettle();

    await tester.enterText(
      find.byKey(const Key('settings.pair_field')),
      'kame://pair?host=100.64.0.10:7878&name=turtleserver&os=linux&token=pairtok',
    );
    await tester.tap(find.byKey(const Key('settings.pair_connect_button')));
    await tester.pumpAndSettle();

    expect(find.text('turtleserver에 연결했습니다.'), findsOneWidget);

    expect(storage.connection?.url, 'http://100.64.0.10:7878');
    expect(storage.connection?.token, 'pairtok');

    await tester.tap(find.text('알림'));
    await tester.pumpAndSettle();

    expect(find.text('도구 실행 승인'), findsOneWidget);
    expect(find.text('답변 완료'), findsOneWidget);
    expect(find.text('작업 완료와 실패'), findsOneWidget);
    expect(find.text('서버 연결 끊김'), findsOneWidget);
    expect(find.text('토큰 부족'), findsOneWidget);
    expect(find.text('새 메일'), findsOneWidget);
    expect(find.text('일정 미리 알림'), findsOneWidget);

    final switches = find.byType(Switch);
    // One for each of the two servers below "서버 연결 끊김".
    expect(switches, findsNWidgets(7 + 2));

    // Toggle "새 메일" on.
    await tester.tap(switches.at(5 + 2));
    await tester.pumpAndSettle();
    expect(controller.notificationPrefs.newMail, isTrue);
    expect(storage.prefs.newMail, isTrue);
  });
}
