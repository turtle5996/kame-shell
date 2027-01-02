import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../models/models.dart';
import '../services/kame_api.dart';
import '../services/kame_ws.dart';
import '../services/live_audio_bridge.dart';
import '../services/notification_service.dart';
import '../services/storage.dart';
import '../services/push_service.dart';
import 'live_call_controller.dart';
import 'music_controller.dart';

typedef KameApiFactory = KameApi Function(ServerConnection connection);
typedef KameWsFactory = KameWsClient Function(ServerConnection connection);

class ConnectionTestResult {
  const ConnectionTestResult({
    required this.ok,
    required this.message,
    this.version,
  });

  final bool ok;
  final String message;
  final String? version;
}

class AppController extends ChangeNotifier {
  AppController({
    required this._storage,
    KameApiFactory? apiFactory,
    this._wsFactory,
    this._api,
    ServerConnection? initialConnection,
    NotificationService? notificationService,
    PushService? pushService,
    LiveAudioBridge? liveAudioBridge,
    WsChannelConnector? liveWsConnector,
    DateTime Function()? clock,
  }) : _apiFactory = apiFactory ?? _defaultApiFactory,
       _connection = initialConnection,
       _push = pushService ?? PushService(),
       _notificationService = notificationService ?? FakeNotificationService(),
       _ownsNotificationService = notificationService == null,
       _clock = clock ?? DateTime.now {
    music = MusicController(() => _api, () => _connection);
    _liveCall = LiveCallController(
      music: music,
      connectionProvider: () => _connection,
      apiProvider: () => _api,
      audioBridge: liveAudioBridge,
      wsConnector: liveWsConnector,
      clock: _clock,
    );
    _liveCall.addListener(_notify);
    if (_storage case final AudioPrefsStorage audioStorage) {
      music.onVolumeChanged = (v) => _saveAudioPrefs(audioStorage);
      music.onDuckingModeChanged = (m) => _saveAudioPrefs(audioStorage);
      _liveCall.onMicVolumeChanged = (v) => _saveAudioPrefs(audioStorage);
      _liveCall.onVoiceVolumeChanged = (v) => _saveAudioPrefs(audioStorage);
    }
  }

  void _saveAudioPrefs(AudioPrefsStorage audioStorage) {
    unawaited(
      audioStorage.saveAudioPrefs(
        AudioPrefs(
          micVolume: _liveCall.micVolume,
          voiceVolume: _liveCall.voiceVolume,
          musicVolume: music.volume,
          musicDucking: music.duckingMode.toWire(),
        ),
      ),
    );
  }

  static KameApi _defaultApiFactory(ServerConnection connection) =>
      HttpKameApi(baseUrl: connection.url, token: connection.token);

  final AppStorage _storage;
  final KameApiFactory _apiFactory;
  final KameWsFactory? _wsFactory;
  final NotificationService _notificationService;
  final bool _ownsNotificationService;
  final DateTime Function() _clock;

  late final MusicController music;
  late final LiveCallController _liveCall;
  LiveCallController get liveCall => _liveCall;

  KameApi? _api;
  final computerStatuses = ValueNotifier<Map<String, ComputerStatusEvent>>(
    const {},
  );
  KameWsClient? _wsClient;
  StreamSubscription<WsEvent>? _wsEventSub;
  StreamSubscription<WsLinkState>? _wsLinkSub;

  ServerConnection? _connection;
  WsLinkState _linkState = WsLinkState.offline;
  bool _initialized = false;
  bool _loading = false;
  bool _refreshing = false;
  bool _quotasLoading = false;
  String? _error;
  String? _quotasError;
  String? _hubVersion;
  Node? _ownNode;
  List<Node> _nodes = const [];
  List<Worker> _workers = const [];
  List<Project> _projects = const [];
  List<AiProfile> _profiles = const [];
  List<Session> _sessions = const [];
  List<PermissionRequest> _pendingPermissions = const [];
  QuotaSnapshot? _quotas;
  GoogleAccount? _googleAccount;
  NotificationPrefs _notificationPrefs = const NotificationPrefs();
  final Map<String, NodePingResult> _nodePings = {};
  final Set<String> _pingingNodeIds = {};
  final Set<String> _wakingNodeIds = {};
  final Map<String, List<ChatMessage>> _messagesBySession = {};
  final Map<String, String> _streamingMessageIdBySession = {};
  final Set<String> _loadingMessageSessionIds = {};
  final Set<String> _sendingSessionIds = {};
  final Set<String> _cancelingSessionIds = {};
  final Map<String, String> _sessionErrors = {};
  final Map<String, String> _sessionLocalTitles = {};
  final Set<String> _decidingPermissionIds = {};
  final Map<String, Future<Session>> _openingMainChats = {};
  List<Automation> _automations = const [];
  bool _automationsLoading = false;
  String? _automationsError;
  String? _activeSessionId;

  // Notification deduplication & transition tracking.
  final Set<String> _notifiedPermissionIds = {};
  final Set<String> _notifiedReplyIds = {};
  final Set<String> _replyNotifiedForRunningTurn = {};
  final Set<String> _notifiedWorkerKeys = {};
  final Map<String, String> _knownWorkerStatuses = {};
  final Set<String> _knownOnlineNodeIds = {};
  final Set<String> _notifiedOfflineNodeIds = {};
  final Set<String> _notifiedLowQuotaKeys = {};
  bool _mailBaselineSeeded = false;
  final Set<String> _knownUnreadMailIds = {};
  final Set<String> _notifiedCalendarEventIds = {};
  bool _disposed = false;

  NotificationService get notificationService => _notificationService;
  String? get activeSessionId => _activeSessionId;
  List<Automation> get automations => _automations;
  bool get automationsLoading => _automationsLoading;
  String? get automationsError => _automationsError;

  void setActiveSession(String? sessionId) {
    _activeSessionId = sessionId;
  }

  ServerConnection? get connection => _connection;
  bool get isConfigured => _connection?.isConfigured ?? false;
  WsLinkState get linkState => _linkState;
  bool get initialized => _initialized;
  bool get loading => _loading;
  bool get refreshing => _refreshing;
  bool get quotasLoading => _quotasLoading;
  String? get error => _error;
  String? get quotasError => _quotasError;
  String? get hubVersion => _hubVersion;
  Node? get ownNode => _ownNode;
  List<Node> get nodes => _nodes;
  List<Worker> get workers => _workers;
  List<Project> get projects => _projects;
  List<AiProfile> get profiles => _profiles;
  List<Session> get sessions => _sessions;
  List<PermissionRequest> get pendingPermissions => _pendingPermissions;
  int get pendingPermissionCount => _pendingPermissions.length;
  QuotaSnapshot? get quotas => _quotas;
  GoogleAccount? get googleAccount => _googleAccount;
  NotificationPrefs get notificationPrefs => _notificationPrefs;
  NodePingResult? pingForNode(String nodeId) => _nodePings[nodeId];
  bool isPingingNode(String nodeId) => _pingingNodeIds.contains(nodeId);
  bool isWakingNode(String nodeId) => _wakingNodeIds.contains(nodeId);

