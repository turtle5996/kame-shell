import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter/foundation.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/models.dart';
import '../services/kame_api.dart';
import '../services/kame_ws.dart';
import '../services/live_audio_bridge.dart';
import 'music_controller.dart';

enum LiveCallStatus { idle, connecting, live, error }

class LiveCallLogEntry {
  const LiveCallLogEntry({
    required this.kind,
    required this.role,
    this.toolName,
    required this.text,
    required this.createdAt,
  });

  /// `'transcript'` or `'tool'`.
  final String kind;

  /// `'user'`/`'assistant'` for transcripts, `'call'`/`'result'` for tools.
  final String role;
  final String? toolName;
  final String text;
  final DateTime createdAt;

  bool get isTool => kind == 'tool';
  bool get isUser => kind == 'transcript' && role == 'user';
  bool get isAssistant => kind == 'transcript' && role == 'assistant';
}

const Map<String, String> _toolLabels = {
  'kame_ask_node': '⚡ 서버에 요청 중…',
  'kame_spawn_worker': '⚡ 워커 시작 중…',
  'kame_end_call': '⚡ 통화 종료 중…',
  'kame_live_stream': '⚡ 화면 공유 전환 중…',
  'kame_direct_computer_use': '⚡ 음성 조작 전환 중…',
  'kame_voice_note': '⚡ 음성 메모 처리 중…',
  'kame_live_file': '⚡ 라이브 파일 처리 중…',
  'web_search': '⚡ 웹 검색 중…',
  'search_web': '⚡ 웹 검색 중…',
  'google_search': '⚡ 웹 검색 중…',
};

/// Human-friendly Korean chip label for a running tool name.
String liveToolChipLabel(String toolName) =>
    _toolLabels[toolName] ?? '⚡ $toolName 실행 중…';

String formatLiveBackend(String? backend) => switch (backend) {
  'gemini_live' => 'Gemini Live',
  'openai_realtime' => 'OpenAI Realtime',
  final value when value != null && value.isNotEmpty => value,
  _ => '라이브 음성',
};

String formatCallDuration(Duration duration) {
  final totalSeconds = duration.inSeconds.clamp(0, 359999);
  final hours = totalSeconds ~/ 3600;
  final minutes = (totalSeconds % 3600) ~/ 60;
  final seconds = totalSeconds % 60;
  final mm = minutes.toString().padLeft(2, '0');
  final ss = seconds.toString().padLeft(2, '0');
  if (hours > 0) {
    return '${hours.toString().padLeft(2, '0')}:$mm:$ss';
  }
  return '$mm:$ss';
}

class LiveCallController extends ChangeNotifier {
  LiveCallController({
    required this._connectionProvider,
    required this._apiProvider,
    LiveAudioBridge? audioBridge,
    this.music,
    WsChannelConnector? wsConnector,
    DateTime Function()? clock,
    this.reconnectDelays = const [
      Duration(milliseconds: 500),
      Duration(seconds: 1),
      Duration(seconds: 2),
      Duration(seconds: 4),
      Duration(seconds: 5),
    ],
    this.connectTimeout = const Duration(seconds: 8),
  }) : _audioBridge = audioBridge ?? MethodChannelLiveAudioBridge(),
       _ownsAudioBridge = audioBridge == null,
       _wsConnector = wsConnector ?? WebSocketChannel.connect,
       _clock = clock ?? DateTime.now;

  static const int inputSampleRate = 16000;
  static const int defaultOutputSampleRate = 24000;
  static const int pcmChunkBytes = 3200; // 100ms of 16kHz 16-bit mono PCM
  static const double maxAudioGain = 2.0;

  /// The largest image that is sent into a call itself, not only mentioned.
  static const int maxCallImageBytes = 4 * 1024 * 1024;
  static const Set<String> _callImageMimes = {
    'image/png',
    'image/jpeg',
    'image/webp',
  };
  static const int _maxQueuedMicBytes = 128 * 1024;

  static const String _disconnected = '라이브 통화 연결이 끊어졌습니다.';

  /// Wait before each attempt to restore a dropped call.
  final List<Duration> reconnectDelays;
  final Duration connectTimeout;

  final ServerConnection? Function() _connectionProvider;
  final KameApi? Function() _apiProvider;
  final LiveAudioBridge _audioBridge;
  final bool _ownsAudioBridge;
  final WsChannelConnector _wsConnector;
  final DateTime Function() _clock;

