import 'dart:async';
import 'dart:math';

import 'package:audio_session/audio_session.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:just_audio/just_audio.dart';

import '../models/models.dart';
import '../services/kame_api.dart';

typedef MusicSender = bool Function(Map<String, dynamic> command);

/// Controls how music volume is lowered during live voice calls.
enum MusicDuckingMode {
  smart,
  aiOnly,
  off;

  String toWire() => switch (this) {
    MusicDuckingMode.smart => 'smart',
    MusicDuckingMode.aiOnly => 'ai_only',
    MusicDuckingMode.off => 'off',
  };

  static MusicDuckingMode fromWire(String? value) => switch (value) {
    'ai_only' => MusicDuckingMode.aiOnly,
    'off' => MusicDuckingMode.off,
    _ => MusicDuckingMode.smart,
  };
}

class MusicQueueEntry {
  const MusicQueueEntry({required this.title, this.channel});
  final String title;
  final String? channel;

  factory MusicQueueEntry.fromJson(Map<String, dynamic> json) =>
      MusicQueueEntry(
        title: json['title'] as String? ?? '음악',
        channel: json['channel'] as String?,
      );
}

Uri musicStreamUri(ServerConnection server, String id, {double? startSecs}) {
  final base = Uri.parse(
    '${normalizeBaseUrl(server.url)}/api/v1/voice/live/music/${Uri.encodeComponent(id)}/stream',
  );
  if (startSecs != null && startSecs > 0) {
    return base.replace(queryParameters: {'start': startSecs.toStringAsFixed(2)});
  }
  return base;
}

/// One player survives tab changes and voice call reconnects. Only the server
/// that resolved a track can serve its temporary stream ID.
class MusicController extends ChangeNotifier {
  MusicController(this._api, this._server, {this._playerFactory});
  final AudioPlayer Function()? _playerFactory;
  final KameApi? Function() _api;
  final ServerConnection? Function() _server;
  AudioPlayer? _player;
  MusicSender? _send;
  ServerConnection? _callServer;
  ServerConnection? _trackServer;
  bool _remote = false;
  bool _disposed = false;
  bool _seeking = false;
  int _generation = 0;
  static const double duckFactor = 0.15;
  double _volume = 1;
  double _appliedVolume = 1;
  bool _ducked = false;
  MusicDuckingMode _duckingMode = MusicDuckingMode.smart;
  Timer? _duckRampTimer;
  void Function(double volume)? onVolumeChanged;
  void Function(MusicDuckingMode mode)? onDuckingModeChanged;

  double get volume => _volume;
  bool get ducked => _ducked;
  MusicDuckingMode get duckingMode => _duckingMode;
  double get _targetVolume =>
      _volume * (_ducked && _duckingMode != MusicDuckingMode.off ? duckFactor : 1.0);

  void loadAudioPrefs({double? volume, MusicDuckingMode? duckingMode}) {
    var changed = false;
    if (volume != null && volume.isFinite) {
      _volume = volume.clamp(0.0, 1.0);
      changed = true;
    }
    if (duckingMode != null) {
      _duckingMode = duckingMode;
      changed = true;
    }
    if (changed) {
      _applyEffectiveVolume(immediate: true);
      _notify();
    }
  }

  void setVolume(double value, {bool syncRemote = true}) {
    if (!value.isFinite) return;
    final next = value.clamp(0.0, 1.0);
    if ((next - _volume).abs() < 0.001) return;
    _volume = next;
    _applyEffectiveVolume(immediate: true);
    if (syncRemote && _remote) {
      _send?.call({'action': 'volume', 'volume': next});
    }
    onVolumeChanged?.call(next);
    _notify();
  }

  void setDuckingMode(MusicDuckingMode mode) {
    if (_duckingMode == mode) return;
    _duckingMode = mode;
    if (mode == MusicDuckingMode.off) {
      _ducked = false;
    }
    _applyEffectiveVolume(immediate: false);
    onDuckingModeChanged?.call(mode);
    _notify();
  }

