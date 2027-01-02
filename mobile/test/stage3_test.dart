import 'dart:convert';

import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:kame_mobile/app.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/chat/chat_tab_screen.dart';
import 'package:kame_mobile/screens/servers/server_detail_screen.dart';
import 'package:kame_mobile/screens/settings/notification_settings_screen.dart';
import 'package:kame_mobile/screens/settings/settings_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/notification_service.dart';
import 'package:kame_mobile/services/push_service.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';
import 'package:kame_mobile/widgets/kame_markdown.dart';

import 'support/fake_live_files.dart';

class _MemStorage implements AppStorage {
  _MemStorage({
    this.connection,
    this.prefs = const NotificationPrefs(),
  });

  ServerConnection? connection;
  NotificationPrefs prefs;

  @override
  Future<void> clearConnection() async => connection = null;
  @override
  Future<ServerConnection?> loadConnection() async => connection;
  @override
  Future<NotificationPrefs> loadNotificationPrefs() async => prefs;
  @override
  Future<void> saveConnection(ServerConnection value) async => connection = value;
  @override
  Future<void> saveNotificationPrefs(NotificationPrefs value) async =>
      prefs = value;
}

class _Stage3FakeApi with FakeLiveFiles implements KameApi {
  _Stage3FakeApi({
    List<Node>? nodes,
    List<Worker>? workers,
    List<Session>? sessions,
    List<Automation>? automations,
    Map<String, List<AutomationRun>>? runsByAutomation,
    GoogleAccount? googleAccount,
    QuotaSnapshot? quotas,
  }) : nodes = List.of(nodes ?? _defaultNodes),
       workers = List.of(workers ?? _defaultWorkers),
       sessions = List.of(sessions ?? _defaultSessions),
       automations = List.of(automations ?? _defaultAutomations),
       runsByAutomation = runsByAutomation ??
           {
             'auto1': const [
               AutomationRun(
                 id: 'run1',
                 automationId: 'auto1',
                 status: 'done',
                 outputSummary: '정상 완료되었습니다.',
                 startedAt: '2026-12-30T08:00:00Z',
                 finishedAt: '2026-12-30T08:00:25Z',
               ),
             ],
           },
       googleAccount = googleAccount ??
           const GoogleAccount(
             hasClientSecret: false,
             connected: false,
             calendar: false,
             mail: false,
             drive: false,
           ),
       quotas = quotas ??
           const QuotaSnapshot(
             nodeId: 'n1',
             fetchedAt: '2026-12-30T09:00:00Z',
           );

  static const _defaultNodes = [
    Node(
      id: 'n1',
      name: 'turtleserver',
      os: 'linux',
      isMainHost: true,
      mode: 'hub',
      accentColor: '#4db08c',
    ),
  ];

  static final _defaultWorkers = [
    Worker(
      id: 'w-run',
      title: '빌드 실행',
      status: 'running',
      nodeId: 'n1',
      aiProfileId: 'claude',
      output: '진행 중 로그...',
      startedAt: DateTime.now()
          .subtract(const Duration(minutes: 2))
          .toUtc()
          .toIso8601String(),
    ),
    const Worker(
      id: 'w-fail',
      title: '린트 점검',
      status: 'failed',
      nodeId: 'n1',
      aiProfileId: 'claude',
      error: 'lint exit code 1',
      startedAt: '2026-12-30T07:00:00Z',
      finishedAt: '2026-12-30T07:01:00Z',
    ),
  ];

  static const _defaultSessions = [
    Session(
      id: 's1',
      aiProfileId: 'claude',
      nodeId: 'n1',
      projectId: 'p1',
      busy: false,
    ),
  ];

  static const _defaultAutomations = [
    Automation(
      id: 'auto1',
      name: '아침 브리핑',
      nodeId: 'n1',
      aiProfileId: 'claude',
      enabled: true,
      triggerType: 'cron',
      schedule: '0 9 * * *',
      prompt: '오늘 일정과 메일을 요약해줘.',
      notifyDiscord: true,
      timezone: 'Asia/Seoul',
      lastRunAt: '2026-12-30T00:00:00Z',
      nextRunAt: '2026-12-31T00:00:00Z',
      createdAt: '2026-12-20T00:00:00Z',
    ),
  ];

