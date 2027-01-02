import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:just_audio/just_audio.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/screens/music/playlists_screen.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/live_audio_bridge.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:kame_mobile/state/app_controller.dart';
import 'package:kame_mobile/state/music_controller.dart';

class _Player implements AudioPlayer {
  final events = StreamController<PlaybackEvent>.broadcast();
  @override
  Stream<PlaybackEvent> get playbackEventStream => events.stream;
  @override
  Duration? duration;
  @override
  Duration position = Duration.zero;
  @override
  ProcessingState get processingState => ProcessingState.ready;
  @override
  Future<void> seek(Duration? value, {int? index}) async {
    position = value ?? Duration.zero;
  }

  final states = StreamController<PlayerState>.broadcast();
  @override
  Stream<PlayerState> get playerStateStream => states.stream;
  @override
  Stream<PlayerException> get errorStream => const Stream.empty();
  @override
  Stream<Duration> get positionStream => const Stream.empty();
  @override
  bool playing = false;
  String? stream;
  Map<String, String>? auth;
  @override
  Future<Duration?> setUrl(
    String url, {
    Map<String, String>? headers,
    Duration? initialPosition,
    bool preload = true,
    dynamic tag,
  }) async {
    stream = url;
    auth = headers;
    return null;
  }

  @override
  Future<void> setVolume(double volume) async {}
  @override
  Future<void> play() async => playing = true;
  @override
  Future<void> pause() async => playing = false;
  @override
  Future<void> stop() async => playing = false;
  @override
  Future<void> dispose() async {
    await events.close();
    await states.close();
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const server = ServerConnection(url: 'https://hub', token: 'key');
  final playlist = {
    'id': 'list',
    'name': '취침 전',
    'tracks': [
      for (final i in ['a', 'b'])
        {
          'id': i,
          'title': i,
          'query': 'https://youtu.be/$i',
          'playlist_id': 'list',
          'duration_secs': 123,
        },
    ],
  };
  late List<http.Request> requests;
  late HttpKameApi api;
  late MusicController music;
  late _Player player;

  setUp(() {
    requests = [];
    api = HttpKameApi(
      baseUrl: server.url,
      token: server.token,
      client: MockClient((r) async {
        requests.add(r);
        if (r.method == 'DELETE') return http.Response('', 204);
        final path = r.url.path;
        if (path.endsWith('/playlists')) {
          return http.Response.bytes(
            utf8.encode(jsonEncode(r.method == 'GET' ? [playlist] : playlist)),
            200,
          );
        }
        if (path.endsWith('/tracks')) {
          return http.Response(
            jsonEncode((playlist['tracks'] as List).first),
            200,
          );
        }
        final query =
            jsonDecode(r.body)['query'] as String? ?? 'https://youtu.be/c';
        return http.Response(
          jsonEncode({
            'track_id': 'id-${query.split('/').last}',
            'url': query,
            'title': query.split('/').last,
            'channel': 'artist',
            'duration_secs': 120,
          }),
          200,
        );
      }),
    );
    player = _Player();
    music = MusicController(
      () => api,
      () => server,
      playerFactory: () => player,
    );
  });

  tearDown(() {
    music.dispose();
    api.close();
  });

  test(
    'Android music notification syncs playback and forwards controls',
    () async {
      debugDefaultTargetPlatformOverride = TargetPlatform.android;
      const channel = MethodChannel('kame_shell/music_notification');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      final calls = <MethodCall>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return null;
      });
      addTearDown(() {
        debugDefaultTargetPlatformOverride = null;
        messenger.setMockMethodCallHandler(channel, null);
      });

      Future<void> command(String name, [int? ms]) async {
        await messenger.handlePlatformMessage(
          channel.name,
          channel.codec.encodeMethodCall(MethodCall(name, ms)),
          null,
        );
      }

      await music.play('https://music.youtube.com/watch?v=abcDEF12345');
      player.events.add(PlaybackEvent());
      await Future<void>.delayed(Duration.zero);
      expect(calls.last.arguments, containsPair('artist', 'artist'));
      expect(calls.last.arguments, containsPair('duration', 120000));
      expect(calls.last.arguments, containsPair('playing', true));
      expect(
        calls.last.arguments,
        containsPair('art', 'https://i.ytimg.com/vi/abcDEF12345/hqdefault.jpg'),
      );
      final count = calls.length;
      player.position = const Duration(seconds: 1);
      player.events.add(PlaybackEvent());
      await Future<void>.delayed(Duration.zero);
      expect(calls, hasLength(count));
      await command('pause');
      await command('pause');
      expect(music.playing, isFalse);
      await command('seek', 2300);
      expect(music.position.inMilliseconds, 2300);
      expect(player.stream, contains('start=2.30'));
      expect(calls.last.arguments, containsPair('position', 2300));
      await command('play');
      expect(music.playing, isTrue);
      await music.playPlaylist(MusicPlaylist.fromJson(playlist));
      await command('next');
      expect(music.track?.title, 'b');
      await command('prev');
      expect(music.track?.title, 'a');
      await command('stop');
      expect(music.track, isNull);
      expect(calls.last.method, 'clear');
    },
  );

  test(
    'playlist edits use path IDs and preserve YouTube import URLs',
    () async {
      final created = await api.createPlaylist('취침 전');
      expect(created.name, '취침 전');
      expect(jsonDecode(requests.last.body), {'name': created.name});
      const url = 'https://www.youtube.com/playlist?list=abc';
      final added = await api.addTrack(created.id, url);
      expect(
        requests.last.url.path,
        '/api/v1/voice/live/playlists/list/tracks',
      );
      expect(jsonDecode(requests.last.body), {'query': url});
      await api.removeTrack(created.id, added.id);
      expect(
        requests.last.url.path,
        '/api/v1/voice/live/playlists/list/tracks/a',
      );
      await api.deletePlaylist(created.id);
      expect(requests.last.url.path, '/api/v1/voice/live/playlists/list');
      expect(requests.last.method, 'DELETE');
    },
  );

  test(
    'playlist, playback controls, completion and recommendation history',
    () async {
      final list = (await api.playlists()).single;
      await music.playPlaylist(list);
      expect(player.stream, 'https://hub/api/v1/voice/live/music/id-a/stream');
      expect(player.auth, {'Authorization': 'Bearer key'});
      expect(player.playing, isTrue);
      music.toggle();
      expect(player.playing, isFalse);
      music.toggle();
      player.states.add(PlayerState(true, ProcessingState.completed));
      await pumpEventQueue();
      expect(music.track!.title, 'b');
      await music.previous();
      expect(music.track!.title, 'a');
      // The next song is looked for while this one plays.
      await pumpEventQueue();
      expect(jsonDecode(requests.last.body), {
        'query': 'https://youtu.be/b',
        'prepare': true,
      });
      await music.next();
      music.setAutoplay(true);
      await music.next();
      expect(music.track!.title, 'c');
      await pumpEventQueue();
      final recommended = [
        for (final r in requests)
          if (r.url.path == '/api/v1/voice/live/music/next-recommended')
            jsonDecode(r.body) as Map,
      ];
      // For 'b' when autoplay was turned on and when it was over, and for 'c'.
      expect(recommended.map((body) => body['prepare']), [true, null, true]);
      final body = recommended[1];
      expect(body['url'], list.tracks.last.query);
      expect(
        body['exclude_urls'],
        containsAll(list.tracks.map((t) => t.query)),
      );
      music.setAutoplay(false);
      await music.next();
      expect(music.visible, isFalse);
    },
  );

  test(
    'Live uses call server stream IDs, sends controls and handles errors',
    () async {
      final sent = <Map<String, dynamic>>[];
      music.attach(server.copyWith(url: 'https://voice'), (message) {
        sent.add(message);
        return true;
      });
      await music.playPlaylist((await api.playlists()).single);
      expect(sent.last['action'], 'play_playlist');
      music.receive({'action': 'play', 'track_id': 'song', 'title': 'Live'});
      await pumpEventQueue();
      expect(
        player.stream,
        'https://voice/api/v1/voice/live/music/song/stream',
      );
      music.toggle();
      expect(sent.last['action'], 'pause');
      music.receive({'action': 'resume'});
      expect(music.playing, isTrue);
      await music.next(ended: true);
      expect(sent.last, {'action': 'ended', 'track_id': 'song'});
      music.liveError('조회 실패');
      expect(music.error, '조회 실패');
      expect(music.loading, isFalse);
      music.detach();
    },
  );

  test('iOS music leaves the audio session of a call alone', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
    const channel = MethodChannel('com.ryanheise.audio_session');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    var configured = 0;
    messenger.setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'setConfiguration') configured++;
      return null;
    });
    addTearDown(() {
      debugDefaultTargetPlatformOverride = null;
      messenger.setMockMethodCallHandler(channel, null);
    });

    // Not attached, as while the call reconnects.
    music.callAudioActive = true;
    await music.play('a');
    await pumpEventQueue();
    expect(player.playing, isTrue);
    expect(configured, 0);

    music.callAudioActive = false;
    await music.play('a');
    await pumpEventQueue();
    expect(player.playing, isTrue);
    expect(configured, 1);
  });

  testWidgets('playlist screen shows saved tracks and edit actions', (
    tester,
  ) async {
    final controller = AppController(
      storage: PrefsAppStorage(),
      api: api,
      initialConnection: server,
    );
    addTearDown(controller.dispose);
    await tester.pumpWidget(MaterialApp(home: PlaylistsScreen(controller)));
    await tester.pumpAndSettle();
    await tester.tap(find.text('취침 전'));
    await tester.pumpAndSettle();
    expect(find.text('a'), findsOneWidget);
    await tester.tap(find.text('곡 또는 재생목록 추가'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'new song');
    await tester.tap(find.text('추가'));
    await tester.pumpAndSettle();
    expect(jsonDecode(requests[1].body), {'query': 'new song'});
    expect(requests.last.method, 'GET');
  });

  test(
    'audio bridge lists media devices and routes by Android device ID',
    () async {
      const channel = MethodChannel('test/audio');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'listOutputs') {
          return [
            {'id': 37, 'label': '블루투스'},
          ];
        }
        expect(call.method, 'selectOutput');
        return call.arguments == 37;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final bridge = MethodChannelLiveAudioBridge(methodChannel: channel);
      final devices = await bridge.listOutputs();
      expect(devices.first.id, 0);
      expect(devices.last.label, '블루투스');
      expect(await bridge.selectOutput(devices.last.id), isTrue);
      expect(await bridge.selectOutput(9), isFalse);
      bridge.dispose();
    },
  );
}