  List<Worker> runningWorkersForNode(String nodeId) =>
      _workers.where((w) => w.nodeId == nodeId && w.isRunning).toList();

  List<Worker> recentFinishedWorkersForNode(String nodeId, {int limit = 10}) =>
      _workers
          .where((w) => w.nodeId == nodeId && !w.isRunning)
          .take(limit)
          .toList();

  List<Worker> workersForNode(String nodeId) =>
      _workers.where((w) => w.nodeId == nodeId).toList();

  AiProfile? profileById(String id) {
    for (final profile in _profiles) {
      if (profile.id == id) return profile;
    }
    return null;
  }

  Project? projectById(String id) {
    for (final project in _projects) {
      if (project.id == id) return project;
    }
    return null;
  }

  Node? nodeById(String id) {
    for (final node in _nodes) {
      if (node.id == id) return node;
    }
    return null;
  }

  Session? sessionById(String id) {
    for (final session in _sessions) {
      if (session.id == id) return session;
    }
    return null;
  }

  List<PermissionRequest> pendingPermissionsForSession(String sessionId) =>
      _pendingPermissions.where((p) => p.sessionId == sessionId).toList();

  bool isDecidingPermission(String id) => _decidingPermissionIds.contains(id);

  List<ChatMessage> messagesForSession(String sessionId) =>
      _messagesBySession[sessionId] ?? const [];

  bool isLoadingMessages(String sessionId) =>
      _loadingMessageSessionIds.contains(sessionId);

  bool isSendingMessage(String sessionId) =>
      _sendingSessionIds.contains(sessionId);

  bool isCancelingSession(String sessionId) =>
      _cancelingSessionIds.contains(sessionId);

  bool isSessionRunning(String sessionId) {
    final session = sessionById(sessionId);
    return (session?.isRunning ?? false) ||
        _sendingSessionIds.contains(sessionId);
  }

  String? streamingMessageIdForSession(String sessionId) =>
      _streamingMessageIdBySession[sessionId];

  String? sessionError(String sessionId) => _sessionErrors[sessionId];

  String? localSessionTitle(String sessionId) => _sessionLocalTitles[sessionId];

  String sessionDisplayTitle(Session session) {
    final local = _sessionLocalTitles[session.id];
    if (local != null && local.trim().isNotEmpty) return local.trim();
    final profileName =
        profileById(session.aiProfileId)?.name ?? session.aiProfileId;
    if (_isSet(session.projectId)) {
      return projectById(session.projectId!)?.name ?? profileName;
    }
    final node = nodeById(session.nodeId);
    return node != null ? '${node.name} 메인 채팅' : profileName;
  }

  static bool _isSet(String? value) => value != null && value.isNotEmpty;

  /// Whether the user started this chat in the app, as opposed to workers,
  /// voice calls, bots, automations, etc.
  bool isMainUiSession(Session s) => !_isSet(s.source) || s.source == 'ui';

  /// How the notice starts that the server puts into the chat of an AI when one
  /// of its workers ends.
  static final _workerNotice = RegExp(r'^워커 작업 (완료|실패|취소): ');

  /// Whether a reply answers the user, rather than another AI. A session that is
  /// not known here is most likely that of a worker that was just started.
  bool _answersUser(String sessionId, [String content = '']) {
    final session = sessionById(sessionId);
    return session != null &&
        isMainUiSession(session) &&
        !_workerNotice.hasMatch(content);
  }

  AiProfile? _firstProfileWhere(bool Function(AiProfile p) test) {
    for (final profile in _profiles) {
      if (test(profile)) return profile;
    }
    return null;
  }

  AiProfile? primaryProfileForNode(Node node) =>
      _firstProfileWhere((p) => p.id == node.primaryAiProfileId) ??
      _firstProfileWhere((p) => p.defaultNodeId == node.id) ??
      (node.isMainHost
          ? _firstProfileWhere((p) => p.defaultNodeId == null)
          : null) ??
      _profiles.firstOrNull;

  AiProfile? defaultProfileForProject(Project project) {
    final own = _firstProfileWhere((p) => p.id == project.defaultAiProfileId);
    if (own != null) return own;
    final node = nodeById(project.nodeId);
    return node != null ? primaryProfileForNode(node) : _profiles.firstOrNull;
  }

  /// Most recent matching session; the earliest in list order wins ties.
  Session? _latestSessionWhere(bool Function(Session s) test) {
    final epoch = DateTime.fromMillisecondsSinceEpoch(0, isUtc: true);
    Session? best;
    var bestAt = epoch;
    for (final session in _sessions) {
      if (!test(session)) continue;
      final at =
          DateTime.tryParse(session.updatedAt ?? '') ??
          DateTime.tryParse(session.createdAt ?? '') ??
          epoch;
      if (best == null || at.isAfter(bestAt)) {
        best = session;
        bestAt = at;
      }
    }
    return best;
  }

  Session? serverMainSessionForNode(String nodeId) => _latestSessionWhere(
    (s) => isMainUiSession(s) && !_isSet(s.projectId) && s.nodeId == nodeId,
  );

  Session? projectMainSessionForProject(String projectId) =>
      _latestSessionWhere(
        (s) =>
            isMainUiSession(s) &&
            s.projectId == projectId &&
            !_isSet(s.worktreeId),
      );

  KameApi? get api => _api;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  final PushService _push;
  String? _deviceId;
  String? _pushToken;
  String pushStatus = '로컬 알림 사용 중';
  Future<void> _pushQueue = Future.value();

  Future<void> startPush(String deviceId) {
    _deviceId = deviceId;
    return _push.initialize(
      onToken: _onToken,
      onMessage: _emitNotification,
      onTap: _notificationService.emitTap,
    );
  }

  void _onToken(String token) {
    if (_disposed) return;
    _pushToken = token;
    unawaited(_syncPush());
  }

  Future<void> _syncPush() {
    final client = _api;
    final device = _deviceId;
    final token = _pushToken;
    if (client == null || device == null || token == null) {
      return Future.value();
    }
    return _pushQueue = _pushQueue.then((_) async {
      if (_disposed || client != _api || token != _pushToken) return;
      try {
        await client.registerPush(
          token,
          Platform.isIOS ? 'ios' : 'android',
          device,
          _notificationPrefs,
        );
        final configured = await client.pushConfigured();
        if (client == _api) {
          pushStatus = configured ? '푸시 알림 연결됨' : '서버 푸시 설정 필요';
        }
      } catch (_) {
        if (client == _api) pushStatus = '푸시 등록 실패 · 다시 연결할 때 재시도';
      }
      _notify();
    });
  }

  Future<void> _unregister() async {
    final device = _deviceId;
    final client = _api;
    if (device == null || client == null || _pushToken == null) return;
    await _safeLoad(
      () => _pushQueue
          .then((_) => client.unregisterPush(device))
          .timeout(const Duration(seconds: 3)),
    );
  }

