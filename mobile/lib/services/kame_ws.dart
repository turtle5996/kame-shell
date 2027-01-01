import 'dart:async';
import 'dart:convert';

import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/models.dart';
import 'kame_api.dart';

enum WsLinkState { connecting, online, offline }

typedef WsChannelConnector = WebSocketChannel Function(Uri uri);

/// Builds the `/ws/client?token=...` WebSocket URI from an HTTP(S) base URL.
Uri buildClientWsUri(String baseUrl, String token) {
  final normalized = normalizeBaseUrl(baseUrl);
  final parsed = Uri.parse(normalized);
  final scheme = parsed.scheme == 'https' ? 'wss' : 'ws';
  final path = parsed.path.endsWith('/')
      ? '${parsed.path}ws/client'
      : '${parsed.path}/ws/client';
  return parsed.replace(
    scheme: scheme,
    path: path,
    queryParameters: {'token': token},
  );
}

/// Builds the `/ws/voice/live?token=...&speech=1` WebSocket URI from an HTTP(S) base URL.
Uri buildLiveVoiceWsUri(
  String baseUrl,
  String token, {
  String? nodeId,
  String? projectId,
  String? callId,
}) {
  final normalized = normalizeBaseUrl(baseUrl);
  final parsed = Uri.parse(normalized);
  final scheme = parsed.scheme == 'https' ? 'wss' : 'ws';
  final path = parsed.path.endsWith('/')
      ? '${parsed.path}ws/voice/live'
      : '${parsed.path}/ws/voice/live';
  final query = <String, String>{
    'token': token,
    'speech': '1',
    if (nodeId != null && nodeId.trim().isNotEmpty) 'node_id': nodeId.trim(),
    if (projectId != null && projectId.trim().isNotEmpty)
      'project_id': projectId.trim(),
    if (callId != null && callId.trim().isNotEmpty) 'call_id': callId.trim(),
  };
  return parsed.replace(scheme: scheme, path: path, queryParameters: query);
}

/// WebSocket client for `/ws/client?token=...` with exponential backoff reconnect.
class KameWsClient {
  KameWsClient({
    required this.baseUrl,
    required this.token,
    WsChannelConnector? connector,
    this.initialRetryDelay = const Duration(milliseconds: 500),
    this.maxRetryDelay = const Duration(seconds: 10),
    this.pingInterval = const Duration(seconds: 20),
  }) : _connector = connector ?? WebSocketChannel.connect;

  final String baseUrl;
  final String token;
  final WsChannelConnector _connector;
  final Duration initialRetryDelay;
  final Duration maxRetryDelay;
  final Duration pingInterval;

  final StreamController<WsEvent> _eventsController =
      StreamController<WsEvent>.broadcast();
  final StreamController<WsLinkState> _linkController =
      StreamController<WsLinkState>.broadcast();

  WebSocketChannel? _channel;
  StreamSubscription<dynamic>? _subscription;
  Timer? _retryTimer;
  Timer? _pingTimer;
  bool _waitingForPong = false;
  Duration? _retryDelay;
  WsLinkState _linkState = WsLinkState.offline;
  bool _disposed = false;
  bool _active = false;
  int _attempt = 0;

  Stream<WsEvent> get events => _eventsController.stream;
  Stream<WsLinkState> get linkStates => _linkController.stream;
  WsLinkState get linkState => _linkState;

  void connect() {
    if (_disposed) return;
    _active = true;
    _retryDelay = initialRetryDelay;
    _open();
  }

  void _closeChannel() {
    final channel = _channel;
    _channel = null;
    if (channel != null) {
      unawaited(channel.sink.close().catchError((Object _) {}));
    }
  }

  void disconnect() {
    _active = false;
    _attempt++;
    _retryTimer?.cancel();
    _retryTimer = null;
    _pingTimer?.cancel();
    _pingTimer = null;
    _subscription?.cancel();
    _subscription = null;
    _closeChannel();
    _setLinkState(WsLinkState.offline);
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    disconnect();
    _eventsController.close();
    _linkController.close();
  }

  void _setLinkState(WsLinkState state) {
    if (_linkState == state || _linkController.isClosed) return;
    _linkState = state;
    _linkController.add(state);
  }

  void _open() {
    if (_disposed || !_active) return;
    final normalized = normalizeBaseUrl(baseUrl);
    if (normalized.isEmpty || token.isEmpty) {
      _setLinkState(WsLinkState.offline);
      return;
    }

    final attempt = ++_attempt;
    _retryTimer?.cancel();
    _pingTimer?.cancel();
    _subscription?.cancel();
    _closeChannel();

    _setLinkState(WsLinkState.connecting);

    WebSocketChannel channel;
    try {
      channel = _connector(buildClientWsUri(normalized, token));
    } catch (_) {
      _scheduleRetry(attempt);
      return;
    }
    _channel = channel;

    channel.ready
        .timeout(const Duration(seconds: 8))
        .then((_) {
          if (_disposed || !_active || attempt != _attempt) return;
          _retryDelay = initialRetryDelay;
          _setLinkState(WsLinkState.online);
          _startPing(attempt, channel);
        })
        .catchError((_) {
          if (_disposed || !_active || attempt != _attempt) return;
          _scheduleRetry(attempt);
        });

    _subscription = channel.stream.listen(
      (frame) {
        if (_disposed || !_active || attempt != _attempt) return;
        _setLinkState(WsLinkState.online);
        if (frame is! String) return;
        _waitingForPong = false;
        if (frame == 'pong') return;
        try {
          final decoded = jsonDecode(frame);
          if (decoded is Map<String, dynamic>) {
            _eventsController.add(WsEvent.fromJson(decoded));
          } else if (decoded is Map) {
            _eventsController.add(
              WsEvent.fromJson(Map<String, dynamic>.from(decoded)),
            );
          }
        } catch (_) {
          // Ignore malformed event frames to keep stream alive.
        }
      },
      onError: (_) {
        if (_disposed || !_active || attempt != _attempt) return;
        _scheduleRetry(attempt);
      },
      onDone: () {
        if (_disposed || !_active || attempt != _attempt) return;
        _scheduleRetry(attempt);
      },
      cancelOnError: true,
    );
  }

  void _startPing(int attempt, WebSocketChannel channel) {
    _pingTimer?.cancel();
    _waitingForPong = false;
    _pingTimer = Timer.periodic(pingInterval, (_) {
      if (_disposed || !_active || attempt != _attempt) return;
      try {
        if (_waitingForPong) return _scheduleRetry(attempt);
        _waitingForPong = true;
        channel.sink.add('ping');
      } catch (_) {
        _scheduleRetry(attempt);
      }
    });
  }

  void _scheduleRetry(int attempt) {
    if (_disposed || !_active || attempt != _attempt) return;
    _attempt++;
    _pingTimer?.cancel();
    _subscription?.cancel();
    _subscription = null;
    _closeChannel();

    final delay = _retryDelay ?? initialRetryDelay;
    _setLinkState(WsLinkState.offline);

    final nextMs = (delay.inMilliseconds * 2).clamp(
      initialRetryDelay.inMilliseconds,
      maxRetryDelay.inMilliseconds,
    );
    _retryDelay = Duration(milliseconds: nextMs);

    _retryTimer?.cancel();
    _retryTimer = Timer(delay, _open);
  }
}