  List<Node> nodes;
  List<Worker> workers;
  List<Session> sessions;
  List<Automation> automations;
  Map<String, List<AutomationRun>> runsByAutomation;
  GoogleAccount googleAccount;
  QuotaSnapshot quotas;
  List<MailMessage> mails = const [];
  List<CalendarEvent> events = const [];
  List<ChatMessage> s1Messages = const [
    ChatMessage(
      id: 'm1',
      sessionId: 's1',
      role: 'assistant',
      content: '안녕하세요 **테스트**입니다.\n\n```dart\nprint(1);\n```',
    ),
  ];

  bool failPostMessage = false;
  int listMessagesCalls = 0;
  int listNodesCalls = 0;
  final List<String> canceledWorkerIds = [];
  final List<String> deletedSessionIds = [];
  final List<Map<String, dynamic>> modelSwitches = [];
  int compactCalls = 0;
  final List<String> runAutomationIds = [];
  final List<String> deletedAutomationIds = [];
  final List<({String id, bool? enabled})> updatedAutomations = [];

  @override
  Future<HealthInfo> health() async =>
      const HealthInfo(service: 'kame-core', version: '0.5.3');
  @override
  Future<Node> getOwnNode() async => nodes.first;
  @override
  Future<List<Node>> listNodes() async {
    listNodesCalls++;
    return nodes;
  }

  @override
  Future<NodePingResult> pingNode(String id) async =>
      const NodePingResult(ok: true, status: 'ok', latencyMs: 12, message: 'ok');
  @override
  Future<WolResult> wakeNode(String id) async => throw UnimplementedError();
  @override
  Future<List<Worker>> listWorkers() async => workers;
  @override
  Future<Worker> getWorker(String id) async =>
      workers.firstWhere((w) => w.id == id);
  @override
  Future<Worker> cancelWorker(String id) async {
    canceledWorkerIds.add(id);
    final idx = workers.indexWhere((w) => w.id == id);
    final existing = workers[idx];
    final updated = Worker(
      id: existing.id,
      title: existing.title,
      status: 'canceled',
      nodeId: existing.nodeId,
      aiProfileId: existing.aiProfileId,
      output: existing.output,
      error: existing.error,
      startedAt: existing.startedAt,
      finishedAt: '2026-12-30T10:00:00Z',
    );
    workers[idx] = updated;
    return updated;
  }