  WebSocketChannel? _channel;
  final MusicController? music;
  ServerConnection? _callServer;
  StreamSubscription<dynamic>? _wsSub;
  StreamSubscription<LiveAudioMicEvent>? _micSub;
  Timer? _elapsedTimer;
  Timer? _aiDecayTimer;
  Timer? _aiSpeakingTimer;
  Timer? _reconnectTimer;
  Timer? _connectTimer;
  DateTime? _startedAt;
  final _SpeechAgc _speechAgc = _SpeechAgc(sampleRate: inputSampleRate);
  final _UserSpeechDetector _speechDetector = _UserSpeechDetector(
    sampleRate: inputSampleRate,
  );
  double _micVolume = 1.0;
  double _voiceVolume = 1.0;
  bool _aiSpeaking = false;
  bool _userSpeaking = false;
  void Function(double volume)? onMicVolumeChanged;
  void Function(double volume)? onVoiceVolumeChanged;

  final BytesBuilder _micBuffer = BytesBuilder(copy: false);
  final StreamController<void> _openCallUi = StreamController<void>.broadcast();
  int _callGen = 0;
  bool _ready = false;
  bool _everReady = false;
  bool _reconnecting = false;
  int _reconnectAttempt = 0;

  /// Counts the connections, so that a given up one is not listened to.
  int _connSeq = 0;
  String _callId = '';
  String? _nodeId;
  String? _projectId;
  bool _disposed = false;
  int _queuedMicBytes = 0;
  int _outputSampleRate = defaultOutputSampleRate;

  LiveCallStatus _status = LiveCallStatus.idle;
  String? _backend;
  String? _model;
  bool _muted = false;
  bool _micReceiving = false;
  bool _callNotificationShown = false;
  bool _speakerphone = true;
  int outputId = 0;
  bool get hasOutputSelector =>
      defaultTargetPlatform == TargetPlatform.android &&
      _audioBridge is AudioOutputRouter;
  Future<List<AudioOutput>> listOutputs() =>
      (_audioBridge as AudioOutputRouter).listOutputs();

  Future<bool> selectOutput(int id) async {
    if (!isActive ||
        !await (_audioBridge as AudioOutputRouter).selectOutput(id)) {
      return false;
    }
    outputId = id;
    _notify();
    return true;
  }

  Duration _elapsed = Duration.zero;
  double _micLevel = 0.0;
  double _aiLevel = 0.0;
  List<String> _runningTools = const [];
  List<LiveCallLogEntry> _entries = const [];
  String? _error;
  bool _noteRecording = false;
  String? _noteTarget;
  final Set<String> _unreadFileIds = {};

  /// Files that came from this device, which are no news to the user.
  final Set<String> _sentFileIds = {};
  LiveFileItem? _latestFile;

  List<LiveCallSummary> _calls = const [];
  bool _loadingHistory = false;
  String? _historyError;

  LiveCallStatus get status => _status;
  bool get isActive =>
      _status == LiveCallStatus.connecting || _status == LiveCallStatus.live;
  bool get isLive => _status == LiveCallStatus.live;

  /// The connection of a live call was lost and is being restored.
  bool get reconnecting => _reconnecting;
  String? get backend => _backend;
  String get backendLabel => formatLiveBackend(_backend);
  String? get model => _model;
  bool get muted => _muted;

  /// Whether any microphone audio has arrived in this call yet.
  bool get micReceiving => _micReceiving;

  /// The user asked for the call screen from the OS call notification.
  Stream<void> get openCallUiRequests => _openCallUi.stream;
  bool get speakerphone => _speakerphone;
  Duration get elapsed => _elapsed;
  double get micLevel => _muted ? 0.0 : _micLevel;
  double get aiLevel => _aiLevel;
  double get micVolume => _micVolume;
  double get voiceVolume => _voiceVolume;
  bool get hasVolumeControl => _audioBridge is AudioVolumeController;

  void loadAudioPrefs({double? micVolume, double? voiceVolume}) {
    var changed = false;
    if (micVolume != null && micVolume.isFinite) {
      _micVolume = micVolume.clamp(0.0, maxAudioGain);
      changed = true;
    }
    if (voiceVolume != null && voiceVolume.isFinite) {
      _voiceVolume = voiceVolume.clamp(0.0, maxAudioGain);
      changed = true;
    }
    if (changed) _notify();
  }

  void setMicVolume(double value) {
    if (!value.isFinite) return;
    final next = value.clamp(0.0, maxAudioGain);
    if ((next - _micVolume).abs() < 0.005) return;
    _micVolume = next;
    onMicVolumeChanged?.call(next);
    _notify();
  }

