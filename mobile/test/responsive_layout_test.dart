import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/app.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/chat/permission_card.dart';
import 'package:kame_mobile/screens/chat/session_chat_screen.dart';
import 'package:kame_mobile/screens/google/google_tab_screen.dart';
import 'package:kame_mobile/screens/servers/server_detail_screen.dart';
import 'package:kame_mobile/screens/settings/automations_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';
import 'package:kame_mobile/widgets/kame_markdown.dart';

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

class _ResponsiveFakeApi with FakeLiveFiles implements KameApi {
  static const _nodes = [
    Node(
      id: 'n1',
      name: 'turtleserver-very-long-hostname',
      os: 'linux',
      isMainHost: true,
      mode: 'hub',
      accentColor: '#4db08c',
      version: '0.5.3',
    ),
  ];

  static const _projects = [
    Project(
      id: 'p1',
      nodeId: 'n1',
      name: 'very-long-project-name-for-overflow-testing',
      rootPath: '/repo/kame-shell',
      kind: 'git',
      defaultAiProfileId: 'claude',
    ),
  ];

  static const _profiles = [
    AiProfile(
      id: 'claude',
      name: 'Claude Enterprise Long Profile Name',
      color: '#4db08c',
      backendType: 'cli',
      provider: 'anthropic',
      model: 'claude-sonnet-4-5-20260929-very-long',
    ),
  ];

  static const _sessions = [
    Session(
      id: 's1',
      aiProfileId: 'claude',
      nodeId: 'n1',
      projectId: 'p1',
      busy: false,
    ),
  ];

  static const _permissions = [
    PermissionRequest(
      id: 'perm1',
      sessionId: 's1',
      nodeId: 'n1',
      aiProfileId: 'claude',
      toolName: 'mcp__super_long_server_name__execute_dangerous_tool',
      prompt: 'echo "testing narrow layout overflow handling"',
      status: 'pending',
      createdAt: '2026-12-30T09:00:00Z',
      projectId: 'p1',
    ),
  ];

  static const _messages = [
    ChatMessage(
      id: 'm1',
      sessionId: 's1',
      role: 'assistant',
      content:
          '이것은 넓은 화면에서 채팅 말풍선 최대 너비가 560dp로 제한되는지 검증하기 위한 아주 긴 응답 메시지입니다. '
          '이것은 넓은 화면에서 채팅 말풍선 최대 너비가 560dp로 제한되는지 검증하기 위한 아주 긴 응답 메시지입니다. '
          '```super_long_custom_programming_language_identifier_name\nprint("hello");\n```',
    ),
  ];