  KameApi? _probing;
  final _failedAt = <String, DateTime>{};
  String get linkLabel => _probing != null
      ? '대체 서버 확인 중'
      : switch (_linkState) {
          WsLinkState.connecting => '연결 중',
          WsLinkState.online => '연결됨',
          WsLinkState.offline => '오프라인',
        };

  Future<void> _storePool(
    List<ServerEndpoint> servers,
    List<String> removed,
  ) async {
    final current = _connection;
    if (current == null) return;
    final updated = current.copyWith(
      servers: List.unmodifiable(servers),
      removedUrls: List.unmodifiable(removed),
    );
    _connection = updated;
    _notify();
    await _storage.saveConnection(updated);
  }

  Future<void> addServer(ServerEndpoint server) async {
    final current = _connection;
    if (current == null || current.servers.any((s) => s.url == server.url)) {
      return;
    }
    await _storePool([
      ...current.servers,
      server,
    ], [...current.removedUrls]..remove(server.url));
  }

  Future<void> removeServer(String url) async {
    final current = _connection;
    if (current == null || current.url == url) return;
    await _storePool(current.servers.where((s) => s.url != url).toList(), [
      ...current.removedUrls,
      url,
    ]);
  }

  Future<void> moveServer(int from, int to) async {
    final current = _connection;
    if (current == null) return;
    final list = [...current.servers];
    list.insert(to, list.removeAt(from));
    await _storePool(list, current.removedUrls);
  }

  Future<void> discoverServers() async {
    final client = _api;
    if (client == null) return;
    await _safeLoad(() async {
      final peers = await client.discoverServers();
      final current = _connection;
      if (_disposed || current == null || client != _api) return;
      final known = {for (final s in current.servers) s.url: s};
      for (final peer in peers) {
        if (!current.removedUrls.contains(peer.url)) known[peer.url] = peer;
      }
      if (!listEquals(known.values.toList(), current.servers)) {
        await _storePool(known.values.toList(), current.removedUrls);
      }
    });
  }

  Future<void> _failover(KameApi source) async {
    final current = _connection;
    if (_disposed ||
        source != _api ||
        current == null ||
        _probing != null ||
        current.servers.length < 2) {
      return;
    }
    // A server can pass HTTP probes while its WebSocket keeps dropping.
    // Let the normal socket backoff run instead of bouncing between peers.
    _failedAt[current.url] = _clock();
    _probing = source;
    _notify();
    try {
      for (final server in current.servers) {
        if (_disposed || source != _api) return;
        if (server.url == current.url) continue;
        final failed = _failedAt[server.url];
        if (failed != null &&
            _clock().difference(failed) < const Duration(seconds: 10)) {
          continue;
        }
        final candidate = ServerConnection(
          url: server.url,
          name: server.name,
          token: current.token,
        );
        final probe = _apiFactory(candidate);
        try {
          await probe.health().timeout(const Duration(seconds: 3));
          final node = await probe.getOwnNode().timeout(
            const Duration(seconds: 3),
          );
          if (node.id.isEmpty) continue;
        } catch (_) {
          continue;
        } finally {
          probe.close();
        }
        if (_disposed || source != _api) return;
        final latest = _connection!;
        if (!latest.servers.any((s) => s.url == server.url)) continue;
        final next = candidate.copyWith(
          servers: latest.servers,
          removedUrls: latest.removedUrls,
        );
        _probing = null;
        _activate(next);
        await _storage.saveConnection(next);
        await refreshAll();
        return;
      }
    } finally {
      if (_probing == source) _probing = null;
      _notify();
    }
  }

  void _activate(ServerConnection connection, {KameApi? existing}) {
    _probing = null;
    if (_api != existing) _api?.close();
    _connection = connection;
    final client = _api = existing ?? _apiFactory(connection);
    if (client is HttpKameApi) {
      client.onUnreachable = () => unawaited(_failover(client));
    }
    _ownNode = null;
    _error = null;
    _linkState = WsLinkState.connecting;
    _pushQueue = Future.value();
    _connectWs();
    unawaited(discoverServers());
    unawaited(_syncPush());
    _notify();
  }

  ServerConnection _withActive(ServerConnection connection) {
    final server = parseEndpoint({
      'url': normalizeBaseUrl(connection.url),
      'name': connection.name,
    });
    if (server == null) return connection;
    if (connection.servers.any((s) => s.url == server.url)) {
      return connection.copyWith(url: server.url);
    }
    return connection.copyWith(
      url: server.url,
      servers: [...connection.servers, server],
      removedUrls: [...connection.removedUrls]..remove(server.url),
    );
  }

  Future<void> initialize({bool waitForRefresh = true}) async {
    _notificationPrefs = await _storage.loadNotificationPrefs();
    if (_storage case final AudioPrefsStorage audioStorage) {
      final audio = await audioStorage.loadAudioPrefs();
      music.loadAudioPrefs(
        volume: audio.musicVolume,
        duckingMode: MusicDuckingMode.fromWire(audio.musicDucking),
      );
      _liveCall.loadAudioPrefs(
        micVolume: audio.micVolume,
        voiceVolume: audio.voiceVolume,
      );
    }
    _connection ??= await _storage.loadConnection();
    _initialized = true;
    _notify();

    if (isConfigured) {
      _activate(_withActive(_connection!), existing: _api);
      if (waitForRefresh) {
        await refreshAll();
      } else {
        unawaited(refreshAll());
      }
    }
  }

  /// Called when the app returns to foreground.
  Future<void> handleAppResumed() async {
    if (!isConfigured) return;
    unawaited(_push.refresh(_onToken));
    if (_wsFactory != null &&
        (_wsClient == null || _linkState == WsLinkState.offline)) {
      _connectWs();
    }
    await refreshAll();
  }

  void _connectWs() {
    _wsEventSub?.cancel();
    _wsLinkSub?.cancel();
    _wsClient?.dispose();
    _wsClient = null;
    computerStatuses.value = const {};

    final conn = _connection;
    if (conn == null || !conn.isConfigured) {
      _linkState = WsLinkState.offline;
      return;
    }

    final factory = _wsFactory;
    if (factory == null) {
      _linkState = WsLinkState.offline;
      return;
    }

    final client = factory(conn);
    _wsClient = client;
    var reconnect = false;
    _wsLinkSub = client.linkStates.listen((state) {
      if (client != _wsClient || _disposed) return;
      final api = _api;
      _linkState = state;
      if (state != WsLinkState.online) computerStatuses.value = const {};
      if (state == WsLinkState.offline && api != null) {
        reconnect = true;
        unawaited(_failover(api));
      }
      if (state == WsLinkState.online && reconnect) {
        reconnect = false;
        unawaited(discoverServers());
        unawaited(_syncPush());
      }
      _notify();
    });
    _wsEventSub = client.events.listen(handleWsEvent);
    client.connect();
  }