  Future<void> setVoiceVolume(double value) async {
    if (!value.isFinite) return;
    final next = value.clamp(0.0, maxAudioGain);
    if ((next - _voiceVolume).abs() < 0.005) return;
    _voiceVolume = next;
    onVoiceVolumeChanged?.call(next);
    _notify();
    if (_audioBridge case final AudioVolumeController ctrl) {
      try {
        await ctrl.setOutputVolume(next);
      } catch (_) {
        // Ignore volume errors when audio is not active.
      }
    }
  }

  void _updateDucking() {
    final targetMusic = music;
    if (targetMusic == null) return;
    final mode = targetMusic.duckingMode;
    final shouldDuck = switch (mode) {
      MusicDuckingMode.off => false,
      MusicDuckingMode.aiOnly => _aiSpeaking,
      MusicDuckingMode.smart => _aiSpeaking || _userSpeaking,
    };
    targetMusic.setDucked(shouldDuck);
  }
  List<String> get runningTools => _runningTools;
  List<LiveCallLogEntry> get entries => _entries;
  String? get error => _error;

  /// The API of the current server, if one is set up.
  KameApi? get api => _apiProvider();

  /// Whether the AI is taking dictation into a Markdown note.
  bool get noteRecording => _noteRecording;

  /// The project the note is meant for, if any.
  String? get noteTarget => _noteTarget;
  int get unreadFileCount => _unreadFileIds.length;
  LiveFileItem? get latestFile => _latestFile;

  void clearUnreadFiles() {
    if (_unreadFileIds.isEmpty) return;
    _unreadFileIds.clear();
    _notify();
  }

  List<LiveCallSummary> get calls => _calls;
  bool get loadingHistory => _loadingHistory;
  String? get historyError => _historyError;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  Future<void> startCall({String? nodeId, String? projectId}) async {
    if (_disposed || isActive) return;

    final conn = _connectionProvider();
    if (conn == null || !conn.isConfigured) {
      _status = LiveCallStatus.error;
      _error = '서버 연결이 설정되지 않았습니다.';
      _notify();
      return;
    }

    final gen = ++_callGen;
    _ready = false;
    _everReady = false;
    _reconnecting = false;
    _reconnectAttempt = 0;
    _callId = _newCallId();
    _nodeId = nodeId;
    _projectId = projectId;
    _queuedMicBytes = 0;
    _status = LiveCallStatus.connecting;
    _backend = null;
    _model = null;
    _muted = false;
    _micReceiving = false;
    _elapsed = Duration.zero;
    _micLevel = 0.0;
    _aiLevel = 0.0;
    _runningTools = const [];
    _entries = const [];
    _error = null;
    _noteRecording = false;
    _noteTarget = null;
    _outputSampleRate = defaultOutputSampleRate;
    _notify();

    // Ask for microphone permission before opening a billed WebSocket session.
    bool granted;
    try {
      granted = await _audioBridge.requestPermission();
    } catch (e) {
      if (gen != _callGen || _disposed) return;
      _fail(gen, '마이크 권한을 확인할 수 없습니다: $e');
      return;
    }
    if (gen != _callGen || _disposed) return;
    if (!granted) {
      _fail(gen, '마이크 권한이 필요합니다. 설정에서 권한을 허용해 주세요.');
      return;
    }

    // The connection may have been changed while the permission was asked for.
    _connect(gen);
  }

  static String _newCallId() {
    final random = Random.secure().nextInt(1 << 32).toRadixString(16);
    return '${DateTime.now().microsecondsSinceEpoch.toRadixString(16)}-$random';
  }

  void _connect(int gen) {
    final conn = _connectionProvider();
    if (conn == null || !conn.isConfigured) {
      _fail(gen, '서버 연결이 설정되지 않았습니다.');
      return;
    }

    final seq = ++_connSeq;
    bool stale() => gen != _callGen || seq != _connSeq || _disposed;
    void drop([String message = '라이브 통화에 연결하지 못했습니다.']) {
      if (!stale()) _handleDrop(gen, message);
    }

    final WebSocketChannel channel;
    try {
      channel = _wsConnector(
        buildLiveVoiceWsUri(
          conn.url,
          conn.token,
          nodeId: _nodeId,
          projectId: _projectId,
          callId: _callId,
        ),
      );
    } catch (e) {
      drop('라이브 통화에 연결하지 못했습니다: $e');
      return;
    }
    _channel = channel;
    _callServer = conn;
    _connectTimer?.cancel();
    _connectTimer = Timer(connectTimeout, drop);

    _wsSub = channel.stream.listen(
      (frame) {
        if (!stale()) _handleFrame(gen, frame);
      },
      onError: (Object _) => drop(),
      onDone: () => drop('라이브 통화에 연결하지 못했습니다. 서버 설정을 확인하세요.'),
      cancelOnError: true,
    );

    unawaited(
      channel.ready.then((_) {
        // The first `ready` may take longer; a reconnect has to get there.
        if (!stale() && !_everReady) _connectTimer?.cancel();
      }, onError: (Object _) => drop()),
    );
  }