  void setDucked(bool value) {
    final effective = value && _duckingMode != MusicDuckingMode.off;
    if (_ducked == effective) return;
    _ducked = effective;
    _applyEffectiveVolume(immediate: false);
  }

  void _applyEffectiveVolume({required bool immediate}) {
    final target = _targetVolume;
    _duckRampTimer?.cancel();
    _duckRampTimer = null;
    if (immediate || (_appliedVolume - target).abs() < 0.005) {
      _appliedVolume = target;
      unawaited(_player?.setVolume(_appliedVolume));
      return;
    }
    // Fast attack when ducking down so AI speech is heard immediately; smooth release up.
    final down = target < _appliedVolume;
    final steps = down ? 2 : 6;
    final start = _appliedVolume;
    var step = 0;
    _duckRampTimer = Timer.periodic(
      Duration(milliseconds: down ? 15 : 40),
      (timer) {
        if (_disposed) {
          timer.cancel();
          return;
        }
        step++;
        if (step >= steps) {
          _appliedVolume = target;
          timer.cancel();
          _duckRampTimer = null;
        } else {
          final t = step / steps;
          _appliedVolume = start + (target - start) * t;
        }
        unawaited(_player?.setVolume(_appliedVolume));
      },
    );
  }
  Duration _seekOffset = Duration.zero;
  Duration _position = Duration.zero;
  StreamSubscription<Duration>? _positionSub;
  final _history = <String>[];
  List<String> _queue = [];
  List<MusicQueueEntry> _queueItems = [];
  String? _playlistName;
  bool _queueShuffled = false;
  static const int _maxAutoSkips = 5;
  int _skipFailures = 0;
  int _index = 0;
  MusicTrack? track;
  bool loading = false;
  bool autoplay = false;
  String? error;
  bool get playing => _player?.playing == true;
  bool get canPrevious => _index > 0;
  bool get visible => track != null || loading || error != null;
  List<MusicQueueEntry> get queueItems => List.unmodifiable(_queueItems);
  int get queueIndex => _index;
  String? get playlistName => _playlistName;
  bool get queueShuffled => _queueShuffled;
  bool get hasQueue => _queueItems.isNotEmpty;
  String? get nextTrackTitle {
    if (_index + 1 < _queueItems.length) return _queueItems[_index + 1].title;
    return null;
  }
  Duration get position => _position;
  Duration? get duration {
    final secs = track?.durationSecs;
    if (secs != null && secs > 0) return Duration(seconds: secs);
    return _player?.duration;
  }
  bool get canSeek => track != null && !loading && (duration?.inSeconds ?? 0) > 0;

  static const _notification = OptionalMethodChannel(
    'kame_shell/music_notification',
  );
  StreamSubscription<PlaybackEvent>? _notificationEvents;
  (MusicTrack, bool, bool, int?, int)? _lastUpdate;

  String? _artUrl(String query) {
    final uri = Uri.tryParse(query);
    if (uri == null || !uri.hasAuthority) return null;
    final host = uri.host;
    final parts = uri.pathSegments;
    String? id;
    if (host == 'youtu.be' && parts.isNotEmpty) {
      id = parts.first;
    } else if (host == 'youtube.com' || host.endsWith('.youtube.com')) {
      id = uri.queryParameters['v'];
      if (parts.length > 1 &&
          const ['shorts', 'embed', 'live'].contains(parts.first)) {
        id = parts[1];
      }
    }
    if (id == null || !RegExp(r'^[A-Za-z0-9_-]{11}$').hasMatch(id)) return null;
    return 'https://i.ytimg.com/vi/$id/hqdefault.jpg';
  }

  Future<void> _sendNotification(
    String method, [
    Map<String, Object?>? data,
  ]) async {
    try {
      await _notification.invokeMethod<void>(method, data);
    } on PlatformException {
      // Notification failures must not interrupt playback.
    }
  }