  static const _automations = [
    Automation(
      id: 'auto1',
      name: '매일 아침 종합 브리핑 및 리포트 자동 실행 작업',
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

  static const _quotas = QuotaSnapshot(
    nodeId: 'n1',
    fetchedAt: '2026-12-30T09:00:00Z',
    providers: [
      ProviderQuota(
        provider: 'anthropic',
        name: 'Claude',
        plan: 'Max 20x Ultra Enterprise Annual Plan',
        status: 'live',
        buckets: [
          QuotaWindow(
            id: 'c5',
            label: '5시간',
            window: '5h',
            usedPercent: 30,
            remainingPercent: 70,
            resetAt: '2026-12-30T13:20:00Z',
          ),
        ],
      ),
      ProviderQuota(
        provider: 'openai',
        name: 'Codex',
        plan: 'Pro Plan',
        status: 'live',
        buckets: [
          QuotaWindow(
            id: 'o5',
            label: '5시간',
            window: '5h',
            usedPercent: 50,
            remainingPercent: 50,
            resetAt: '2026-12-30T12:05:00Z',
          ),
        ],
      ),
    ],
  );

  static const _account = GoogleAccount(
    hasClientSecret: true,
    connected: true,
    email: 'very.long.developer.email.address@example-company.co.kr',
    calendar: true,
    mail: true,
    mailModify: true,
    mailDelete: true,
    drive: true,
    driveModify: true,
  );

  @override
  Future<HealthInfo> health() async =>
      const HealthInfo(service: 'kame-core', version: '0.5.3');
  @override
  Future<Node> getOwnNode() async => _nodes.first;
  @override
  Future<List<Node>> listNodes() async => _nodes;
  @override
  Future<NodePingResult> pingNode(String id) async =>
      const NodePingResult(ok: true, status: 'ok', latencyMs: 12, message: 'ok');
  @override
  Future<WolResult> wakeNode(String id) async => throw UnimplementedError();
  @override
  Future<List<Worker>> listWorkers() async => const [
    Worker(
      id: 'w1',
      title: '빌드 및 검증 작업',
      status: 'running',
      nodeId: 'n1',
      aiProfileId: 'claude',
      output: 'ok',
      startedAt: '2026-12-30T09:00:00Z',
    ),
  ];
  @override
  Future<Worker> getWorker(String id) async => (await listWorkers()).first;
  @override
  Future<Worker> cancelWorker(String id) async => throw UnimplementedError();
  @override
  Future<List<Project>> listProjects() async => _projects;
  @override
  Future<List<AiProfile>> listProfiles() async => _profiles;
  @override
  Future<List<Session>> listSessions({String? projectId, String? nodeId}) async =>
      _sessions;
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
  }) async => _sessions.first;
  @override
  Future<CompactResult> compactSession(String sessionId) async =>
      const CompactResult(compacted: false);
  @override
  Future<void> deleteSession(String sessionId) async {}
  @override
  Future<List<ChatMessage>> listMessages(String sessionId) async => _messages;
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
      _permissions;
  @override
  Future<void> decidePermission(String id, String decision) async {}
  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async => _quotas;
  @override
  Future<QuotaSnapshot> getNodeQuotas(String nodeId, {bool refresh = false}) =>
      getQuotas(refresh: refresh);
  @override
  Future<GoogleAccount> getGoogleAccount() async => _account;
  @override
  Future<GoogleReply> googleAction(Map<String, dynamic> body) async {
    switch (body['action']) {
      case 'events':
        return const GoogleReply(
          text: 'ok',
          events: [
            CalendarEvent(
              id: 'ev1',
              calendar: 'primary',
              calendarName: '기본',
              writable: true,
              title: '주간 동기화 회의',
              allDay: false,
              start: '2026-12-30T10:00:00Z',
              end: '2026-12-30T11:00:00Z',
            ),
          ],
        );
      case 'mail':
        return const GoogleReply(
          text: 'ok',
          mails: [
            MailMessage(
              id: 'm1',
              from: 'sender@example.com',
              subject: '배포 안내 메일 제목',
              date: '2026-12-30T08:00:00Z',
              snippet: '미리보기 텍스트',
              unread: true,
              inInbox: true,
            ),
          ],
        );
      case 'read_mail':
        return const GoogleReply(
          text: 'ok',
          mails: [
            MailMessage(
              id: 'm1',
              from: 'sender@example.com',
              subject: '배포 안내 메일 제목',
              date: '2026-12-30T08:00:00Z',
              snippet: '미리보기 텍스트',
              body: '본문 내용입니다.',
              unread: false,
            ),
          ],
        );
      case 'drive':
        return const GoogleReply(
          text: 'ok',
          files: [
            DriveItem(
              id: 'f1',
              name: '설계문서.md',
              mimeType: 'text/markdown',
              modifiedAt: '2026-12-30T09:00:00Z',
              size: 1024,
            ),
          ],
        );
      default:
        return const GoogleReply(text: '');
    }
  }

  @override
  Future<List<Automation>> listAutomations() async => _automations;
  @override
  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  }) async => _automations.first;
  @override
  Future<void> deleteAutomation(String id) async {}
  @override
  Future<AutomationRun> runAutomation(String id) async =>
      throw UnimplementedError();
  @override
  Future<List<AutomationRun>> listAutomationRuns(String id) async => const [];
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

Future<AppController> _createController() async {
  final storage = _MemStorage(
    connection: const ServerConnection(
      url: 'http://100.64.0.10:7878',
      token: 'tok',
    ),
  );
  final controller = AppController(
    storage: storage,
    apiFactory: (_) => _ResponsiveFakeApi(),
    initialConnection: storage.connection,
  );
  await controller.initialize();
  return controller;
}