  /// The connection is lost: resumes a call that had begun, else fails it.
  void _handleDrop(int gen, String message) {
    if (!_everReady || _reconnectAttempt >= reconnectDelays.length) {
      _fail(gen, _everReady ? _disconnected : message);
      return;
    }
    _connSeq++;
    _connectTimer?.cancel();
    // Without a code: this is not the user hanging up.
    _closeSocket();
    _ready = false;
    _reconnecting = true;
    _status = LiveCallStatus.connecting;
    _error = null;
    _queuedMicBytes = 0;
    _micBuffer.clear();
    _micLevel = 0.0;
    // Their results may never arrive.
    _runningTools = const [];
    _reconnectTimer = Timer(reconnectDelays[_reconnectAttempt++], () {
      if (gen == _callGen && !_disposed) _connect(gen);
    });
    _notify();
  }

  void _closeSocket([int? code, String? reason]) {
    _wsSub?.cancel();
    _wsSub = null;
    final channel = _channel;
    _channel = null;
    music?.detach();
    _callServer = null;
    if (channel != null) {
      unawaited(channel.sink.close(code, reason).catchError((Object _) {}));
    }
  }

  void _handleFrame(int gen, dynamic frame) {
    if (gen != _callGen || _disposed) return;
    if (frame is! String) return;

    Map<String, dynamic> msg;
    try {
      final decoded = jsonDecode(frame);
      if (decoded is Map<String, dynamic>) {
        msg = decoded;
      } else if (decoded is Map) {
        msg = Map<String, dynamic>.from(decoded);
      } else {
        return;
      }
    } catch (_) {
      return;
    }

    final type = msg['type'] as String? ?? '';
    switch (type) {
      case 'music':
        music?.receive(msg);
      case 'ready':
        if (_callServer != null) {
          music?.attach(
            _callServer!,
            (command) => _sendJson({'type': 'music', ...command}),
          );
        }
        final first = !_everReady;
        _ready = true;
        _everReady = true;
        _reconnecting = false;
        _reconnectAttempt = 0;
        _connectTimer?.cancel();
        _backend = msg['backend'] as String?;
        _model = msg['model'] as String?;
        final rate = msg['sample_rate'];
        if (rate is num && rate.toInt() > 0) {
          _outputSampleRate = rate.toInt();
        }
        _status = LiveCallStatus.live;
        _error = null;
        if (first) {
          _startElapsedTimer();
          unawaited(_startNativeAudio(gen));
        }
        _notify();

      case 'audio':
        final data = msg['data'] as String?;
        if (data == null || data.isEmpty) return;
        final rate = msg['sample_rate'];
        final sr = rate is num && rate.toInt() > 0
            ? rate.toInt()
            : _outputSampleRate;
        try {
          final bytes = base64Decode(data);
          _updateAiLevel(computePcm16Level(bytes));
          unawaited(_audioBridge.playPcm(bytes, sampleRate: sr));
        } catch (_) {
          // Ignore malformed audio chunks.
        }

      case 'speech':
        final data = msg['data'] as String?;
        if (data == null || data.isEmpty) return;
        final mimeType = msg['mime_type'] as String? ?? 'audio/mpeg';
        try {
          final bytes = base64Decode(data);
          _updateAiLevel(0.65);
          unawaited(_audioBridge.playAudioFile(bytes, mimeType: mimeType));
        } catch (_) {
          // Ignore malformed speech payloads.
        }

      case 'transcript':
        final role = msg['role'] as String? ?? 'assistant';
        final text = (msg['text'] as String? ?? '').trim();
        if (text.isEmpty) return;
        _entries = [
          ..._entries,
          LiveCallLogEntry(
            kind: 'transcript',
            role: role,
            text: text,
            createdAt: _clock(),
          ),
        ];
        _notify();

      case 'interrupted':
        _aiLevel = 0.0;
        _aiSpeaking = false;
        _aiDecayTimer?.cancel();
        _aiSpeakingTimer?.cancel();
        _updateDucking();
        unawaited(_audioBridge.clearPlayback());
        _notify();

      case 'tool_status':
        final name = msg['name'] as String? ?? '';
        final status = msg['status'] as String? ?? '';
        final summary = msg['summary'] as String?;
        if (name.isEmpty) return;
        final done = status == 'done';
        final nextTools = List<String>.of(_runningTools);
        if (!done) {
          nextTools.add(name);
        } else {
          final idx = nextTools.indexOf(name);
          if (idx >= 0) nextTools.removeAt(idx);
        }
        _runningTools = nextTools;
        _entries = [
          ..._entries,
          LiveCallLogEntry(
            kind: 'tool',
            role: done ? 'result' : 'call',
            toolName: name,
            text: done ? (summary ?? '완료') : '실행 중…',
            createdAt: _clock(),
          ),
        ];
        _notify();

      case 'screen_stream':
        final active = msg['active'] == true;
        if (active) {
          _sendJson({'type': 'screen_stream', 'active': false});
        }

      case 'direct_cu':
        // Mobile cannot run local desktop Direct Computer Use; exit spectator mode so voice CU tools stay available.
        if (msg['active'] == true) {
          _sendJson({'type': 'spectator_mode', 'active': false});
        }

      case 'note_recording':
        _noteRecording = msg['active'] == true;
        final target = msg['target'];
        _noteTarget = _noteRecording && target is String && target.isNotEmpty
            ? target
            : null;
        _notify();

      case 'file_added':
        final raw = msg['file'];
        if (raw is! Map) return;
        final file = LiveFileItem.fromJson(Map<String, dynamic>.from(raw));
        if (file.id.isEmpty) return;
        _latestFile = file;
        // A note is announced again whenever more is written to it.
        if (file.source != 'user' || !_sentFileIds.contains(file.id)) {
          _unreadFileIds.add(file.id);
        }
        _notify();

      case 'expression':
        // Mobile UI does not render a Live2D avatar.
        break;

      case 'ended':
        _finishCleanly();

      case 'error':
        final message = msg['message'] as String? ?? '라이브 통화 오류가 발생했습니다.';
        if (music?.waitingForLiveTrack == true) {
          music!.liveError(message);
        } else {
          _fail(gen, message);
        }

      default:
        break;
    }
  }

