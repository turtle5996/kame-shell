import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/chat/chat_tab_screen.dart';
import 'package:kame_mobile/screens/chat/session_chat_screen.dart';
import 'package:kame_mobile/screens/servers/server_detail_screen.dart';
import 'package:kame_mobile/screens/servers/server_list_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/theme/kame_theme.dart';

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
  Future<void> saveConnection(ServerConnection value) async => connection = value;
  @override
  Future<void> saveNotificationPrefs(NotificationPrefs value) async =>
      prefs = value;
}

class _FakeChatApi with FakeLiveFiles implements KameApi {
  _FakeChatApi({
    this.nodes = const [_hub],
    List<Project>? projects,
    List<AiProfile>? profiles,
    List<Session>? sessions,
    List<PermissionRequest>? permissions,
    Map<String, List<ChatMessage>>? messagesBySession,
  }) : projects = projects ?? _defaultProjects,
       profiles = profiles ?? _defaultProfiles,
       sessions = List.of(sessions ?? _defaultSessions),
       permissions = List.of(permissions ?? _defaultPermissions),
       messagesBySession = messagesBySession ??
           {
             's1': const [
               ChatMessage(
                 id: 'm1',
                 sessionId: 's1',
                 role: 'user',
                 content: '테스트 실행해줘',
               ),
               ChatMessage(
                 id: 'm2',
                 sessionId: 's1',
                 role: 'assistant',
                 content: 'pytest를 실행하겠습니다.',
               ),
             ],
           };

  static const _hub = Node(
    id: 'n1',
    name: 'turtleserver',
    os: 'linux',
    isMainHost: true,
    mode: 'hub',
    accentColor: '#4db08c',
  );

  static const _defaultProjects = [
    Project(
      id: 'p1',
      nodeId: 'n1',
      name: 'kame-shell',
      rootPath: '/repo/kame-shell',
      kind: 'git',
      defaultAiProfileId: 'claude',
    ),
    Project(
      id: 'p2',
      nodeId: 'n1',
      name: 'docs',
      rootPath: '/repo/docs',
      kind: 'folder',
    ),
  ];

  static const _defaultProfiles = [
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
      model: 'gpt',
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
    Session(
      id: 's2',
      aiProfileId: 'codex',
      nodeId: 'n1',
      projectId: 'p2',
      busy: true,
    ),
  ];

  static const _defaultPermissions = [
    PermissionRequest(
      id: 'perm1',
      sessionId: 's1',
      nodeId: 'n1',
      aiProfileId: 'claude',
      toolName: 'Bash',
      prompt: 'flutter test',
      status: 'pending',
      createdAt: '2026-12-30T09:00:00Z',
      projectId: 'p1',
    ),
  ];

  final List<Node> nodes;
  final List<Project> projects;
  final List<AiProfile> profiles;
  final List<Session> sessions;
  final List<PermissionRequest> permissions;
  final Map<String, List<ChatMessage>> messagesBySession;

  final List<({String id, String decision})> decisions = [];
  final List<({String sessionId, String content})> sentMessages = [];
  final List<String> canceledSessions = [];
  final List<({String aiProfileId, String? projectId})> createdSessions = [];

  Completer<ChatMessage>? pendingSendCompleter;

  @override
  Future<HealthInfo> health() async =>
      const HealthInfo(service: 'kame-core', version: '0.5.3');
  @override
  Future<Node> getOwnNode() async => nodes.first;
  @override
  Future<List<Node>> listNodes() async => nodes;
  @override
  Future<NodePingResult> pingNode(String id) async =>
      throw UnimplementedError();
  @override
  Future<WolResult> wakeNode(String id) async => throw UnimplementedError();
  @override
  Future<List<Worker>> listWorkers() async => const [];
  @override
  Future<Worker> getWorker(String id) async => throw UnimplementedError();
  @override
  Future<Worker> cancelWorker(String id) async => throw UnimplementedError();
  @override
  Future<List<Project>> listProjects() async => projects;
  @override
  Future<List<AiProfile>> listProfiles() async => profiles;
  @override
  Future<List<Session>> listSessions({String? projectId, String? nodeId}) async =>
      sessions;
  @override
  Future<Session> createSession({
    required String aiProfileId,
    String? projectId,
    String? worktreeId,
  }) async {
    createdSessions.add((aiProfileId: aiProfileId, projectId: projectId));
    // Like the hub: the project's node, else the AI's node, else the main host.
    final nodeId = projectId != null
        ? projects.firstWhere((p) => p.id == projectId).nodeId
        : profiles.firstWhere((p) => p.id == aiProfileId).defaultNodeId ?? 'n1';
    final s = Session(
      id: 's-new-${createdSessions.length}',
      aiProfileId: aiProfileId,
      nodeId: nodeId,
      projectId: projectId,
      busy: false,
      source: 'ui',
      createdAt: '2026-12-31T00:00:00Z',
      updatedAt: '2026-12-31T00:00:00Z',
    );
    sessions.insert(0, s);
    return s;
  }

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
  Future<void> deleteSession(String sessionId) async =>
      sessions.removeWhere((s) => s.id == sessionId);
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
  Future<List<ChatMessage>> listMessages(String sessionId) async =>
      messagesBySession[sessionId] ?? const [];