  void _syncNotification({bool force = false}) {
    if (_notificationEvents == null) return;
    final item = track;
    if (_disposed || item == null) {
      if (_lastUpdate != null && (_disposed || !loading)) {
        _lastUpdate = null;
        unawaited(_sendNotification('clear'));
      }
      return;
    }
    final player = _player!;
    final positionMs = _position.inMilliseconds;
    final durationMs = duration?.inMilliseconds;
    final advancing =
        playing && player.processingState == ProcessingState.ready && !loading && !_seeking;
    // Android extrapolates between playback events. Send corrections at most
    // once per five-second window, except on state changes and explicit seeks.
    final update = (item, playing, advancing, durationMs, positionMs ~/ 5000);
    if (!force && _lastUpdate == update) return;
    _lastUpdate = update;
    unawaited(
      _sendNotification('update', {
        'title': item.title,
        'artist': item.channel,
        'art': _artUrl(item.query),
        'playing': playing,
        'advancing': advancing,
        'duration': durationMs,
        'position': positionMs,
      }),
    );
  }

  Future<void> _handleNotification(MethodCall call) async {
    if (_disposed) return;
    if (call.method == 'stop') {
      stop();
      return;
    }
    if (track == null || loading) return;
    switch (call.method) {
      case 'play':
      case 'pause':
        if (playing != (call.method == 'play')) toggle();
      case 'prev':
        await previous();
      case 'next':
        await next();
      case 'seek':
        final ms = call.arguments;
        if (ms is! int || ms < 0) return;
        await seek(Duration(milliseconds: ms));
    }
  }

  void _notify() {
    if (_disposed) return;
    _syncNotification();
    notifyListeners();
  }