  Future<void> _startNativeAudio(int gen) async {
    try {
      // Before the start, so that no first frame or startup error is missed.
      _micSub?.cancel();
      _micSub = _audioBridge.micEvents.listen(
        (event) => _handleMicEvent(gen, event),
        onError: (Object error) {
          if (gen != _callGen || _disposed) return;
          _fail(gen, '마이크 스트림 오류: $error');
        },
      );
      music?.callAudioActive = true;
      await _audioBridge.start(
        inputSampleRate: inputSampleRate,
        outputSampleRate: _outputSampleRate,
        speakerphone: _speakerphone,
      );
      if (gen != _callGen || _disposed) {
        // Stopping would cut off a call started in the meantime.
        if (_disposed || !isActive) await _audioBridge.stop();
        return;
      }
      if (_muted) {
        await _audioBridge.setMuted(true);
      }
      if (_audioBridge case final AudioVolumeController ctrl) {
        try {
          await ctrl.setOutputVolume(_voiceVolume);
        } catch (_) {
          // Ignore volume errors on startup.
        }
      }
    } catch (e) {
      if (gen != _callGen || _disposed) return;
      _fail(gen, '오디오 장치를 시작하지 못했습니다: $e');
    }
  }

  void _handleMicEvent(int gen, LiveAudioMicEvent event) {
    // Errors and notification actions count while reconnecting, too.
    if (gen != _callGen || _disposed || !_everReady) return;
    if (event.isError) {
      _fail(gen, event.message ?? '마이크 오류가 발생했습니다.');
      return;
    }
    if (event.isControl) {
      _handleControl(event.controlAction);
      return;
    }
    if (!_ready) return;
    final pcm = event.pcm;
    if (pcm == null || pcm.isEmpty) return;

    if (!_micReceiving) {
      _micReceiving = true;
      _notify();
    }

    final effectivePcm = _muted
        ? Uint8List(pcm.length)
        : _processMicPcm(pcm);
    final nextLevel = _muted
        ? 0.0
        : computePcm16Level(effectivePcm).clamp(0.0, 1.0);
    if ((nextLevel - _micLevel).abs() > 0.015 ||
        (nextLevel == 0.0 && _micLevel != 0.0)) {
      _micLevel = nextLevel;
      _notify();
    }

    if (_muted) {
      if (_userSpeaking) {
        _userSpeaking = false;
        _updateDucking();
      }
    } else if (music != null && music!.duckingMode == MusicDuckingMode.smart) {
      final nowSecs = _clock().millisecondsSinceEpoch / 1000.0;
      final speaking = _speechDetector.update(
        effectivePcm,
        nextLevel,
        nowSecs,
        aiSpeaking: _aiSpeaking,
      );
      if (speaking != _userSpeaking) {
        _userSpeaking = speaking;
        _updateDucking();
      }
    } else if (_userSpeaking) {
      _userSpeaking = false;
      _updateDucking();
    }

    // Backpressure: drop excess mic audio if too much is buffered.
    if (_queuedMicBytes > _maxQueuedMicBytes) return;

    _micBuffer.add(effectivePcm);
    if (_micBuffer.length < pcmChunkBytes) return;

    final all = _micBuffer.takeBytes();
    var offset = 0;
    while (offset + pcmChunkBytes <= all.length) {
      final chunk = Uint8List.sublistView(all, offset, offset + pcmChunkBytes);
      offset += pcmChunkBytes;
      final payload = jsonEncode({
        'type': 'audio',
        'data': base64Encode(chunk),
      });
      _queuedMicBytes += payload.length;
      try {
        _channel?.sink.add(payload);
      } catch (_) {
        // Connection closing; handled by onDone/onError.
        break;
      } finally {
        _queuedMicBytes = (_queuedMicBytes - payload.length).clamp(0, 1 << 30);
      }
    }
    if (offset < all.length) {
      _micBuffer.add(Uint8List.sublistView(all, offset));
    }
  }

