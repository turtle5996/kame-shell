import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:just_audio/just_audio.dart';

import '../models/models.dart';
import '../services/kame_api.dart';

typedef MusicSender = bool Function(Map<String, dynamic> command);

Uri musicStreamUri(ServerConnection server, String id) => Uri.parse(
  '${normalizeBaseUrl(server.url)}/api/v1/voice/live/music/${Uri.encodeComponent(id)}/stream',
);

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
  bool _remote = false;
  bool _disposed = false;
  int _generation = 0;
  double _volume = 1;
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

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  AudioPlayer _createPlayer() {
    final player =
        _playerFactory?.call() ?? AudioPlayer(useProxyForRequestHeaders: false);
    player.playerStateStream.listen((state) {
      if (_disposed) return;
      if (state.processingState == ProcessingState.completed &&
          track != null &&
          !loading) {
        unawaited(next(ended: true));
      }
      _notify();
    });
    player.errorStream.listen((_) {
      if (!_disposed && !loading && track != null) _fail();
    });
    return player;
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
    } catch (e) {
      if (generation == _generation) _fail(e);
    }
  }

  void _fail([Object? e]) {
    stop();
    error = e is ApiException ? e.message : '음악을 재생할 수 없습니다. 서버 연결이나 곡을 확인하세요.';
    _notify();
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
    unawaited(_player?.dispose());
    super.dispose();
  }
}