  AudioPlayer _createPlayer() {
    final player =
        _playerFactory?.call() ??
        AudioPlayer(
          useProxyForRequestHeaders: false,
          handleAudioSessionActivation: !_ownsAudioSession,
        );
    if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
      _notification.setMethodCallHandler(_handleNotification);
      _notificationEvents = player.playbackEventStream.listen(
        (_) => _syncNotification(),
      );
    }
    _positionSub = player.positionStream.listen((pos) {
      if (_disposed || loading || _seeking || track == null) return;
      final total = _seekOffset + pos;
      final max = duration;
      final clamped = max != null && total > max ? max : total;
      if ((clamped - _position).abs() < const Duration(milliseconds: 250) &&
          clamped != Duration.zero) {
        return;
      }
      _position = clamped;
      _notify();
    });
    player.playerStateStream.listen((state) {
      if (_disposed || _seeking) return;
      if (state.processingState == ProcessingState.completed &&
          track != null &&
          !loading) {
        unawaited(next(ended: true));
      }
      _notify();
    });
    player.errorStream.listen((e) {
      if (!_disposed && !loading && !_seeking && track != null) {
        if (!_remote && _index + 1 < _queue.length && _skipFailures < _maxAutoSkips) {
          _skipFailures++;
          debugPrint('Music playback error; skipping to next track: $e');
          unawaited(_playAt(_index + 1));
          return;
        }
        _fail();
      }
    });
    return player;
  }

  /// On iOS the app has a single audio session. Left to itself, the player would
  /// switch it to playback only, which takes the microphone and the echo
  /// cancellation away from a call.
  bool get _ownsAudioSession => defaultTargetPlatform == TargetPlatform.iOS;

  /// Whether a call holds the audio session, also while it reconnects.
  bool _callAudioActive = false;
  bool get callAudioActive => _callAudioActive;
  set callAudioActive(bool active) {
    _callAudioActive = active;
    if (!active) setDucked(false);
  }

  Future<void> _activateAudioSession() async {
    if (callAudioActive) return;
    final session = await AudioSession.instance;
    // A call may have started meanwhile.
    if (callAudioActive) return;
    await session.configure(const AudioSessionConfiguration.music());
    if (!callAudioActive) await session.setActive(true);
  }

  void attach(ServerConnection server, MusicSender send) {
    _callServer = server;
    _send = send;
    setAutoplay(autoplay);
  }

  bool get waitingForLiveTrack => _remote && loading && _pendingLive;
  bool _pendingLive = false;

  void liveError(String message) {
    if (waitingForLiveTrack) _fail(ApiException(message));
  }

  void detach() {
    if (waitingForLiveTrack) stop(remote: true);
    _send = null;
    _callServer = null;
    _remote = false;
  }

  void setAutoplay(bool value) {
    autoplay = value;
    _send?.call({'action': 'autoplay', 'autoplay': value});
    final (api, current) = (_api(), track);
    if (value && !_remote && !loading && api != null && current != null) {
      unawaited(_prepareNext(api, current));
    }
    _notify();
  }

  void _applyQueueMeta(Map<String, dynamic> message) {
    final name = message['playlist_name'];
    if (name is String) _playlistName = name;
    final shuffled = message['queue_shuffled'];
    if (shuffled is bool) _queueShuffled = shuffled;
    final rawItems = message['queue_items'];
    if (rawItems is List) {
      _queueItems = rawItems
          .whereType<Map<String, dynamic>>()
          .map(MusicQueueEntry.fromJson)
          .toList();
    }
    final qIndex = message['queue_index'];
    if (qIndex is int) _index = qIndex;
  }

  void receive(Map<String, dynamic> message) {
    if (_disposed || _callServer == null) return;
    switch (message['action']) {
      case 'play':
        if (message['track_id'] is! String) return;
        _pendingLive = false;
        final item = MusicTrack.fromJson(message);
        if (!_remote) {
          _queue = [];
          _queueItems = [];
          _playlistName = null;
          _queueShuffled = false;
        }
        _queue.add(item.query);
        _index = _queue.length - 1;
        _applyQueueMeta(message);
        _remote = true;
        unawaited(_load((_) async => item, server: _callServer));
      case 'queue':
        _applyQueueMeta(message);
        _notify();
      case 'pause':
      case 'resume':
        unawaited(_setPlaying(message['action'] == 'resume'));
      case 'stop':
        if (_remote) stop(remote: true);
      case 'volume':
        final v = message['volume'];
        if (v is num && v.isFinite) {
          _volume = v.clamp(0, 1).toDouble();
          _applyEffectiveVolume(immediate: true);
          onVolumeChanged?.call(_volume);
          _notify();
        }
      case 'autoplay':
        autoplay = message['autoplay'] == true;
        _notify();
    }
  }

  void _leaveRemote() {
    _pendingLive = false;
    if (_remote) _send?.call({'action': 'stop'});
    _remote = false;
  }

  Future<void> play(String query) {
    _skipFailures = 0;
    _queue = [query];
    _queueItems = [];
    _playlistName = null;
    _queueShuffled = false;
    return _playAt(0);
  }

  Future<void> playPlaylist(
    MusicPlaylist list, [
    int index = 0,
    bool shuffle = false,
  ]) async {
    if (list.tracks.isEmpty) return;
    _skipFailures = 0;
    if (_send?.call({
          'action': 'play_playlist',
          'playlist_id': list.id,
          'shuffle': shuffle,
          if (!shuffle) 'start_index': index,
        }) ==
        true) {
      _generation++;
      _queue = [];
      _queueItems = [];
      _playlistName = list.name;
      _queueShuffled = shuffle;
      _index = shuffle ? 0 : index;
      _remote = true;
      track = null;
      error = null;
      loading = true;
      _pendingLive = true;
      _notify();
      await _player?.stop();
      return;
    }
    final ordered = List<MusicTrack>.from(list.tracks);
    var startIndex = index;
    if (shuffle) {
      final rng = Random();
      for (var i = ordered.length - 1; i > 0; i--) {
        final j = rng.nextInt(i + 1);
        final tmp = ordered[i];
        ordered[i] = ordered[j];
        ordered[j] = tmp;
      }
      startIndex = 0;
    }
    _playlistName = list.name;
    _queueShuffled = shuffle;
    _queue = ordered.map((t) => t.query).toList();
    _queueItems = ordered
        .map((t) => MusicQueueEntry(title: t.title, channel: t.channel))
        .toList();
    await _playAt(startIndex);
  }

  void shuffleQueue() {
    if (_remote && _send?.call({'action': 'shuffle_queue'}) == true) return;
    final restStart = _index + 1;
    if (restStart >= _queue.length - 1) return;
    final rng = Random();
    for (var i = _queue.length - 1; i > restStart; i--) {
      final j = restStart + rng.nextInt(i - restStart + 1);
      final qTmp = _queue[i];
      _queue[i] = _queue[j];
      _queue[j] = qTmp;
      if (i < _queueItems.length && j < _queueItems.length) {
        final itemTmp = _queueItems[i];
        _queueItems[i] = _queueItems[j];
        _queueItems[j] = itemTmp;
      }
    }
    _queueShuffled = true;
    final (api, current) = (_api(), track);
    if (api != null && current != null && !_remote) {
      unawaited(_prepareNext(api, current));
    }
    _notify();
  }

  Future<void> _playAt(int index) {
    _leaveRemote();
    _index = index;
    final query = _queue[index];
    return _load((api) => api.resolveMusic(query));
  }

  Future<void> previous() async {
    if (canPrevious) await _playAt(_index - 1);
  }

  Future<void> next({bool ended = false}) async {
    final current = track;
    if (current == null || loading) return;
    if (_remote &&
        _send?.call({
              'action': ended ? 'ended' : 'next',
              if (ended) 'track_id': current.id,
            }) ==
            true) {
      loading = true;
      _pendingLive = true;
      _notify();
      return;
    }
    if (_index + 1 < _queue.length) {
      await _playAt(_index + 1);
    } else if (autoplay) {
      await _load(
        (api) => api.recommendMusic(current, List.of(_history)),
        append: true,
      );
    } else {
      stop();
    }
  }

  Future<void> _load(
    Future<MusicTrack> Function(KameApi) resolve, {
    ServerConnection? server,
    bool append = false,
  }) async {
    final generation = ++_generation;
    final target = server ?? _server();
    final api = _api();
    loading = true;
    _seeking = false;
    _seekOffset = Duration.zero;
    _position = Duration.zero;
    error = null;
    track = null;
    _notify();
    try {
      if (target == null || api == null) {
        throw const ApiException('서버 연결이 필요합니다.');
      }
      final player = _player ??= _createPlayer();
      await player.stop();
      if (generation != _generation) return;
      final item = await resolve(api);
      if (generation != _generation) return;
      _trackServer = target;
      await player.setUrl(
        musicStreamUri(target, item.id).toString(),
        headers: {'Authorization': 'Bearer ${target.token}'},
      );
      if (generation != _generation) return;
      _appliedVolume = _targetVolume;
      await player.setVolume(_appliedVolume);
      if (generation != _generation) return;
      if (append) {
        _queue.add(item.query);
        _index = _queue.length - 1;
        if (_queueItems.isNotEmpty) {
          _queueItems.add(
            MusicQueueEntry(title: item.title, channel: item.channel),
          );
        }
      }
      _history.add(item.query);
      if (_history.length > 30) _history.removeAt(0);
      _skipFailures = 0;
      track = item;
      loading = false;
      _notify();
      unawaited(_setPlaying(true));
      if (!_remote) unawaited(_prepareNext(api, item));
    } catch (e) {
      if (generation == _generation) {
        if (_shouldAutoSkip(e)) {
          _skipFailures++;
          debugPrint(
            'Music track unavailable ($_skipFailures/$_maxAutoSkips); skipping: $e',
          );
          unawaited(_playAt(_index + 1));
          return;
        }
        _fail(e);
      }
    }
  }

  bool _shouldAutoSkip(Object e) {
    if (_remote || _index + 1 >= _queue.length || _skipFailures >= _maxAutoSkips) {
      return false;
    }
    if (e is ApiException) {
      if (e.statusCode == 401 || e.statusCode == 403 || e.statusCode == 0) {
        return false;
      }
      final msg = e.message.toLowerCase();
      return msg.contains('unavailable') ||
          msg.contains('blocked') ||
          msg.contains('private') ||
          msg.contains('deleted') ||
          msg.contains('removed') ||
          msg.contains('copyright') ||
          msg.contains('age-restricted') ||
          msg.contains('sign in to confirm') ||
          msg.contains('not available') ||
          msg.contains('이용 불가') ||
          msg.contains('재생할 수 없') ||
          msg.contains('비공개') ||
          msg.contains('삭제') ||
          msg.contains('찾지 못했습니다') ||
          msg.contains('검색 결과가 없습니다') ||
          msg.contains('곡 검색 실패');
    }
    return e is PlayerException;
  }

  /// Has the server look for the next song while this one plays, so that it can
  /// start at once. During a call the server does so by itself.
  Future<void> _prepareNext(KameApi api, MusicTrack current) async {
    try {
      if (_index + 1 < _queue.length) {
        await api.resolveMusic(_queue[_index + 1], prepare: true);
      } else if (autoplay) {
        await api.recommendMusic(current, List.of(_history), prepare: true);
      }
    } catch (_) {
      // It is looked for again when it is its turn.
    }
  }

  void _fail([Object? e]) {
    stop();
    error = e is ApiException ? e.message : '음악을 재생할 수 없습니다. 서버 연결이나 곡을 확인하세요.';
    _notify();
  }

  Future<void> seek(Duration target) async {
    final item = track;
    final server = _trackServer ?? _server();
    final player = _player;
    if (item == null || server == null || player == null || loading) return;
    final max = duration;
    var clamped = target < Duration.zero ? Duration.zero : target;
    if (max != null && max > Duration.zero) {
      final limit = max > const Duration(milliseconds: 500)
          ? max - const Duration(milliseconds: 500)
          : max;
      if (clamped > limit) clamped = limit;
    }
    final generation = ++_generation;
    final wasPlaying = playing;
    _seeking = true;
    _seekOffset = clamped;
    _position = clamped;
    _notify();
    try {
      await player.stop();
      if (generation != _generation) return;
      await player.setUrl(
        musicStreamUri(
          server,
          item.id,
          startSecs: clamped.inMilliseconds / 1000.0,
        ).toString(),
        headers: {'Authorization': 'Bearer ${server.token}'},
      );
      if (generation != _generation) return;
      _appliedVolume = _targetVolume;
      await player.setVolume(_appliedVolume);
      if (generation != _generation) return;
      _seeking = false;
      if (wasPlaying) unawaited(_setPlaying(true));
      _syncNotification(force: true);
      notifyListeners();
    } catch (e) {
      if (generation == _generation) {
        _seeking = false;
        _fail(e);
      }
    }
  }

  void toggle() {
    final play = !playing;
    if (_remote) _send?.call({'action': play ? 'resume' : 'pause'});
    unawaited(_setPlaying(play));
  }

  Future<void> _setPlaying(bool play) async {
    if (track == null || playing == play) return;
    final generation = _generation;
    try {
      if (play) {
        if (_ownsAudioSession) await _activateAudioSession();
        if (generation != _generation) return;
        await _player?.play();
      } else {
        await _player?.pause();
      }
    } catch (e) {
      if (generation == _generation) _fail(e);
    }
  }

  void stop({bool remote = false}) {
    _generation++;
    if (!remote) _leaveRemote();
    _remote = false;
    _pendingLive = false;
    _seeking = false;
    _skipFailures = 0;
    _seekOffset = Duration.zero;
    _position = Duration.zero;
    _trackServer = null;
    loading = false;
    track = null;
    error = null;
    _index = 0;
    _queue = [];
    _queueItems = [];
    _playlistName = null;
    _queueShuffled = false;
    unawaited(_player?.stop());
    _notify();
  }

  @override
  void dispose() {
    _disposed = true;
    _generation++;
    _duckRampTimer?.cancel();
    _duckRampTimer = null;
    if (_notificationEvents != null) {
      _syncNotification();
      unawaited(_notificationEvents?.cancel());
      _notificationEvents = null;
      _notification.setMethodCallHandler(null);
    }
    unawaited(_positionSub?.cancel());
    _positionSub = null;
    unawaited(_player?.dispose());
    super.dispose();
  }
}