  @override
  Future<ChatMessage> postMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  }) async {
    sentMessages.add((sessionId: sessionId, content: content));
    if (pendingSendCompleter != null) {
      return pendingSendCompleter!.future;
    }
    return ChatMessage(
      id: 'm-reply-${sentMessages.length}',
      sessionId: sessionId,
      role: 'assistant',
      content: '응답: $content',
    );
  }

  @override
  Future<void> cancelSession(String sessionId) async {
    canceledSessions.add(sessionId);
    if (pendingSendCompleter != null && !pendingSendCompleter!.isCompleted) {
      pendingSendCompleter!.complete(
        ChatMessage(
          id: 'm-canceled',
          sessionId: sessionId,
          role: 'assistant',
          content: '중지됨',
        ),
      );
    }
  }

  @override
  Future<List<PermissionRequest>> listPendingPermissions() async => permissions;

  @override
  Future<void> decidePermission(String id, String decision) async {
    decisions.add((id: id, decision: decision));
    permissions.removeWhere((p) => p.id == id);
  }

  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async =>
      const QuotaSnapshot(nodeId: 'n1', fetchedAt: '2026-12-30T09:00:00Z');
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

Future<AppController> _pumpChat(
  WidgetTester tester,
  _FakeChatApi api, {
  Widget Function(AppController controller)? home,
}) async {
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
      home: home?.call(controller) ?? ChatTabScreen(controller: controller),
    ),
  );
  await tester.pumpAndSettle();
  return controller;
}

String _openSessionId(WidgetTester tester) => tester
    .widget<SessionChatScreen>(find.byType(SessionChatScreen))
    .sessionId;

const _twoNodes = [
  _FakeChatApi._hub,
  Node(
    id: 'n2',
    name: 'macbook',
    os: 'macos',
    isMainHost: false,
    mode: 'offline',
    accentColor: '#4db08c',
  ),
];

const _twoNodeProjects = [
  Project(
    id: 'p1',
    nodeId: 'n1',
    name: 'kame-shell',
    rootPath: '/repo/kame-shell',
    kind: 'git',
  ),
  Project(
    id: 'p2',
    nodeId: 'n2',
    name: 'docs',
    rootPath: '/repo/docs',
    kind: 'folder',
  ),
];

Session _session(
  String id,
  String updatedAt, {
  String source = 'ui',
  String? projectId,
  String? worktreeId,
}) => Session(
  id: id,
  aiProfileId: 'claude',
  nodeId: 'n1',
  projectId: projectId,
  worktreeId: worktreeId,
  source: source,
  busy: source != 'ui',
  updatedAt: updatedAt,
);

/// Older duplicates come first to prove selection is by time, not position.
final _mixedSessions = [
  _session('srv-worker', '2026-12-30T12:00:00Z', source: 'worker'),
  _session('srv-voice', '2026-12-30T11:00:00Z', source: 'voice'),
  _session('srv-old', '2026-12-28T00:00:00Z'),
  _session('srv-new', '2026-12-29T00:00:00Z'),
  _session('p1-worker', '2026-12-30T12:00:00Z',
      source: 'worker', projectId: 'p1'),
  _session('p1-tree', '2026-12-30T10:00:00Z',
      projectId: 'p1', worktreeId: 'wt1'),
  _session('p1-old', '2026-12-28T00:00:00Z', projectId: 'p1'),
  _session('p1-new', '2026-12-29T00:00:00Z', projectId: 'p1'),
  _session('p2-worker', '2026-12-30T12:00:00Z',
      source: 'worker', projectId: 'p2'),
];