  Future<void> refreshAll() async {
    final client = _api;
    if (client == null || !isConfigured) return;

    final isFirstLoad = _nodes.isEmpty;
    if (isFirstLoad) {
      _loading = true;
    } else {
      _refreshing = true;
    }
    _error = null;
    _notify();

    try {
      Future<void> load<T>(Future<T> request, void Function(T) apply) =>
          _safeLoad(() async {
            final value = await request;
            if (!_disposed && client == _api) apply(value);
          });
      await Future.wait<void>([
        load(client.health(), (info) => _hubVersion = info.version),
        load(client.getOwnNode(), (node) => _ownNode = node),
        client.listNodes().then((value) {
          if (!_disposed && client == _api) _applyNodesSnapshot(value);
        }),
        load(client.listWorkers(), _applyWorkersSnapshot),
        load(client.listProjects(), (v) => _projects = v),
        load(client.listProfiles(), (v) => _profiles = v),
        load(client.listSessions(), (v) => _sessions = v),
        load(client.listPendingPermissions(), (v) {
          _pendingPermissions = v;
          _notifiedPermissionIds.addAll(v.map((p) => p.id));
        }),
        load(client.getGoogleAccount(), (v) => _googleAccount = v),
        load(client.listAutomations(), (v) => _automations = v),
      ]);
    } catch (e) {
      if (client == _api) {
        _error = e is ApiException ? e.message : '서버에 연결할 수 없습니다.';
      }
    } finally {
      if (client == _api) {
        _loading = false;
        _refreshing = false;
        _notify();
      }
    }

    if (_disposed || client != _api) return;
    await refreshQuotas(force: false);
    if (_googleAccount?.connected == true &&
        (_notificationPrefs.newMail || _notificationPrefs.calendarReminder)) {
      await refreshGoogleAlerts();
    }
  }

  Future<void> _safeLoad(Future<void> Function() task) async {
    try {
      await task();
    } catch (_) {
      // Optional endpoints may be unavailable on older servers.
    }
  }

  Future<void> refreshQuotas({bool force = false}) async {
    final client = _api;
    if (client == null || !isConfigured) return;

    _quotasLoading = true;
    _quotasError = null;
    _notify();

    try {
      final snapshot = await client.getQuotas(refresh: force);
      if (client != _api || _disposed) return;
      _quotas = snapshot;
      _checkLowQuotaNotifications(_quotas);
    } catch (e) {
      if (client == _api) {
        _quotasError = e is ApiException ? e.message : e.toString();
      }
    } finally {
      if (client == _api) {
        _quotasLoading = false;
        _notify();
      }
    }
  }

  // FCM and the socket can deliver the same event while the app is open.
  final _recentNotifications = <String, DateTime>{};

  void _emitNotification(AppNotification notification) {
    if (_disposed || !notification.enabledBy(_notificationPrefs)) return;
    final now = _clock();
    _recentNotifications.removeWhere(
      (_, when) => now.difference(when) > const Duration(minutes: 1),
    );
    if (_recentNotifications.containsKey(notification.id)) return;
    _recentNotifications[notification.id] = now;
    unawaited(_notificationService.show(notification));
  }

  void _applyNodesSnapshot(List<Node> nextNodes) {
    for (final node in nextNodes) {
      _trackNodeTransition(node);
    }
    _nodes = nextNodes;
  }

  void _trackNodeTransition(Node node) {
    if (node.isOnline) {
      _knownOnlineNodeIds.add(node.id);
      _notifiedOfflineNodeIds.remove(node.id);
      return;
    }
    final wasOnline = _knownOnlineNodeIds.remove(node.id);
    if (wasOnline &&
        _notifiedOfflineNodeIds.add(node.id) &&
        !_notificationPrefs.mutesNode(node.name)) {
      _emitNotification(
        AppNotification(
          id: 'node-offline:${node.id}',
          kind: KameNotificationKind.nodeOffline,
          title: '서버 연결 끊김',
          body: '${node.name} 서버가 오프라인 상태입니다.',
          targetTab: 0,
        ),
      );
    }
  }

  static const _terminalWorkerStatuses = {'done', 'failed', 'canceled'};

  void _applyWorkersSnapshot(List<Worker> nextWorkers) {
    for (final worker in nextWorkers) {
      _trackWorkerTransition(worker);
    }
    _workers = nextWorkers;
  }

  void _trackWorkerTransition(Worker worker) {
    final prevStatus = _knownWorkerStatuses[worker.id];
    _knownWorkerStatuses[worker.id] = worker.status;

    if (!_terminalWorkerStatuses.contains(worker.status)) {
      return;
    }
    // Notify only when transitioning from a non-terminal state (typically running).
    if (prevStatus == null || _terminalWorkerStatuses.contains(prevStatus)) {
      return;
    }
    // One that an AI started reports to the chat of that AI.
    if (_isSet(worker.notifySessionId)) return;
    final dedupKey = '${worker.id}:${worker.status}';
    if (!_notifiedWorkerKeys.add(dedupKey)) return;

    final statusLabel = switch (worker.status) {
      'done' => '완료',
      'failed' => '실패',
      'canceled' => '취소됨',
      _ => worker.status,
    };
    _emitNotification(
      AppNotification(
        id: 'worker:$dedupKey',
        kind: KameNotificationKind.workerResult,
        title: '작업 $statusLabel',
        body: worker.title,
        targetTab: 0,
      ),
    );
  }

  void _checkLowQuotaNotifications(QuotaSnapshot? snapshot) {
    if (snapshot == null) return;
    final currentLowKeys = <String>{};
    for (final provider in snapshot.providers) {
      for (final bucket in provider.buckets) {
        final key = '${provider.provider}:${bucket.id}';
        if (bucket.remainingPercent < 20) {
          currentLowKeys.add(key);
          if (_notifiedLowQuotaKeys.add(key)) {
            final pct = bucket.remainingPercent.round();
            _emitNotification(
              AppNotification(
                id: 'quota:$key',
                kind: KameNotificationKind.lowQuota,
                title: '토큰 부족 경고',
                body: '${provider.name} ${bucket.label} 남은 양 $pct%',
                targetTab: 3,
              ),
            );
          }
        }
      }
    }
    _notifiedLowQuotaKeys.removeWhere((k) => !currentLowKeys.contains(k));
  }