  @override
  Future<List<Project>> listProjects() async => const [
    Project(
      id: 'p1',
      nodeId: 'n1',
      name: 'kame-shell',
      rootPath: '/repo/kame-shell',
      kind: 'git',
    ),
  ];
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
    AiProfile(
      id: 'codex',
      name: 'Codex',
      color: '#4db08c',
      backendType: 'cli',
      provider: 'openai',
      model: 'gpt-5',
    ),
  ];
  @override
  Future<List<Session>> listSessions({String? projectId, String? nodeId}) async =>
      sessions;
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
  }) async {
    modelSwitches.add({
      'session_id': sessionId,
      'ai_profile_id': aiProfileId,
      'model': model,
      'effort': effort,
    });
    final idx = sessions.indexWhere((s) => s.id == sessionId);
    final next = sessions[idx].copyWith(
      aiProfileId: aiProfileId ?? sessions[idx].aiProfileId,
      model: model,
      effort: effort,
    );
    sessions[idx] = next;
    return next;
  }

  @override
  Future<CompactResult> compactSession(String sessionId) async {
    compactCalls++;
    s1Messages = const [
      ChatMessage(
        id: 'm-summary',
        sessionId: 's1',
        role: 'system',
        content: '요약됨',
      ),
    ];
    return const CompactResult(
      compacted: true,
      removedMessages: 4,
      summary: '이전 대화를 요약했습니다.',
    );
  }

  @override
  Future<void> deleteSession(String sessionId) async {
    deletedSessionIds.add(sessionId);
    sessions.removeWhere((s) => s.id == sessionId);
  }

  @override
  Future<List<ChatMessage>> listMessages(String sessionId) async {
    listMessagesCalls++;
    return sessionId == 's1' ? s1Messages : const [];
  }

  @override
  Future<ChatMessage> postMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  }) async {
    if (failPostMessage) {
      throw const ApiException('네트워크 오류', statusCode: 500);
    }
    return ChatMessage(
      id: 'm-reply',
      sessionId: sessionId,
      role: 'assistant',
      content: '답변: $content',
    );
  }

  @override
  Future<void> cancelSession(String sessionId) async {}
  @override
  Future<List<PermissionRequest>> listPendingPermissions() async => const [];
  @override
  Future<void> decidePermission(String id, String decision) async {}
  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async => quotas;
  @override
  Future<QuotaSnapshot> getNodeQuotas(String nodeId, {bool refresh = false}) =>
      getQuotas(refresh: refresh);
  @override
  Future<GoogleAccount> getGoogleAccount() async => googleAccount;
  @override
  Future<GoogleReply> googleAction(Map<String, dynamic> body) async {
    if (body['action'] == 'mail') {
      return GoogleReply(text: 'mail', mails: mails);
    }
    if (body['action'] == 'events') {
      return GoogleReply(text: 'events', events: events);
    }
    return const GoogleReply(text: '');
  }

  @override
  Future<List<Automation>> listAutomations() async => automations;
  @override
  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  }) async {
    updatedAutomations.add((id: id, enabled: enabled));
    final idx = automations.indexWhere((a) => a.id == id);
    final updated = automations[idx].copyWith(
      enabled: enabled ?? automations[idx].enabled,
      name: name ?? automations[idx].name,
      schedule: schedule ?? automations[idx].schedule,
      prompt: prompt ?? automations[idx].prompt,
      notifyDiscord: notifyDiscord ?? automations[idx].notifyDiscord,
    );
    automations[idx] = updated;
    return updated;
  }

  @override
  Future<void> deleteAutomation(String id) async {
    deletedAutomationIds.add(id);
    automations.removeWhere((a) => a.id == id);
  }

  @override
  Future<AutomationRun> runAutomation(String id) async {
    runAutomationIds.add(id);
    return AutomationRun(
      id: 'run-now',
      automationId: id,
      status: 'running',
      startedAt: '2026-12-30T10:00:00Z',
    );
  }

  @override
  Future<List<AutomationRun>> listAutomationRuns(String id) async =>
      runsByAutomation[id] ?? const [];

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