  void _handleControl(String? action) {
    switch (action) {
      case 'output_reset':
        outputId = 0;
        _notify();
      case 'toggle_mute':
        unawaited(toggleMute());
      case 'end_call':
        endCall();
      case 'open_call_ui':
        _openCallUi.add(null);
    }
  }

  /// Shows the way back to a running call while the app is in the background (iOS).
  Future<void> showCallNotification() async {
    if (_disposed || !isActive || _callNotificationShown) return;
    _callNotificationShown = true;
    try {
      await _audioBridge.showCallNotification(
        title: '라이브 통화 진행 중',
        body: '탭하여 통화 화면으로 돌아가기',
      );
    } catch (_) {
      // The call goes on without it.
    }
  }

  Future<void> cancelCallNotification() async {
    if (!_callNotificationShown) return;
    _callNotificationShown = false;
    try {
      await _audioBridge.cancelCallNotification();
    } catch (_) {
      // Nothing to take back.
    }
  }

  void _updateAiLevel(double level) {
    _aiLevel = level.clamp(0.0, 1.0);
    if (!_aiSpeaking) {
      _aiSpeaking = true;
      _updateDucking();
    }
    _aiSpeakingTimer?.cancel();
    _aiSpeakingTimer = Timer(const Duration(milliseconds: 600), () {
      if (_disposed) return;
      if (_aiSpeaking) {
        _aiSpeaking = false;
        _updateDucking();
      }
    });
    _aiDecayTimer?.cancel();
    _aiDecayTimer = Timer(const Duration(milliseconds: 220), () {
      if (_disposed) return;
      if (_aiLevel != 0.0) {
        _aiLevel = 0.0;
        _notify();
      }
    });
    _notify();
  }

  Uint8List _processMicPcm(Uint8List rawPcm) {
    final copy = Uint8List.fromList(rawPcm);
    _speechAgc.process(copy);
    if ((_micVolume - 1.0).abs() > 0.005) {
      final data = ByteData.sublistView(copy);
      final sampleCount = copy.length ~/ 2;
      for (var i = 0; i < sampleCount; i++) {
        final s = (data.getInt16(i * 2, Endian.little) * _micVolume).round();
        data.setInt16(i * 2, s.clamp(-32768, 32767), Endian.little);
      }
    }
    return copy;
  }