  /// Checks Google Mail (unread primary) and Calendar (events within 10 min)
  /// and fires notifications for newly detected items.
  Future<void> refreshGoogleAlerts() async {
    final client = _api;
    final account = _googleAccount;
    if (client == null || account == null || !account.connected) return;

    if (account.mail && _notificationPrefs.newMail) {
      await _safeLoad(() async {
        final reply = await client.googleAction({
          'action': 'mail',
          'limit': 10,
        });
        final unreadIds = reply.mails
            .where((m) => m.unread && m.id.isNotEmpty)
            .toList();
        if (!_mailBaselineSeeded) {
          _mailBaselineSeeded = true;
          for (final m in unreadIds) {
            _knownUnreadMailIds.add(m.id);
          }
        } else {
          for (final mail in unreadIds) {
            if (_knownUnreadMailIds.add(mail.id)) {
              final title = mail.subject.isNotEmpty ? mail.subject : '(제목 없음)';
              _emitNotification(
                AppNotification(
                  id: 'mail:${mail.id}',
                  kind: KameNotificationKind.newMail,
                  title: '새 메일',
                  body: '${mail.from}: $title',
                  targetTab: 2,
                ),
              );
            }
          }
        }
      });
    }

    if (account.calendar && _notificationPrefs.calendarReminder) {
      await _safeLoad(() async {
        final now = _clock();
        final todayStr = _isoDate(now);
        final tomorrowStr = _isoDate(now.add(const Duration(days: 1)));
        final reply = await client.googleAction({
          'action': 'events',
          'from': todayStr,
          'to': tomorrowStr,
        });
        for (final event in reply.events) {
          if (event.allDay || event.id.isEmpty) continue;
          final start = DateTime.tryParse(event.start)?.toUtc();
          if (start == null) continue;
          final diff = start.difference(now.toUtc());
          if (diff >= Duration.zero && diff <= const Duration(minutes: 10)) {
            if (_notifiedCalendarEventIds.add(event.id)) {
              final mins = diff.inMinutes;
              final when = mins <= 0 ? '곧 시작' : '$mins분 후 시작';
              _emitNotification(
                AppNotification(
                  id: 'cal:${event.id}',
                  kind: KameNotificationKind.calendarReminder,
                  title: '일정 알림 · $when',
                  body: event.title,
                  targetTab: 2,
                ),
              );
            }
          }
        }
      });
    }
  }

  String _isoDate(DateTime dt) {
    final y = dt.year.toString().padLeft(4, '0');
    final m = dt.month.toString().padLeft(2, '0');
    final d = dt.day.toString().padLeft(2, '0');
    return '$y-$m-$d';
  }

  void _upsertWorker(Worker worker) {
    _trackWorkerTransition(worker);
    final idx = _workers.indexWhere((w) => w.id == worker.id);
    if (idx >= 0) {
      final next = List<Worker>.of(_workers);
      next[idx] = worker;
      _workers = next;
    } else {
      _workers = [worker, ..._workers];
    }
  }