void main() {
  test('HttpKameApi covers session management, worker, and automation endpoints',
      () async {
    final requests = <http.Request>[];
    final client = MockClient((req) async {
      requests.add(req);
      final path = req.url.path;
      if (req.method == 'PATCH' && path == '/api/v1/sessions/s1/model') {
        return http.Response(
          jsonEncode({
            'id': 's1',
            'ai_profile_id': 'codex',
            'node_id': 'n1',
            'model': 'gpt-5',
            'effort': 'high',
          }),
          200,
        );
      }
      if (req.method == 'POST' && path == '/api/v1/sessions/s1/compact') {
        return http.Response(
          jsonEncode({
            'compacted': true,
            'removed_messages': 6,
            'summary': 'summary text',
          }),
          200,
        );
      }
      if (req.method == 'DELETE' && path == '/api/v1/sessions/s1') {
        return http.Response('', 204);
      }
      if (req.method == 'GET' && path == '/api/v1/workers/w1') {
        return http.Response(
          jsonEncode({
            'id': 'w1',
            'title': 'task',
            'status': 'running',
            'node_id': 'n1',
            'ai_profile_id': 'claude',
            'started_at': '2026-12-30T09:00:00Z',
          }),
          200,
        );
      }
      if (req.method == 'POST' && path == '/api/v1/workers/w1/cancel') {
        return http.Response(
          jsonEncode({
            'id': 'w1',
            'title': 'task',
            'status': 'canceled',
            'node_id': 'n1',
            'ai_profile_id': 'claude',
            'started_at': '2026-12-30T09:00:00Z',
          }),
          200,
        );
      }
      if (req.method == 'GET' && path == '/api/v1/automations') {
        return http.Response(
          jsonEncode([
            {
              'id': 'a1',
              'name': 'Daily',
              'node_id': 'n1',
              'ai_profile_id': 'claude',
              'enabled': true,
              'trigger_type': 'cron',
              'schedule': '0 9 * * *',
              'prompt': 'hi',
              'notify_discord': false,
              'timezone': 'Asia/Seoul',
              'created_at': '2026-12-30T00:00:00Z',
            },
          ]),
          200,
        );
      }
      if (req.method == 'PATCH' && path == '/api/v1/automations/a1') {
        return http.Response(
          jsonEncode({
            'id': 'a1',
            'name': 'Daily',
            'node_id': 'n1',
            'ai_profile_id': 'claude',
            'enabled': false,
            'trigger_type': 'cron',
            'schedule': '0 9 * * *',
            'prompt': 'hi',
            'notify_discord': true,
            'created_at': '2026-12-30T00:00:00Z',
          }),
          200,
        );
      }
      if (req.method == 'POST' && path == '/api/v1/automations/a1/run') {
        return http.Response(
          jsonEncode({
            'id': 'r1',
            'automation_id': 'a1',
            'status': 'running',
            'started_at': '2026-12-30T09:00:00Z',
          }),
          202,
        );
      }
      if (req.method == 'GET' && path == '/api/v1/automations/a1/runs') {
        return http.Response(
          jsonEncode([
            {
              'id': 'r1',
              'automation_id': 'a1',
              'status': 'done',
              'output_summary': 'ok',
              'started_at': '2026-12-30T09:00:00Z',
              'finished_at': '2026-12-30T09:00:10Z',
            },
          ]),
          200,
        );
      }
      if (req.method == 'DELETE' && path == '/api/v1/automations/a1') {
        return http.Response('', 204);
      }
      return http.Response('not found', 404);
    });

    final api = HttpKameApi(
      baseUrl: 'http://100.64.0.10:7878',
      token: 'tok',
      client: client,
    );

    final switched = await api.switchSessionModel(
      's1',
      aiProfileId: 'codex',
      model: 'gpt-5',
      effort: 'high',
    );
    expect(switched.aiProfileId, 'codex');
    expect(switched.effort, 'high');
    expect(jsonDecode(requests.last.body), {
      'ai_profile_id': 'codex',
      'model': 'gpt-5',
      'effort': 'high',
    });

    final compacted = await api.compactSession('s1');
    expect(compacted.compacted, isTrue);
    expect(compacted.removedMessages, 6);

    await api.deleteSession('s1');
    expect(requests.last.method, 'DELETE');

    final w = await api.getWorker('w1');
    expect(w.status, 'running');
    final wc = await api.cancelWorker('w1');
    expect(wc.status, 'canceled');

    final autos = await api.listAutomations();
    expect(autos.single.timezone, 'Asia/Seoul');

    final updated = await api.updateAutomation(
      'a1',
      enabled: false,
      notifyDiscord: true,
    );
    expect(updated.enabled, isFalse);
    expect(updated.notifyDiscord, isTrue);

    final run = await api.runAutomation('a1');
    expect(run.status, 'running');

    final runs = await api.listAutomationRuns('a1');
    expect(runs.single.outputSummary, 'ok');

    await api.deleteAutomation('a1');
    expect(requests.last.method, 'DELETE');
  });

  testWidgets('KameMarkdown renders headings, styles, lists, inline code, and copyable code block',
      (tester) async {
    String? copiedText;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copiedText = (call.arguments as Map)['text'] as String?;
        }
        return null;
      },
    );
    addTearDown(() {
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      );
    });

    const md = '''
# 제목입니다
여기는 **굵게**, *기울임*, `inline()` 입니다.
- 항목 하나
1. 첫 번째

```python
print("hello")
```
''';

    await tester.pumpWidget(
      MaterialApp(
        theme: buildKameTheme(),
        home: const Scaffold(
          body: SingleChildScrollView(child: KameMarkdown(data: md)),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.textContaining('제목입니다'), findsOneWidget);
    expect(find.textContaining('inline()'), findsOneWidget);
    expect(find.text('•'), findsOneWidget);
    expect(find.text('1.'), findsOneWidget);
    expect(find.text('python'), findsOneWidget);
    expect(find.text('print("hello")'), findsOneWidget);

    await tester.tap(find.byKey(const Key('markdown.code.copy')));
    await tester.pumpAndSettle();
    expect(copiedText, 'print("hello")');
    expect(find.text('코드를 복사했습니다.'), findsOneWidget);
  });

  testWidgets('Session chat restores failed draft, switches model, compacts, and deletes',
      (tester) async {
    final api = _Stage3FakeApi();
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
    );
    await controller.initialize();

    await tester.pumpWidget(
      MaterialApp(
        theme: buildKameTheme(),
        home: ChatTabScreen(controller: controller),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();

    // Failed send restores unsent draft and drops optimistic message.
    api.failPostMessage = true;
    await tester.enterText(
      find.byKey(const Key('chat.composer.input')),
      '실패할 메시지',
    );
    await tester.tap(find.byKey(const Key('chat.composer.send')));
    await tester.pumpAndSettle();

    final field = tester.widget<TextField>(
      find.byKey(const Key('chat.composer.input')),
    );
    expect(field.controller?.text, '실패할 메시지');
    expect(
      controller.messagesForSession('s1').any((m) => m.content == '실패할 메시지'),
      isFalse,
    );

    ScaffoldMessenger.of(tester.element(find.byType(Scaffold).last))
        .clearSnackBars();

    // Switch AI / model.
    await tester.tap(find.byKey(const Key('chat.session.menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.menu.model')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(const Key('chat.model.input')), 'claude-opus');
    await tester.tap(find.byKey(const Key('chat.model.submit')));
    await tester.pumpAndSettle();
    expect(api.modelSwitches, hasLength(1));
    expect(api.modelSwitches.single['model'], 'claude-opus');

    // Compact conversation.
    await tester.tap(find.byKey(const Key('chat.session.menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.menu.compact')));
    await tester.pumpAndSettle();
    expect(api.compactCalls, 1);
    expect(find.text('요약됨'), findsOneWidget);

    // Delete conversation with confirmation dialog.
    await tester.tap(find.byKey(const Key('chat.session.menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.menu.delete')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.delete.confirm')));
    await tester.pumpAndSettle();

    expect(api.deletedSessionIds, ['s1']);
    expect(controller.sessionById('s1'), isNull);
    // The project stays listed so a new main chat can be opened.
    expect(find.byKey(const Key('chat.project.p1')), findsOneWidget);
    controller.dispose();
  });

  test('All 7 notification triggers respect prefs and deduplicate', () async {
    final now = DateTime.utc(2026, 12, 30, 10, 0);
    final api = _Stage3FakeApi(
      googleAccount: const GoogleAccount(
        hasClientSecret: true,
        connected: true,
        calendar: true,
        mail: true,
        drive: false,
      ),
      quotas: const QuotaSnapshot(
        nodeId: 'n1',
        fetchedAt: '2026-12-30T10:00:00Z',
        providers: [
          ProviderQuota(
            provider: 'anthropic',
            name: 'Claude',
            status: 'live',
            buckets: [
              QuotaWindow(
                id: '5h',
                label: '5시간',
                window: '5h',
                usedPercent: 85,
                remainingPercent: 15,
              ),
            ],
          ),
        ],
      ),
    );
    api.mails = const [
      MailMessage(
        id: 'mail-old',
        from: 'a@example.com',
        subject: '기존 메일',
        date: '2026-12-30T09:00:00Z',
        snippet: '',
        unread: true,
      ),
    ];
    api.events = [
      CalendarEvent(
        id: 'ev-soon',
        calendar: 'primary',
        calendarName: '기본',
        writable: true,
        title: '스탠드업',
        allDay: false,
        start: now.add(const Duration(minutes: 7)).toIso8601String(),
        end: now.add(const Duration(minutes: 37)).toIso8601String(),
      ),
    ];

    final notifications = FakeNotificationService();
    final storage = _MemStorage(
      connection: const ServerConnection(
        url: 'http://100.64.0.10:7878',
        token: 'tok',
      ),
      prefs: const NotificationPrefs(
        toolApproval: true,
        replyDone: true,
        workerResult: true,
        nodeOffline: true,
        lowQuota: true,
        newMail: true,
        calendarReminder: true,
      ),
    );
    final controller = AppController(
      storage: storage,
      apiFactory: (_) => api,
      initialConnection: storage.connection,
      notificationService: notifications,
      clock: () => now,
    );
    await controller.initialize();

    // lowQuota (15% < 20%) and calendarReminder (7 min) fired once.
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.lowQuota),
      hasLength(1),
    );
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.calendarReminder,
      ),
      hasLength(1),
    );
    // Initial unread mail seeds baseline without spamming.
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.newMail),
      isEmpty,
    );

    // Repeating refresh does not duplicate quota or calendar alerts.
    await controller.refreshQuotas();
    await controller.refreshGoogleAlerts();
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.lowQuota),
      hasLength(1),
    );
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.calendarReminder,
      ),
      hasLength(1),
    );

    // New unread mail triggers once.
    api.mails = const [
      MailMessage(
        id: 'mail-old',
        from: 'a@example.com',
        subject: '기존 메일',
        date: '2026-12-30T09:00:00Z',
        snippet: '',
        unread: true,
      ),
      MailMessage(
        id: 'mail-new',
        from: 'b@example.com',
        subject: '새 알림',
        date: '2026-12-30T10:00:00Z',
        snippet: '',
        unread: true,
      ),
    ];
    await controller.refreshGoogleAlerts();
    await controller.refreshGoogleAlerts();
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.newMail),
      hasLength(1),
    );

    // toolApproval dedup.
    const permEvent = WsEvent(
      type: 'permission.requested',
      data: {
        'id': 'p1',
        'session_id': 's1',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'tool_name': 'Bash',
        'prompt': 'ls',
        'created_at': '2026-12-30T10:00:00Z',
      },
    );
    controller.handleWsEvent(permEvent);
    controller.handleWsEvent(permEvent);
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.toolApproval,
      ),
      hasLength(1),
    );

    // replyDone skipped while viewing s1, fires when away.
    controller.setActiveSession('s1');
    controller.handleWsEvent(const WsEvent(
      type: 'message.done',
      data: {
        'id': 'reply-suppressed',
        'session_id': 's1',
        'role': 'assistant',
        'content': '보고 있음',
      },
    ));
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.replyDone),
      isEmpty,
    );

    controller.setActiveSession(null);
    controller.handleWsEvent(const WsEvent(
      type: 'message.done',
      data: {
        'id': 'reply-shown',
        'session_id': 's1',
        'role': 'assistant',
        'content': '완료된 답변',
      },
    ));
    controller.handleWsEvent(const WsEvent(
      type: 'turn.state',
      data: {'session_id': 's1', 'status': 'done'},
    ));
    expect(
      notifications.shown.where((n) => n.kind == KameNotificationKind.replyDone),
      hasLength(1),
    );

    // workerResult transition from running -> done.
    controller.handleWsEvent(const WsEvent(
      type: 'worker.updated',
      data: {
        'id': 'w-run',
        'title': '빌드 실행',
        'status': 'done',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'started_at': '2026-12-30T09:58:00Z',
      },
    ));
    controller.handleWsEvent(const WsEvent(
      type: 'worker.updated',
      data: {
        'id': 'w-run',
        'title': '빌드 실행',
        'status': 'done',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'started_at': '2026-12-30T09:58:00Z',
      },
    ));
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.workerResult,
      ),
      hasLength(1),
    );

    // nodeOffline transition from online -> offline.
    controller.handleWsEvent(const WsEvent(
      type: 'node.status',
      data: {
        'id': 'n1',
        'name': 'turtleserver',
        'os': 'linux',
        'is_main_host': true,
        'mode': 'offline',
        'accent_color': '#4db08c',
      },
    ));
    controller.handleWsEvent(const WsEvent(
      type: 'node.status',
      data: {
        'id': 'n1',
        'name': 'turtleserver',
        'os': 'linux',
        'is_main_host': true,
        'mode': 'offline',
        'accent_color': '#4db08c',
      },
    ));
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.nodeOffline,
      ),
      hasLength(1),
    );

    // A muted server goes offline unnoticed.
    await controller.updateNotificationPrefs(
      controller.notificationPrefs.withNodeMuted('TurtleServer', true),
    );
    controller.handleWsEvent(const WsEvent(
      type: 'node.status',
      data: {
        'id': 'n1',
        'name': 'turtleserver',
        'os': 'linux',
        'is_main_host': true,
        'mode': 'online',
        'accent_color': '#4db08c',
      },
    ));
    controller.handleWsEvent(const WsEvent(
      type: 'node.status',
      data: {
        'id': 'n1',
        'name': 'turtleserver',
        'os': 'linux',
        'is_main_host': true,
        'mode': 'offline',
        'accent_color': '#4db08c',
      },
    ));
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.nodeOffline,
      ),
      hasLength(1),
    );

    // Nor are answers of workers, and workers that an AI started.
    for (final (session, content) in [
      ('unknown-worker-session', '끝냈습니다'),
      ('s1', '워커 작업 완료: 빌드 실행\n\n끝냈습니다'),
    ]) {
      controller.handleWsEvent(WsEvent(
        type: 'message.done',
        data: {
          'id': 'quiet-$session',
          'session_id': session,
          'role': 'assistant',
          'content': content,
        },
      ));
    }
    for (final status in ['running', 'done']) {
      controller.handleWsEvent(WsEvent(
        type: 'worker.updated',
        data: {
          'id': 'w-ai',
          'title': 'AI의 일',
          'status': status,
          'node_id': 'n1',
          'ai_profile_id': 'claude',
          'notify_session_id': 's1',
          'started_at': '2026-12-30T09:58:00Z',
        },
      ));
    }
    for (final kind in [
      KameNotificationKind.replyDone,
      KameNotificationKind.workerResult,
    ]) {
      expect(notifications.shown.where((n) => n.kind == kind), hasLength(1));
    }

    // Disabled preference gates notification.
    await controller.updateNotificationPrefs(
      controller.notificationPrefs.copyWith(toolApproval: false),
    );
    controller.handleWsEvent(const WsEvent(
      type: 'permission.requested',
      data: {
        'id': 'p2',
        'session_id': 's1',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'tool_name': 'Write',
        'prompt': 'a.dart',
        'created_at': '2026-12-30T10:02:00Z',
      },
    ));
    expect(
      notifications.shown.where(
        (n) => n.kind == KameNotificationKind.toolApproval,
      ),
      hasLength(1),
    );

    controller.dispose();
    notifications.dispose();
  });

  test('pushes of the server have the kind that it names', () {
    KameNotificationKind kindOf(String event) =>
        pushNotification(RemoteMessage(data: {'event_type': event})).kind;
    expect(kindOf('permission'), KameNotificationKind.toolApproval);
    expect(kindOf('reply_done'), KameNotificationKind.replyDone);
    expect(kindOf('worker_done'), KameNotificationKind.workerResult);
    expect(kindOf('node_offline'), KameNotificationKind.nodeOffline);
    expect(kindOf('mail'), KameNotificationKind.newMail);
    expect(kindOf('calendar'), KameNotificationKind.calendarReminder);
  });

  testWidgets('servers are muted one by one in the settings', (tester) async {
    final controller = AppController(
      storage: _MemStorage(
        connection: const ServerConnection(url: 'http://h:1', token: 't'),
      ),
      apiFactory: (_) => _Stage3FakeApi(),
    );
    addTearDown(controller.dispose);
    await controller.initialize();
    await tester.pumpWidget(
      MaterialApp(home: NotificationSettingsScreen(controller: controller)),
    );
    await tester.tap(find.byKey(const Key('notify.node.turtleserver')));
    await tester.pump();
    expect(controller.notificationPrefs.mutedNodes, ['turtleserver']);
    final saved = NotificationPrefs.fromJson(
      controller.notificationPrefs.toJson(),
    );
    expect(saved, controller.notificationPrefs);
    await tester.tap(find.byKey(const Key('notify.node.turtleserver')));
    await tester.pump();
    expect(controller.notificationPrefs.mutedNodes, isEmpty);
  });

  testWidgets('Notification banner tap navigates to session and resume refreshes',
      (tester) async {
    final api = _Stage3FakeApi();
    final notifications = FakeNotificationService();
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
      notificationService: notifications,
    );
    await controller.initialize();

    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();

    final callsBefore = api.listNodesCalls;
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpAndSettle();
    expect(api.listNodesCalls, greaterThan(callsBefore));

    await notifications.show(
      AppNotification(
        id: 'n-chat',
        kind: KameNotificationKind.replyDone,
        title: '새 답변',
        body: '확인해 보세요',
        targetTab: 1,
        sessionId: 's1',
      ),
    );
    await tester.pump();
    expect(find.byKey(const Key('app.notification_banner')), findsOneWidget);

    await tester.tap(find.byKey(const Key('app.notification_banner')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('chat.composer.input')), findsOneWidget);

    controller.dispose();
    notifications.dispose();
  });

  testWidgets('Server detail lists running and recent workers and cancels running worker',
      (tester) async {
    final api = _Stage3FakeApi();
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
    );
    await controller.initialize();

    await tester.pumpWidget(
      MaterialApp(
        theme: buildKameTheme(),
        home: ServerDetailScreen(
          controller: controller,
          nodeId: 'n1',
          fallbackNode: api.nodes.first,
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('실행 중인 작업'), findsOneWidget);
    expect(find.text('최근 작업'), findsOneWidget);
    expect(find.text('빌드 실행'), findsOneWidget);
    expect(find.text('린트 점검'), findsOneWidget);

    // Inspect failed worker error text.
    await tester.tap(find.byKey(const Key('server.worker.w-fail')));
    await tester.pumpAndSettle();
    expect(find.text('lint exit code 1'), findsOneWidget);
    await tester.tap(find.text('닫기'));
    await tester.pumpAndSettle();

    // Inspect and cancel running worker.
    await tester.tap(find.byKey(const Key('server.worker.w-run')));
    await tester.pumpAndSettle();
    expect(find.text('진행 중 로그...'), findsOneWidget);
    await tester.tap(find.byKey(const Key('worker.detail.cancel')));
    await tester.pumpAndSettle();
    expect(api.canceledWorkerIds, ['w-run']);
    expect(find.text('취소됨'), findsWidgets);

    controller.dispose();
  });

  testWidgets('Automations screen opens from settings and toggles, runs, inspects, and deletes',
      (tester) async {
    final api = _Stage3FakeApi();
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
    );
    await controller.initialize();

    await tester.pumpWidget(
      MaterialApp(
        theme: buildKameTheme(),
        home: SettingsScreen(controller: controller),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('settings.automations_row')));
    await tester.pumpAndSettle();

    expect(find.text('아침 브리핑'), findsOneWidget);

    // Toggle switch off.
    await tester.tap(find.byKey(const Key('automation.toggle.auto1')));
    await tester.pumpAndSettle();
    expect(api.updatedAutomations, [(id: 'auto1', enabled: false)]);

    // Run now.
    await tester.tap(find.byKey(const Key('automation.run.auto1')));
    await tester.pumpAndSettle();
    expect(api.runAutomationIds, ['auto1']);

    ScaffoldMessenger.of(tester.element(find.byType(Scaffold).last))
        .clearSnackBars();

    // Open detail sheet and verify prompt and run history.
    await tester.tap(find.byKey(const Key('automation.item.auto1')));
    await tester.pumpAndSettle();
    expect(find.text('오늘 일정과 메일을 요약해줘.'), findsOneWidget);
    expect(find.text('정상 완료되었습니다.'), findsOneWidget);
    await tester.tap(find.text('닫기'));
    await tester.pumpAndSettle();

    // Delete with confirmation.
    await tester.tap(find.byKey(const Key('automation.delete.auto1')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('automation.delete.confirm')));
    await tester.pumpAndSettle();
    expect(api.deletedAutomationIds, ['auto1']);
    expect(find.text('등록된 자동화가 없습니다'), findsOneWidget);

    controller.dispose();
  });
}