void main() {
  testWidgets(
      'iPhone 13 mini (375x812 @ 1.2x text scale) has zero overflows across tabs and sheets',
      (tester) async {
    tester.view.physicalSize = const Size(375, 812);
    tester.view.devicePixelRatio = 1.0;
    tester.platformDispatcher.textScaleFactorTestValue = 1.2;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
      tester.platformDispatcher.clearTextScaleFactorTestValue();
    });

    final controller = await _createController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();

    // Narrow layout uses NavigationBar (height 58), not NavigationRail.
    expect(find.byType(NavigationBar), findsOneWidget);
    expect(find.byType(NavigationRail), findsNothing);
    expect(tester.getSize(find.byType(NavigationBar)).height, 58);

    // Server detail: main chat button and project rows with long names.
    await tester.tap(find.text('turtleserver-very-long-hostname'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('server.detail.main_chat')), findsOneWidget);
    expect(find.byKey(const Key('server.project.p1')), findsOneWidget);
    Navigator.of(tester.element(find.byType(ServerDetailScreen))).pop();
    await tester.pumpAndSettle();

    // Chat tab: no new-session buttons, long permission card safe.
    await tester.tap(find.text('채팅'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('chat.new_session_fab')), findsNothing);
    expect(find.byKey(const Key('chat.new_session_button')), findsNothing);
    expect(find.byType(PermissionApprovalCard), findsOneWidget);

    // Open SessionChatScreen: multiline composer + long code-block label.
    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();
    expect(find.byType(KameMarkdown), findsOneWidget);
    final composer = tester.widget<TextField>(
      find.byKey(const Key('chat.composer.input')),
    );
    expect(composer.keyboardType, TextInputType.multiline);
    expect(composer.textInputAction, TextInputAction.newline);

    // Open _SwitchModelSheet with long profile name.
    await tester.tap(find.byKey(const Key('chat.session.menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.menu.model')));
    await tester.pumpAndSettle();
    expect(find.text('AI / 모델 변경'), findsOneWidget);
    await tester.tap(find.text('취소'));
    await tester.pumpAndSettle();

    // Return to shell.
    Navigator.of(tester.element(find.byType(SessionChatScreen))).pop();
    await tester.pumpAndSettle();

    // Google tab: Calendar, Mail (bulk + trash), Drive (bulk + trash).
    await tester.tap(find.text('Google'));
    await tester.pumpAndSettle();
    expect(find.byType(GoogleTabScreen), findsOneWidget);

    await tester.tap(find.text('메일'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('google.mail.check.m1')));
    await tester.pumpAndSettle();
    expect(find.text('1건 선택'), findsOneWidget);
    await tester.ensureVisible(find.byKey(const Key('google.mail.filter.trash')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('google.mail.filter.trash')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('google.mail.empty_trash')), findsOneWidget);

    await tester.tap(find.text('드라이브'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('google.drive.check.f1')));
    await tester.pumpAndSettle();
    expect(find.text('1건 선택'), findsOneWidget);
    await tester.tap(find.byKey(const Key('google.drive.trash')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('google.drive.empty_trash')), findsOneWidget);

    // Quotas tab with long plan name.
    await tester.tap(find.text('사용량'));
    await tester.pumpAndSettle();
    expect(find.text('Claude'), findsOneWidget);

    // Settings + Automations screen + detail sheet.
    await tester.tap(find.text('설정'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('settings.automations_row')));
    await tester.pumpAndSettle();
    expect(find.byType(AutomationsScreen), findsOneWidget);
    expect(find.text('지금 실행'), findsOneWidget);

    await tester.tap(find.byKey(const Key('automation.item.auto1')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('닫기'));
    await tester.pumpAndSettle();

    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'Galaxy Z Fold unfolded (750x832) uses NavigationRail and responsive widths',
      (tester) async {
    tester.view.physicalSize = const Size(750, 832);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final controller = await _createController();
    addTearDown(controller.dispose);

    await tester.pumpWidget(KameApp(controller: controller));
    await tester.pumpAndSettle();

    // Wide layout uses NavigationRail, not NavigationBar.
    expect(find.byType(NavigationRail), findsOneWidget);
    expect(find.byType(NavigationBar), findsNothing);

    // Server detail caps content card width at <= 680.
    await tester.tap(find.text('turtleserver-very-long-hostname'));
    await tester.pumpAndSettle();
    final detailCardSize = tester.getSize(find.byType(KameSectionCard).first);
    expect(detailCardSize.width, lessThanOrEqualTo(680));
    Navigator.of(tester.element(find.byType(ServerDetailScreen))).pop();
    await tester.pumpAndSettle();

    // Quotas tab renders 2-column grid when width >= 600.
    await tester.tap(find.text('사용량'));
    await tester.pumpAndSettle();
    final claudeTopLeft = tester.getTopLeft(find.text('Claude'));
    final codexTopLeft = tester.getTopLeft(find.text('Codex'));
    expect((claudeTopLeft.dy - codexTopLeft.dy).abs(), lessThan(2));
    expect(codexTopLeft.dx, greaterThan(claudeTopLeft.dx));

    // Settings tab caps content card width at <= 680.
    await tester.tap(find.text('설정'));
    await tester.pumpAndSettle();
    final settingsCardSize = tester.getSize(find.byType(KameSectionCard).first);
    expect(settingsCardSize.width, lessThanOrEqualTo(680));

    // Automations caps card width at <= 680.
    await tester.tap(find.byKey(const Key('settings.automations_row')));
    await tester.pumpAndSettle();
    final autoCardSize = tester.getSize(
      find.byKey(const Key('automation.item.auto1')),
    );
    expect(autoCardSize.width, lessThanOrEqualTo(680));
    Navigator.of(tester.element(find.byType(AutomationsScreen))).pop();
    await tester.pumpAndSettle();

    // Chat bubble width capped at <= 560.
    await tester.tap(find.text('채팅'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();
    final mdWidth = tester.getSize(find.byType(KameMarkdown)).width;
    expect(mdWidth, lessThanOrEqualTo(560));

    // Global tap-outside unfocuses composer TextField.
    final editable = tester.widget<EditableText>(
      find.descendant(
        of: find.byKey(const Key('chat.composer.input')),
        matching: find.byType(EditableText),
      ),
    );
    await tester.tap(find.byKey(const Key('chat.composer.input')));
    await tester.pump();
    expect(editable.focusNode.hasFocus, isTrue);
    await tester.tapAt(const Offset(100, 120));
    await tester.pump();
    expect(editable.focusNode.hasFocus, isFalse);
    expect(tester.takeException(), isNull);
  });
}