void main() {
  test('AppController handles WS streaming deltas, done, failed, and turn.state',
      () async {
    final api = _FakeChatApi();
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

    controller.handleWsEvent(const WsEvent(
      type: 'message.delta',
      data: {'session_id': 's1', 'message_id': 'stream1', 'text': '안녕'},
    ));
    controller.handleWsEvent(const WsEvent(
      type: 'message.delta',
      data: {'session_id': 's1', 'message_id': 'stream1', 'text': '하세요'},
    ));
    expect(controller.messagesForSession('s1').single.content, '안녕하세요');
    expect(controller.isSessionRunning('s1'), isTrue);

    controller.handleWsEvent(const WsEvent(
      type: 'message.done',
      data: {
        'id': 'final1',
        'session_id': 's1',
        'role': 'assistant',
        'content': '안녕하세요!',
      },
    ));
    expect(controller.messagesForSession('s1'), hasLength(1));
    expect(controller.messagesForSession('s1').single.id, 'final1');
    expect(controller.streamingMessageIdForSession('s1'), isNull);
    expect(controller.isSessionRunning('s1'), isFalse);

    controller.handleWsEvent(const WsEvent(
      type: 'turn.state',
      data: {
        'session_id': 's1',
        'status': 'running',
        'started_at': '2026-12-30T10:00:00Z',
      },
    ));
    expect(controller.isSessionRunning('s1'), isTrue);

    controller.handleWsEvent(const WsEvent(
      type: 'message.failed',
      data: {
        'session_id': 's1',
        'message_id': 'bad1',
        'error': '실행 오류',
      },
    ));
    expect(controller.isSessionRunning('s1'), isFalse);
    expect(controller.sessionError('s1'), '실행 오류');

    controller.handleWsEvent(const WsEvent(
      type: 'permission.requested',
      data: {
        'id': 'perm2',
        'session_id': 's1',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'tool_name': 'Edit',
        'prompt': 'lib/main.dart',
        'created_at': '2026-12-30T10:01:00Z',
      },
    ));
    expect(controller.pendingPermissionCount, 2);

    controller.handleWsEvent(const WsEvent(
      type: 'permission.decided',
      data: {'id': 'perm2', 'decision': 'deny'},
    ));
    expect(controller.pendingPermissionCount, 1);

    controller.dispose();
  });

  testWidgets('Chat list shows pending permission, filters by server, and decides quickly',
      (tester) async {
    // Tall enough to show the permission card and every tile without scrolling.
    tester.view.physicalSize = const Size(800, 1200);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);
    final api = _FakeChatApi(nodes: _twoNodes, projects: _twoNodeProjects);
    await _pumpChat(tester, api);

    // Prominent permission request at top.
    expect(find.text('승인 대기 중 (1)'), findsOneWidget);
    expect(find.text('Bash'), findsOneWidget);
    expect(find.text('flutter test'), findsOneWidget);

    expect(find.byKey(const Key('chat.server.n1')), findsOneWidget);
    expect(find.byKey(const Key('chat.server.n2')), findsOneWidget);
    // Pending approval badge on the project whose main chat asked.
    expect(
      find.descendant(
        of: find.byKey(const Key('chat.project.p1')),
        matching: find.text('승인 1'),
      ),
      findsOneWidget,
    );

    await tester.tap(find.widgetWithText(ChoiceChip, 'macbook'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('chat.server.n1')), findsNothing);
    expect(find.byKey(const Key('chat.server.n2')), findsOneWidget);
    expect(find.byKey(const Key('chat.project.p1')), findsNothing);
    expect(find.byKey(const Key('chat.project.p2')), findsOneWidget);

    await tester.tap(find.widgetWithText(ChoiceChip, '전체'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('chat.project.p1')), findsOneWidget);

    // Approve permission from list.
    await tester.tap(find.byKey(const Key('perm.perm1.allow')));
    await tester.pumpAndSettle();
    expect(api.decisions, [(id: 'perm1', decision: 'allow')]);
    expect(find.text('승인 대기 중 (1)'), findsNothing);
  });

  test('projects of one name or repository are grouped', () {
    Project project(String id, String name, [String? repo]) => Project(
      id: id,
      nodeId: 'n-$id',
      name: name,
      rootPath: '/$id',
      kind: 'git',
      repoId: repo,
    );
    List<List<String>> ids(List<Project> projects) => [
      for (final group in groupProjects(projects)) [for (final p in group) p.id],
    ];
    expect(
      ids([
        project('1', 'kame-shell', 'r1'),
        project('2', 'docs'),
        project('3', 'Kame-Shell'),
        project('4', 'kame', 'r1'),
      ]),
      [
        ['1', '3', '4'],
        ['2'],
      ],
    );
    // The last one has the name of the one and the repository of the other.
    expect(
      ids([project('1', 'a', 'r1'), project('2', 'b'), project('3', 'b', 'r1')]),
      [
        ['1', '2', '3'],
      ],
    );
  });

  testWidgets('A project on two servers is one group with a row for each', (
    tester,
  ) async {
    final api = _FakeChatApi(
      permissions: [],
      sessions: [],
      nodes: _twoNodes,
      projects: const [
        Project(
          id: 'p1',
          nodeId: 'n1',
          name: 'kame-shell',
          rootPath: '/a',
          kind: 'git',
        ),
        Project(
          id: 'p2',
          nodeId: 'n2',
          name: 'kame-shell',
          rootPath: '/b',
          kind: 'git',
        ),
      ],
    );
    await _pumpChat(tester, api);
    expect(find.text('kame-shell · 서버 2곳'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const Key('chat.project.p2')),
        matching: find.text('macbook'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('Chat list hides worker and older duplicate sessions',
      (tester) async {
    final api = _FakeChatApi(permissions: [], sessions: _mixedSessions);
    final controller = await _pumpChat(tester, api);

    expect(controller.serverMainSessionForNode('n1')?.id, 'srv-new');
    expect(controller.projectMainSessionForProject('p1')?.id, 'p1-new');
    expect(controller.projectMainSessionForProject('p2'), isNull);

    // One tile per server and project, regardless of the number of sessions.
    expect(
      find.byWidgetPredicate((w) {
        final key = w.key;
        return key is ValueKey<String> &&
            (key.value.startsWith('chat.server.') ||
                key.value.startsWith('chat.project.'));
      }),
      findsNWidgets(3),
    );
    // Only background sessions are busy, so nothing is shown as running.
    expect(find.textContaining('실행 중'), findsNothing);

    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 'p1-new');
    expect(api.createdSessions, isEmpty);
  });

  testWidgets('Main chats open the existing session or create one on demand',
      (tester) async {
    final api = _FakeChatApi(permissions: [], sessions: []);
    final controller = await _pumpChat(tester, api);

    await tester.tap(find.byKey(const Key('chat.server.n1')));
    await tester.pumpAndSettle();
    expect(api.createdSessions, [(aiProfileId: 'claude', projectId: null)]);
    expect(find.text('turtleserver 메인 채팅'), findsOneWidget);
    await tester.pageBack();
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();
    expect(api.createdSessions.last, (aiProfileId: 'claude', projectId: 'p1'));
    await tester.pageBack();
    await tester.pumpAndSettle();

    // Reopening reuses both sessions.
    await tester.tap(find.byKey(const Key('chat.server.n1')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 's-new-1');
    expect(api.createdSessions, hasLength(2));

    // A fresh chat replaces the current one as the main chat.
    await tester.tap(find.byKey(const Key('chat.session.menu')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('chat.menu.new_chat')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 's-new-3');
    expect(controller.serverMainSessionForNode('n1')?.id, 's-new-3');
    expect(controller.activeSessionId, 's-new-3');
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byType(ChatTabScreen), findsOneWidget);
  });

  testWidgets('Simultaneous opens create a single session', (tester) async {
    final api = _FakeChatApi(permissions: [], sessions: []);
    final controller = await _pumpChat(tester, api);
    final node = controller.nodes.first;

    final opened = await Future.wait([
      controller.openOrCreateServerChat(node),
      controller.openOrCreateServerChat(node),
    ]);
    expect(opened.first.id, opened.last.id);
    expect(api.createdSessions, hasLength(1));
  });

  testWidgets('A server without its own AI never opens a chat on another server',
      (tester) async {
    final api = _FakeChatApi(
      nodes: _twoNodes,
      permissions: [],
      sessions: [],
    );
    final controller = await _pumpChat(tester, api);

    await tester.tap(find.byKey(const Key('chat.server.n2')));
    await tester.pumpAndSettle();
    expect(find.byType(SessionChatScreen), findsNothing);
    expect(find.textContaining('채팅 열기 실패'), findsOneWidget);
    expect(controller.sessions, isEmpty);
    expect(api.sessions, isEmpty);
  });

  testWidgets('Session chat shows the latest 10 messages until older are loaded',
      (tester) async {
    tester.view.physicalSize = const Size(800, 4000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);
    final api = _FakeChatApi(
      permissions: [],
      messagesBySession: {
        's1': [
          for (var i = 1; i <= 25; i++)
            ChatMessage(
              id: 'm$i',
              sessionId: 's1',
              role: 'user',
              content: '메시지 $i번',
            ),
        ],
      },
    );
    await _pumpChat(tester, api);
    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();

    final loadOlder = find.byKey(const Key('chat.load_older'));
    final messages = find.textContaining(RegExp(r'^메시지 \d+번$'));
    expect(messages, findsNWidgets(10));
    expect(find.text('메시지 15번'), findsNothing);
    expect(find.text('메시지 16번'), findsOneWidget);
    expect(find.text('메시지 25번'), findsOneWidget);
    expect(find.text('이전 메시지 더 보기 (15개)'), findsOneWidget);

    await tester.tap(loadOlder);
    await tester.pumpAndSettle();
    expect(messages, findsNWidgets(20));
    expect(find.text('이전 메시지 더 보기 (5개)'), findsOneWidget);

    await tester.tap(loadOlder);
    await tester.pumpAndSettle();
    expect(messages, findsNWidgets(25));
    expect(loadOlder, findsNothing);
  });

  testWidgets('Server list opens the server main chat in one tap',
      (tester) async {
    final api = _FakeChatApi(
      nodes: _twoNodes,
      permissions: [],
      sessions: _mixedSessions,
    );
    await _pumpChat(
      tester,
      api,
      home: (c) => ServerListScreen(controller: c, onOpenSettings: () {}),
    );

    // Offline servers offer waking instead of a chat.
    expect(find.byKey(const Key('servers.chat.n2')), findsNothing);
    await tester.tap(find.byKey(const Key('servers.chat.n1')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 'srv-new');
    await tester.pageBack();
    await tester.pumpAndSettle();

    await tester.tap(find.text('turtleserver'));
    await tester.pumpAndSettle();
    expect(find.byType(ServerDetailScreen), findsOneWidget);
  });

  testWidgets('Server detail opens the server and project main chats',
      (tester) async {
    final api = _FakeChatApi(
      nodes: _twoNodes,
      projects: _twoNodeProjects,
      permissions: [],
      sessions: _mixedSessions,
    );
    await _pumpChat(
      tester,
      api,
      home: (c) => ServerDetailScreen(
        controller: c,
        nodeId: 'n1',
        fallbackNode: _twoNodes.first,
      ),
    );

    await tester.tap(find.byKey(const Key('server.detail.main_chat')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 'srv-new');
    await tester.pageBack();
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('server.project.p2')), findsNothing);
    await tester.tap(find.byKey(const Key('server.project.p1')));
    await tester.pumpAndSettle();
    expect(_openSessionId(tester), 'p1-new');
  });

  testWidgets('Session conversation streams deltas, sends, cancels, and approves inline permission',
      (tester) async {
    final api = _FakeChatApi();
    final controller = await _pumpChat(tester, api);

    await tester.tap(find.byKey(const Key('chat.project.p1')));
    await tester.pumpAndSettle();

    expect(find.text('테스트 실행해줘'), findsOneWidget);
    expect(find.text('pytest를 실행하겠습니다.'), findsOneWidget);
    // Inline permission card inside conversation.
    expect(find.text('flutter test'), findsOneWidget);

    await tester.tap(find.byKey(const Key('perm.perm1.always_allow')));
    await tester.pumpAndSettle();
    expect(api.decisions, [(id: 'perm1', decision: 'always_allow')]);

    // Dismiss floating approval snackbar covering the composer bar.
    ScaffoldMessenger.of(tester.element(find.byType(Scaffold).last))
        .clearSnackBars();
    await tester.pumpAndSettle();

    // Send message with in-flight completer to exercise cancel button and WS delta.
    api.pendingSendCompleter = Completer<ChatMessage>();
    await tester.enterText(
      find.byKey(const Key('chat.composer.input')),
      '계속 진행해줘',
    );
    await tester.tap(find.byKey(const Key('chat.composer.send')));
    await tester.pump();

    expect(api.sentMessages, [(sessionId: 's1', content: '계속 진행해줘')]);
    expect(find.byKey(const Key('chat.composer.cancel')), findsOneWidget);

    controller.handleWsEvent(const WsEvent(
      type: 'message.delta',
      data: {
        'session_id': 's1',
        'message_id': 'ws-m1',
        'text': '진행 중입니다...',
      },
    ));
    await tester.pump();
    expect(find.text('진행 중입니다...'), findsOneWidget);

    await tester.tap(find.byKey(const Key('chat.composer.cancel')));
    await tester.pumpAndSettle();
    expect(api.canceledSessions, ['s1']);
  });
}