  void _startElapsedTimer() {
    _startedAt = _clock();
    _elapsed = Duration.zero;
    _elapsedTimer?.cancel();
    _elapsedTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_disposed || _status != LiveCallStatus.live || _startedAt == null) {
        return;
      }
      _elapsed = _clock().difference(_startedAt!);
      _notify();
    });
  }

  bool _sendJson(Map<String, dynamic> body) {
    final channel = _channel;
    if (channel == null) return false;
    try {
      channel.sink.add(jsonEncode(body));
      return true;
    } catch (_) {
      return false;
    }
  }

  void _teardownResources() {
    outputId = 0;
    unawaited(cancelCallNotification());
    _ready = false;
    _reconnecting = false;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _connectTimer?.cancel();
    _connectTimer = null;
    _queuedMicBytes = 0;
    _micBuffer.clear();
    _elapsedTimer?.cancel();
    _elapsedTimer = null;
    _aiDecayTimer?.cancel();
    _aiDecayTimer = null;
    _aiSpeakingTimer?.cancel();
    _aiSpeakingTimer = null;
    _aiSpeaking = false;
    _userSpeaking = false;
    _speechAgc.reset();
    _speechDetector.reset();
    _startedAt = null;
    _micSub?.cancel();
    _micSub = null;
    // The call is not coming back, so the server need not keep it.
    _closeSocket(1000, 'user_hangup');
    music?.callAudioActive = false;
    music?.setDucked(false);
    unawaited(_audioBridge.stop().catchError((Object _) {}));
    _runningTools = const [];
    _noteRecording = false;
    _noteTarget = null;
    _micLevel = 0.0;
    _aiLevel = 0.0;
  }

  void _finishCleanly() {
    _callGen++;
    _teardownResources();
    _status = LiveCallStatus.idle;
    _error = null;
    _notify();
  }

  void _fail(int gen, String message) {
    if (gen != _callGen || _disposed) return;
    _callGen++;
    _teardownResources();
    _status = LiveCallStatus.error;
    _error = message;
    _notify();
  }

  void endCall() {
    if (_disposed) return;
    _finishCleanly();
  }

  Future<void> toggleMute() async {
    if (_disposed) return;
    _muted = !_muted;
    if (_muted) {
      _micLevel = 0.0;
      _micBuffer.clear();
      if (_status == LiveCallStatus.live) {
        _sendJson({'type': 'end_turn'});
      }
    }
    _notify();
    try {
      await _audioBridge.setMuted(_muted);
    } catch (_) {
      // Ignore native mute error during shutdown.
    }
  }

  Future<void> toggleSpeakerphone() async {
    if (_disposed) return;
    _speakerphone = !_speakerphone;
    _notify();
    try {
      await _audioBridge.setSpeakerphone(_speakerphone);
    } catch (_) {
      // Ignore native route error.
    }
  }

  bool sendText(String text) => _sendText(text);

  /// [shown] is what the transcript says instead of the text itself.
  bool _sendText(String text, {String? shown}) {
    final trimmed = text.trim();
    if (trimmed.isEmpty || _status != LiveCallStatus.live) return false;
    final ok = _sendJson({'type': 'text', 'text': trimmed});
    if (!ok) return false;
    _entries = [
      ..._entries,
      LiveCallLogEntry(
        kind: 'transcript',
        role: 'user',
        text: shown ?? trimmed,
        createdAt: _clock(),
      ),
    ];
    _notify();
    return true;
  }

  bool sendImage({
    required String mimeType,
    required String base64Data,
    String? name,
  }) {
    if (base64Data.isEmpty || _status != LiveCallStatus.live) return false;
    return _sendJson({
      'type': 'image',
      'mime_type': mimeType,
      'data': base64Data,
      'name': ?name,
    });
  }

  /// Whether the AI can be shown the image itself during a call.
  static bool canSendImage(String mimeType, int sizeBytes) =>
      sizeBytes <= maxCallImageBytes &&
      _callImageMimes.contains(mimeType.split(';').first.trim().toLowerCase());

  /// Tells the AI of a file in the live box, and shows it a small image.
  bool sendFileToCall(
    LiveFileItem file, {
    String? text,
    Uint8List? imageBytes,
  }) {
    if (_status != LiveCallStatus.live) return false;
    var imageSent = false;
    if (imageBytes != null &&
        imageBytes.isNotEmpty &&
        canSendImage(file.mimeType, imageBytes.length)) {
      imageSent = sendImage(
        mimeType: file.mimeType.split(';').first.trim().toLowerCase(),
        base64Data: base64Encode(imageBytes),
        name: file.name,
      );
      if (!imageSent) return false;
    }
    final note = text?.trim() ?? '';
    final message = [
      '[라이브 보관함 파일 공유] ${file.name} '
          '(id: ${file.id}, 형식: ${file.mimeType}, 크기: ${file.sizeBytes}바이트)',
      if (imageSent) '이미지를 함께 보냈습니다.',
      if (note.isNotEmpty) note,
    ].join('\n');
    final shown = ['📎 ${file.name}', if (note.isNotEmpty) note].join('\n');
    if (!_sendText(message, shown: shown)) return false;
    _sentFileIds.add(file.id);
    if (_unreadFileIds.remove(file.id)) _notify();
    return true;
  }

  Future<void> loadCallHistory() async {
    final api = _apiProvider();
    if (api == null) {
      _historyError = '서버 연결이 설정되지 않았습니다.';
      _notify();
      return;
    }
    _loadingHistory = true;
    _historyError = null;
    _notify();
    try {
      _calls = await api.listLiveCalls();
    } catch (e) {
      _historyError = e is ApiException ? e.message : e.toString();
    } finally {
      _loadingHistory = false;
      _notify();
    }
  }

  Future<LiveCallDetail> loadCallDetail(String id) async {
    final api = _apiProvider();
    if (api == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    return api.getLiveCall(id);
  }

  Future<void> deleteCall(String id) async {
    final api = _apiProvider();
    if (api == null) {
      throw const ApiException('서버 연결이 설정되지 않았습니다.');
    }
    await api.deleteLiveCall(id);
    _calls = _calls.where((c) => c.id != id).toList();
    _notify();
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _callGen++;
    _teardownResources();
    _openCallUi.close();
    if (_ownsAudioBridge) {
      _audioBridge.dispose();
    }
    super.dispose();
  }
}