  Future<Worker> getWorker(String workerId) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final fetched = await client.getWorker(workerId);
    _upsertWorker(fetched);
    _notify();
    return fetched;
  }

  Future<Worker> cancelWorker(String workerId) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final updated = await client.cancelWorker(workerId);
    _upsertWorker(updated);
    _notify();
    return updated;
  }

  Future<void> refreshAutomations() async {
    final client = _api;
    if (client == null || !isConfigured) return;

    _automationsLoading = true;
    _automationsError = null;
    _notify();
    try {
      _automations = await client.listAutomations();
    } catch (e) {
      _automationsError = e is ApiException ? e.message : e.toString();
    } finally {
      _automationsLoading = false;
      _notify();
    }
  }

  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  }) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final updated = await client.updateAutomation(
      id,
      enabled: enabled,
      name: name,
      schedule: schedule,
      prompt: prompt,
      notifyDiscord: notifyDiscord,
    );
    final idx = _automations.indexWhere((a) => a.id == id);
    if (idx >= 0) {
      final next = List<Automation>.of(_automations);
      next[idx] = updated;
      _automations = next;
    } else {
      _automations = [..._automations, updated];
    }
    _notify();
    return updated;
  }

  Future<void> deleteAutomation(String id) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    await client.deleteAutomation(id);
    _automations = _automations.where((a) => a.id != id).toList();
    _notify();
  }

  Future<AutomationRun> runAutomation(String id) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final run = await client.runAutomation(id);
    unawaited(refreshAutomations());
    return run;
  }

  Future<List<AutomationRun>> listAutomationRuns(String id) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    return client.listAutomationRuns(id);
  }

  Future<NodePingResult> pingNode(String nodeId) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }

    _pingingNodeIds.add(nodeId);
    _notify();

    try {
      final result = await client.pingNode(nodeId);
      _nodePings[nodeId] = result;
      return result;
    } finally {
      _pingingNodeIds.remove(nodeId);
      _notify();
    }
  }

  Future<WolResult> wakeNode(String nodeId) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }

    _wakingNodeIds.add(nodeId);
    _notify();

    try {
      return await client.wakeNode(nodeId);
    } finally {
      _wakingNodeIds.remove(nodeId);
      _notify();
    }
  }

  Future<void> decidePermission(String id, String decision) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    _decidingPermissionIds.add(id);
    _notify();
    try {
      await client.decidePermission(id, decision);
      _pendingPermissions = _pendingPermissions
          .where((p) => p.id != id)
          .toList();
    } finally {
      _decidingPermissionIds.remove(id);
      _notify();
    }
  }

  Future<void> refreshChatData() async {
    final client = _api;
    if (client == null || !isConfigured) return;

    await Future.wait<void>([
      _safeLoad(() async {
        _projects = await client.listProjects();
      }),
      _safeLoad(() async {
        _profiles = await client.listProfiles();
      }),
      _safeLoad(() async {
        _sessions = await client.listSessions();
      }),
      _safeLoad(() async {
        _pendingPermissions = await client.listPendingPermissions();
      }),
    ]);
    _notify();
  }

  Future<Session> createSession({
    required String aiProfileId,
    String? projectId,
    String? worktreeId,
    String? title,
  }) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final created = await client.createSession(
      aiProfileId: aiProfileId,
      projectId: projectId,
      worktreeId: worktreeId,
    );
    final trimmedTitle = title?.trim();
    if (trimmedTitle != null && trimmedTitle.isNotEmpty) {
      _sessionLocalTitles[created.id] = trimmedTitle;
    }
    final exists = _sessions.any((s) => s.id == created.id);
    _sessions = exists
        ? _sessions.map((s) => s.id == created.id ? created : s).toList()
        : [created, ..._sessions];
    _notify();
    return created;
  }

  Future<Session> openOrCreateServerChat(Node node) => _openOrCreateMainChat(
    key: 'node:${node.id}',
    find: () => serverMainSessionForNode(node.id),
    profile: () => primaryProfileForNode(node),
    create: (profile) => _createServerSession(node.id, profile.id),
  );

  Future<Session> openOrCreateProjectChat(Project project) =>
      _openOrCreateMainChat(
        key: 'project:${project.id}',
        projectId: project.id,
        find: () => projectMainSessionForProject(project.id),
        profile: () => defaultProfileForProject(project),
        create: (profile) =>
            createSession(aiProfileId: profile.id, projectId: project.id),
      );

  /// Starts an empty chat that replaces [current] as the latest main chat of
  /// its server or project.
  Future<Session> startFreshSessionFor(Session current) =>
      _isSet(current.projectId)
      ? createSession(
          aiProfileId: current.aiProfileId,
          projectId: current.projectId,
        )
      : _createServerSession(current.nodeId, current.aiProfileId);

  Future<Session> _openOrCreateMainChat({
    required String key,
    String? projectId,
    required Session? Function() find,
    required AiProfile? Function() profile,
    required Future<Session> Function(AiProfile profile) create,
  }) async {
    final existing = find();
    if (existing != null) return existing;
    // Repeated taps share one request instead of creating duplicate chats.
    return _openingMainChats[key] ??= () async {
      try {
        // The chat may have been started on another device since the last load.
        await _mergeSessions(projectId: projectId);
        final found = find();
        if (found != null) return found;
        final ai = profile();
        if (ai == null) throw const ApiException('사용할 수 있는 AI가 없습니다.');
        return await create(ai);
      } finally {
        _openingMainChats.remove(key);
      }
    }();
  }

  Future<void> _mergeSessions({String? projectId}) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final fetched = await client.listSessions(projectId: projectId);
    final ids = {for (final s in fetched) s.id};
    _sessions = [...fetched, ..._sessions.where((s) => !ids.contains(s.id))];
  }

  /// The hub picks a server chat's node from the AI profile, so an AI that
  /// belongs elsewhere would silently open a chat on the wrong server.
  Future<Session> _createServerSession(
    String nodeId,
    String aiProfileId,
  ) async {
    final created = await createSession(aiProfileId: aiProfileId);
    if (created.nodeId == nodeId) return created;
    await deleteSession(created.id);
    throw const ApiException('이 서버에 연결된 AI가 없어 채팅을 시작할 수 없습니다.');
  }

  Future<void> loadMessages(String sessionId) async {
    final client = _api;
    if (client == null) return;

    _loadingMessageSessionIds.add(sessionId);
    _sessionErrors.remove(sessionId);
    _notify();

    try {
      final loaded = await client.listMessages(sessionId);
      final streamingId = _streamingMessageIdBySession[sessionId];
      if (streamingId != null) {
        final existing = _messagesBySession[sessionId] ?? const [];
        ChatMessage? streaming;
        for (final msg in existing) {
          if (msg.id == streamingId) {
            streaming = msg;
            break;
          }
        }
        if (streaming != null && !loaded.any((m) => m.id == streamingId)) {
          _messagesBySession[sessionId] = [...loaded, streaming];
        } else {
          _messagesBySession[sessionId] = loaded;
        }
      } else {
        _messagesBySession[sessionId] = loaded;
      }
    } catch (e) {
      _sessionErrors[sessionId] = e is ApiException ? e.message : e.toString();
    } finally {
      _loadingMessageSessionIds.remove(sessionId);
      _notify();
    }
  }

  void _setSessionBusy(
    String sessionId,
    bool busy, {
    String? busySince,
    String? updatedAt,
  }) {
    final idx = _sessions.indexWhere((s) => s.id == sessionId);
    if (idx < 0) return;
    final next = List<Session>.of(_sessions);
    next[idx] = next[idx].copyWith(
      busy: busy,
      busySince: busy ? (busySince ?? next[idx].busySince) : null,
      updatedAt: updatedAt ?? next[idx].updatedAt,
    );
    _sessions = next;
  }

  void _upsertMessage(String sessionId, ChatMessage message) {
    final current = List<ChatMessage>.of(
      _messagesBySession[sessionId] ?? const [],
    );
    final byId = current.indexWhere((m) => m.id == message.id);
    if (byId >= 0) {
      current[byId] = message;
      _messagesBySession[sessionId] = current;
      return;
    }

    // Replace optimistic local user message with the confirmed server message.
    if (message.role == 'user') {
      final localIdx = current.indexWhere(
        (m) => m.id.startsWith('local-user-') && m.content == message.content,
      );
      if (localIdx >= 0) {
        current[localIdx] = message;
        _messagesBySession[sessionId] = current;
        return;
      }
    }

    // Replace in-flight streaming placeholder when message.done arrives.
    if (message.role == 'assistant') {
      final streamingId = _streamingMessageIdBySession[sessionId];
      if (streamingId != null) {
        final streamIdx = current.indexWhere((m) => m.id == streamingId);
        if (streamIdx >= 0) {
          current[streamIdx] = message;
          _messagesBySession[sessionId] = current;
          return;
        }
      }
    }

    current.add(message);
    _messagesBySession[sessionId] = current;
  }

  Future<Attachment> uploadAttachment({
    required String name,
    required String mimeType,
    required Uint8List bytes,
  }) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    return client.uploadAttachment(
      name: name,
      mimeType: mimeType,
      bytes: bytes,
    );
  }

  Future<void> sendMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  }) async {
    final trimmed = content.trim();
    if (trimmed.isEmpty && attachments.isEmpty) return;
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }

    final nowIso = DateTime.now().toUtc().toIso8601String();
    final tempId = 'local-user-${DateTime.now().microsecondsSinceEpoch}';
    final optimistic = ChatMessage(
      id: tempId,
      sessionId: sessionId,
      role: 'user',
      content: trimmed,
      attachments: List.unmodifiable(attachments),
      createdAt: nowIso,
    );

    final current = List<ChatMessage>.of(
      _messagesBySession[sessionId] ?? const [],
    )..add(optimistic);
    _messagesBySession[sessionId] = current;
    _sendingSessionIds.add(sessionId);
    _sessionErrors.remove(sessionId);
    _setSessionBusy(sessionId, true, busySince: nowIso, updatedAt: nowIso);
    _notify();

    try {
      final reply = await client.postMessage(
        sessionId,
        trimmed,
        attachments: attachments,
      );
      _streamingMessageIdBySession.remove(sessionId);
      if (reply.id.isNotEmpty) {
        _upsertMessage(sessionId, reply);
      }
      _setSessionBusy(
        sessionId,
        false,
        updatedAt: reply.createdAt ?? DateTime.now().toUtc().toIso8601String(),
      );
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      _sessionErrors[sessionId] = msg;
      _streamingMessageIdBySession.remove(sessionId);
      final msgs = _messagesBySession[sessionId];
      if (msgs != null) {
        _messagesBySession[sessionId] = msgs
            .where((m) => m.id != tempId)
            .toList();
      }
      _setSessionBusy(sessionId, false);
      rethrow;
    } finally {
      _sendingSessionIds.remove(sessionId);
      _notify();
    }
  }

  Future<Session> switchSessionModel(
    String sessionId, {
    String? aiProfileId,
    String? model,
    String? effort,
  }) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final updated = await client.switchSessionModel(
      sessionId,
      aiProfileId: aiProfileId,
      model: model,
      effort: effort,
    );
    final idx = _sessions.indexWhere((s) => s.id == sessionId);
    if (idx >= 0) {
      final next = List<Session>.of(_sessions);
      next[idx] = updated;
      _sessions = next;
    } else {
      _sessions = [updated, ..._sessions];
    }
    _notify();
    return updated;
  }

  Future<CompactResult> compactSession(String sessionId) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    final result = await client.compactSession(sessionId);
    if (result.compacted) {
      await loadMessages(sessionId);
    }
    return result;
  }

  Future<void> deleteSession(String sessionId) async {
    if (isSessionRunning(sessionId)) {
      throw const ApiException('실행 중인 대화는 삭제할 수 없습니다.');
    }
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    await client.deleteSession(sessionId);
    _sessions = _sessions.where((s) => s.id != sessionId).toList();
    _messagesBySession.remove(sessionId);
    _streamingMessageIdBySession.remove(sessionId);
    _loadingMessageSessionIds.remove(sessionId);
    _sendingSessionIds.remove(sessionId);
    _cancelingSessionIds.remove(sessionId);
    _sessionErrors.remove(sessionId);
    _sessionLocalTitles.remove(sessionId);
    _pendingPermissions = _pendingPermissions
        .where((p) => p.sessionId != sessionId)
        .toList();
    if (_activeSessionId == sessionId) {
      _activeSessionId = null;
    }
    _notify();
  }

  Future<void> cancelSession(String sessionId) async {
    final client = _api;
    if (client == null) return;
    _cancelingSessionIds.add(sessionId);
    _notify();
    try {
      await client.cancelSession(sessionId);
      _streamingMessageIdBySession.remove(sessionId);
      _setSessionBusy(sessionId, false);
    } finally {
      _cancelingSessionIds.remove(sessionId);
      _notify();
    }
  }

  Future<void> refreshGoogleAccount() async {
    final client = _api;
    if (client == null || !isConfigured) return;
    try {
      _googleAccount = await client.getGoogleAccount();
      _notify();
    } catch (e) {
      _error = e is ApiException ? e.message : e.toString();
      _notify();
      rethrow;
    }
  }

  Future<GoogleReply> googleAction(Map<String, dynamic> body) async {
    final client = _api;
    if (client == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    return client.googleAction(body);
  }

  Future<ConnectionTestResult> testConnection(
    ServerConnection candidate,
  ) async {
    final normalized = candidate.copyWith(
      url: normalizeBaseUrl(candidate.url),
      token: candidate.token.trim(),
    );
    if (!normalized.isConfigured) {
      return const ConnectionTestResult(
        ok: false,
        message: '서버 주소와 서버 접속 토큰을 모두 입력해 주세요.',
      );
    }

    final testApi = _apiFactory(normalized);
    try {
      final health = await testApi.health();
      final node = await testApi.getOwnNode();
      return ConnectionTestResult(
        ok: true,
        version: health.version,
        message: '${node.name} 연결 성공 (v${health.version})',
      );
    } on ApiException catch (e) {
      return ConnectionTestResult(ok: false, message: e.message);
    } catch (_) {
      return const ConnectionTestResult(ok: false, message: '서버에 연결할 수 없습니다.');
    } finally {
      testApi.close();
    }
  }

  Future<void> saveConnection(ServerConnection candidate) async {
    final normalized = candidate.copyWith(
      url: normalizeBaseUrl(candidate.url),
      token: candidate.token.trim(),
    );
    final previous = _connection;
    final sameToken = previous != null && previous.token == normalized.token;
    if (!sameToken) {
      music.stop();
      await _unregister();
    }
    final next = _withActive(
      sameToken
          ? normalized.copyWith(
              servers: previous.servers,
              removedUrls: previous.removedUrls,
            )
          : normalized,
    );
    _failedAt.clear();
    _nodePings.clear();
    _messagesBySession.clear();
    _streamingMessageIdBySession.clear();
    _loadingMessageSessionIds.clear();
    _sendingSessionIds.clear();
    _cancelingSessionIds.clear();
    _sessionErrors.clear();
    _sessionLocalTitles.clear();
    _decidingPermissionIds.clear();
    _automations = const [];
    _automationsError = null;
    _activeSessionId = null;
    _resetNotificationState();
    _error = null;
    _quotasError = null;
    _activate(next);
    await _storage.saveConnection(next);
    await refreshAll();
  }

  void _resetNotificationState() {
    _recentNotifications.clear();
    _notifiedPermissionIds.clear();
    _notifiedReplyIds.clear();
    _replyNotifiedForRunningTurn.clear();
    _notifiedWorkerKeys.clear();
    _knownWorkerStatuses.clear();
    _knownOnlineNodeIds.clear();
    _notifiedOfflineNodeIds.clear();
    _notifiedLowQuotaKeys.clear();
    _mailBaselineSeeded = false;
    _knownUnreadMailIds.clear();
    _notifiedCalendarEventIds.clear();
  }

  Future<void> clearConnection() async {
    music.stop();
    await _unregister();
    _probing = null;
    pushStatus = "로컬 알림 사용 중";
    _wsEventSub?.cancel();
    _wsLinkSub?.cancel();
    _wsClient?.dispose();
    _wsClient = null;
    computerStatuses.value = const {};
    _api?.close();
    _api = null;
    _connection = null;
    _loading = false;
    _refreshing = false;
    await _storage.clearConnection();
    _linkState = WsLinkState.offline;
    _hubVersion = null;
    _ownNode = null;
    _nodes = const [];
    _workers = const [];
    _projects = const [];
    _profiles = const [];
    _sessions = const [];
    _pendingPermissions = const [];
    _quotas = null;
    _quotasLoading = false;
    _googleAccount = null;
    _failedAt.clear();
    _nodePings.clear();
    _messagesBySession.clear();
    _streamingMessageIdBySession.clear();
    _loadingMessageSessionIds.clear();
    _sendingSessionIds.clear();
    _cancelingSessionIds.clear();
    _sessionErrors.clear();
    _sessionLocalTitles.clear();
    _decidingPermissionIds.clear();
    _automations = const [];
    _automationsError = null;
    _activeSessionId = null;
    _resetNotificationState();
    _error = null;
    _quotasError = null;
    _notify();
  }

  Future<void> updateNotificationPrefs(NotificationPrefs prefs) async {
    _notificationPrefs = prefs;
    _notify();
    await _storage.saveNotificationPrefs(prefs);
    await _syncPush();
  }

  void handleWsEvent(WsEvent event) {
    switch (event.type) {
      case 'computer.status':
        final status = event.asComputerStatus!;
        if (status.nodeId.isEmpty) return;
        final next = Map.of(computerStatuses.value);
        if (status.state == 'running' ||
            status.state == 'confirming' ||
            (status.state == 'idle' && (status.statusText?.isNotEmpty ?? false))) {
          next[status.nodeId] = status;
        } else if (status.state == 'idle' || status.state == 'aborted') {
          next.remove(status.nodeId);
        } else {
          return;
        }
        computerStatuses.value = Map.unmodifiable(next);
        return;
      case 'node.status':
        final updated = event.asNode;
        if (updated == null) return;
        _trackNodeTransition(updated);
        final idx = _nodes.indexWhere((n) => n.id == updated.id);
        if (idx >= 0) {
          final next = List<Node>.of(_nodes);
          next[idx] = updated;
          _nodes = next;
        } else {
          _nodes = [..._nodes, updated];
        }
        _notify();
      case 'node.deleted':
        final id = event.deletedNodeId;
        if (id == null) return;
        _nodes = _nodes.where((n) => n.id != id).toList();
        _nodePings.remove(id);
        _knownOnlineNodeIds.remove(id);
        _notifiedOfflineNodeIds.remove(id);
        _notify();
      case 'worker.updated':
        final worker = event.asWorker;
        if (worker == null) return;
        _upsertWorker(worker);
        _notify();
      case 'permission.requested':
        final req = event.asPermissionRequest;
        if (req == null) return;
        if (_pendingPermissions.any((p) => p.id == req.id)) return;
        _pendingPermissions = [req, ..._pendingPermissions];
        if (_notifiedPermissionIds.add(req.id)) {
          _emitNotification(
            AppNotification(
              id: 'perm:${req.id}',
              kind: KameNotificationKind.toolApproval,
              title: '도구 실행 승인 요청',
              body: '${req.toolName}: ${req.prompt}',
              targetTab: 1,
              sessionId: req.sessionId,
            ),
          );
        }
        _notify();
      case 'permission.decided':
        final id = event.decidedPermissionId;
        if (id == null) return;
        _pendingPermissions = _pendingPermissions
            .where((p) => p.id != id)
            .toList();
        _notify();
      case 'message.delta':
        final sessionId = event.sessionId;
        final text = event.messageDeltaText;
        if (sessionId == null || text == null || text.isEmpty) return;
        final msgId = event.messageId ?? 'stream-$sessionId';
        final current = List<ChatMessage>.of(
          _messagesBySession[sessionId] ?? const [],
        );
        final idx = current.indexWhere((m) => m.id == msgId);
        if (idx >= 0) {
          final existing = current[idx];
          current[idx] = existing.copyWith(content: existing.content + text);
        } else {
          current.add(
            ChatMessage(
              id: msgId,
              sessionId: sessionId,
              role: 'assistant',
              content: text,
              createdAt: DateTime.now().toUtc().toIso8601String(),
            ),
          );
        }
        _messagesBySession[sessionId] = current;
        _streamingMessageIdBySession[sessionId] = msgId;
        _replyNotifiedForRunningTurn.remove(sessionId);
        _setSessionBusy(sessionId, true);
        _notify();
      case 'message.done':
        final msg = event.asDoneMessage;
        if (msg == null || msg.sessionId.isEmpty) return;
        _upsertMessage(msg.sessionId, msg);
        if (msg.role == 'assistant') {
          _streamingMessageIdBySession.remove(msg.sessionId);
          if (_activeSessionId != msg.sessionId &&
              msg.id.isNotEmpty &&
              _answersUser(msg.sessionId, msg.content) &&
              _notifiedReplyIds.add(msg.id)) {
            _replyNotifiedForRunningTurn.add(msg.sessionId);
            final snippet = msg.content.trim().replaceAll('\n', ' ');
            final preview = snippet.length > 80
                ? '${snippet.substring(0, 80)}…'
                : snippet;
            final session = sessionById(msg.sessionId);
            final title = session != null
                ? sessionDisplayTitle(session)
                : 'AI 답변 완료';
            _emitNotification(
              AppNotification(
                id: 'reply:${msg.id}',
                kind: KameNotificationKind.replyDone,
                title: '답변 완료 · $title',
                body: preview.isNotEmpty ? preview : '답변이 도착했습니다.',
                targetTab: 1,
                sessionId: msg.sessionId,
              ),
            );
          }
        }
        _setSessionBusy(
          msg.sessionId,
          msg.role == 'user' && isSessionRunning(msg.sessionId),
          updatedAt: msg.createdAt,
        );
        _notify();
      case 'message.failed':
        final sessionId = event.sessionId;
        if (sessionId == null) return;
        final error = event.failedMessageError;
        if (error != null && error.isNotEmpty) {
          _sessionErrors[sessionId] = error;
        }
        final msgId = event.messageId;
        if (msgId != null) {
          final current = _messagesBySession[sessionId];
          if (current != null) {
            _messagesBySession[sessionId] = current
                .where((m) => !(m.id == msgId && m.content.trim().isEmpty))
                .toList();
          }
        }
        _streamingMessageIdBySession.remove(sessionId);
        _replyNotifiedForRunningTurn.remove(sessionId);
        _setSessionBusy(sessionId, false);
        _notify();
      case 'turn.state':
        final sessionId = event.sessionId;
        final status = event.turnStatus;
        if (sessionId == null || status == null) return;
        final wasRunning = isSessionRunning(sessionId);
        final running = status == 'running';
        if (running) {
          _replyNotifiedForRunningTurn.remove(sessionId);
        }
        _setSessionBusy(
          sessionId,
          running,
          busySince: running ? event.turnStartedAt : null,
        );
        if (status == 'error') {
          final err = event.turnError;
          if (err != null && err.isNotEmpty) {
            _sessionErrors[sessionId] = err;
          }
          _streamingMessageIdBySession.remove(sessionId);
          _replyNotifiedForRunningTurn.remove(sessionId);
        } else if (status == 'done') {
          _streamingMessageIdBySession.remove(sessionId);
          final alreadyNotified = _replyNotifiedForRunningTurn.remove(
            sessionId,
          );
          if (wasRunning &&
              !alreadyNotified &&
              _activeSessionId != sessionId &&
              _answersUser(sessionId)) {
            final turnKey =
                'turn:$sessionId:${event.turnStartedAt ?? _clock().toIso8601String()}';
            if (_notifiedReplyIds.add(turnKey)) {
              final session = sessionById(sessionId);
              final title = session != null
                  ? sessionDisplayTitle(session)
                  : 'AI 답변 완료';
              _emitNotification(
                AppNotification(
                  id: turnKey,
                  kind: KameNotificationKind.replyDone,
                  title: '답변 완료 · $title',
                  body: '응답이 완료되었습니다.',
                  targetTab: 1,
                  sessionId: sessionId,
                ),
              );
            }
          }
        }
        _notify();
      case 'automations.updated':
        unawaited(refreshAutomations());
      case 'projects.updated':
      case 'profiles.updated':
        unawaited(refreshChatData());
      case 'main_host.changed':
        unawaited(refreshAll());
      default:
        break;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    computerStatuses.dispose();
    _push.dispose();
    _liveCall.removeListener(_notify);
    _liveCall.dispose();
    music.dispose();
    _wsEventSub?.cancel();
    _wsLinkSub?.cancel();
    _wsClient?.dispose();
    if (_ownsNotificationService) {
      _notificationService.dispose();
    }
    _api?.close();
    super.dispose();
  }
}
