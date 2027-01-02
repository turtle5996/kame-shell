import 'dart:async';

import 'package:audio_session/audio_session.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:just_audio/just_audio.dart';

import '../models/models.dart';
import '../services/kame_api.dart';

typedef MusicSender = bool Function(Map<String, dynamic> command);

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
  double _volume = 1;
  Duration _seekOffset = Duration.zero;
  Duration _position = Duration.zero;
  StreamSubscription<Duration>? _positionSub;
  final _history = <String>[];
  List<String> _queue = [];
  int _index = 0;
  MusicTrack? track;
  bool loading = false;
  bool autoplay = false;
  String? error;
  bool get playing => _player?.playing == true;
  bool get canPrevious => _index > 0;
  bool get visible => track != null || loading || error != null;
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
    player.errorStream.listen((_) {
      if (!_disposed && !loading && !_seeking && track != null) _fail();
    });
    return player;
  }

  /// On iOS the app has a single audio session. Left to itself, the player would
  /// switch it to playback only, which takes the microphone and the echo
  /// cancellation away from a call.
  bool get _ownsAudioSession => defaultTargetPlatform == TargetPlatform.iOS;

  /// Whether a call holds the audio session, also while it reconnects.
  bool callAudioActive = false;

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

  void receive(Map<String, dynamic> message) {
    if (_disposed || _callServer == null) return;
    switch (message['action']) {
      case 'play':
        if (message['track_id'] is! String) return;
        _pendingLive = false;
        final item = MusicTrack.fromJson(message);
        if (!_remote) _queue = [];
        _queue.add(item.query);
        _index = _queue.length - 1;
        _remote = true;
        unawaited(_load((_) async => item, server: _callServer));
      case 'pause':
      case 'resume':
        unawaited(_setPlaying(message['action'] == 'resume'));
      case 'stop':
        if (_remote) stop(remote: true);
      case 'volume':
        final v = message['volume'];
        if (v is num) {
          _volume = v.clamp(0, 1).toDouble();
          unawaited(_player?.setVolume(_volume));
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
    _queue = [query];
    return _playAt(0);
  }

  Future<void> playPlaylist(MusicPlaylist list, [int index = 0]) async {
    if (list.tracks.isEmpty) return;
    if (index == 0 &&
        _send?.call({
              'action': 'play_playlist',
              'playlist_id': list.id,
              'shuffle': false,
            }) ==
            true) {
      _generation++;
      _queue = [];
      _index = 0;
      _remote = true;
      track = null;
      error = null;
      loading = true;
      _pendingLive = true;
      _notify();
      await _player?.stop();
      return;
    }
    _queue = list.tracks.map((t) => t.query).toList();
    await _playAt(index);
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
      await player.setVolume(_volume);
      if (generation != _generation) return;
      if (append) {
        _queue.add(item.query);
        _index = _queue.length - 1;
      }
      _history.add(item.query);
      if (_history.length > 30) _history.removeAt(0);
      track = item;
      loading = false;
      _notify();
      unawaited(_setPlaying(true));
      if (!_remote) unawaited(_prepareNext(api, item));
    } catch (e) {
      if (generation == _generation) _fail(e);
    }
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
      await player.setVolume(_volume);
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
    _seekOffset = Duration.zero;
    _position = Duration.zero;
    _trackServer = null;
    loading = false;
    track = null;
    error = null;
    _index = 0;
    _queue = [];
    unawaited(_player?.stop());
    _notify();
  }

  @override
  void dispose() {
    _disposed = true;
    _generation++;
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