/// Lightweight speech AGC matching Discord bridge's `createSpeechAgc`.
/// Boosts quiet voices cleanly without amplifying silence or constant hum.
class _SpeechAgc {
  _SpeechAgc({this.sampleRate = 16000});

  final int sampleRate;
  static const double _noiseFloor = 0.012;
  static const double _targetRms = 0.11;
  static const double _minGain = 0.5;
  static const double _maxGain = 3.5;
  static const double _attackS = 0.04;
  static const double _releaseS = 0.45;
  static const double _peakCeiling = 0.85;

  double _gain = 1.0;

  void reset() {
    _gain = 1.0;
  }

  void process(Uint8List pcm) {
    final count = pcm.length ~/ 2;
    if (count == 0) return;
    final data = ByteData.sublistView(pcm);
    var sumSq = 0.0;
    var peak = 0.0;
    for (var i = 0; i < count; i++) {
      final v = data.getInt16(i * 2, Endian.little) / 32768.0;
      sumSq += v * v;
      final a = v < 0 ? -v : v;
      if (a > peak) peak = a;
    }
    final level = sqrt(sumSq / count);
    if (level > _noiseFloor) {
      final desired = (_targetRms / level).clamp(_minGain, _maxGain);
      final tau = desired < _gain ? _attackS : _releaseS;
      final alpha = 1.0 - exp(-(count / sampleRate) / tau);
      _gain += (desired - _gain) * alpha;
    }
    final applied = peak > 0 ? min(_gain, _peakCeiling / peak) : _gain;
    if (applied < _gain) _gain = applied;
    if ((applied - 1.0).abs() < 0.01) return;
    for (var i = 0; i < count; i++) {
      final v = (data.getInt16(i * 2, Endian.little) * applied).round();
      data.setInt16(i * 2, v.clamp(-32768, 32767), Endian.little);
    }
  }
}

/// Detects user speech from echo-cancelled mic audio to duck music smoothly.
/// Mirrors `musicDucker` in `ui/src/liveAudio.ts`.
class _UserSpeechDetector {
  _UserSpeechDetector({this.sampleRate = 16000});

  final int sampleRate;
  double _floor = 0.005;
  double _holdUntil = -1.0;
  double _lastTime = 0.0;
  double _active = 0.0;
  double _consonants = 0.0;

  void reset() {
    _floor = 0.005;
    _holdUntil = -1.0;
    _lastTime = 0.0;
    _active = 0.0;
    _consonants = 0.0;
  }

  bool update(
    Uint8List pcm,
    double level,
    double nowSecs, {
    required bool aiSpeaking,
  }) {
    final elapsed = (nowSecs - _lastTime).clamp(0.0, 0.1);
    _lastTime = nowSecs;
    final loud = level > max(0.025, _floor * 2.5);
    final count = pcm.length ~/ 2;
    if (loud && count > 1) {
      final data = ByteData.sublistView(pcm);
      var energy = 0.0;
      var diff = 0.0;
      var prev = data.getInt16(0, Endian.little) / 32768.0;
      for (var i = 1; i < count; i++) {
        final x = data.getInt16(i * 2, Endian.little) / 32768.0;
        energy += x * x;
        final d = x - prev;
        diff += d * d;
        prev = x;
      }
      final seconds = count / sampleRate;
      final s = sin(pi * 1100 / sampleRate);
      final bright = diff > energy * (2 * s) * (2 * s);
      _consonants = (_consonants + seconds * (bright ? 1.0 : -0.35)).clamp(
        0.0,
        0.18,
      );
      _active = _consonants > 0 ? _active + seconds : 0.0;
      if (bright && _active >= 0.18 && _consonants >= 0.06) {
        _holdUntil = nowSecs + 0.65;
      }
    } else {
      _active = 0.0;
      _consonants = 0.0;
    }
    final tau = level > _floor ? 3.0 : 0.4;
    _floor += (level - _floor) * (1.0 - exp(-elapsed / tau));
    return aiSpeaking || nowSecs < _holdUntil;
  }
}
