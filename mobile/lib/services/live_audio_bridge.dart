import 'dart:async';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/services.dart';

/// Computes normalized loudness (0.0..1.0) from 16-bit signed LE mono PCM bytes.
/// Matches `toLevel(rms(samples))` in `ui/src/liveAudio.ts`.
double computePcm16Level(Uint8List pcm) {
  final sampleCount = pcm.length ~/ 2;
  if (sampleCount == 0) return 0.0;
  final data = ByteData.sublistView(pcm);
  var sumSq = 0.0;
  for (var i = 0; i < sampleCount; i++) {
    final sample = data.getInt16(i * 2, Endian.little);
    final normalized = sample / 32768.0;
    sumSq += normalized * normalized;
  }
  final rms = math.sqrt(sumSq / sampleCount);
  return math.min(1.0, rms * 5.0);
}

class LiveAudioMicEvent {
  const LiveAudioMicEvent._({
    required this.type,
    this.pcm,
    this.level = 0.0,
    this.message,
    this.controlAction,
  });

  factory LiveAudioMicEvent.mic({
    required Uint8List pcm,
    required double level,
  }) =>
      LiveAudioMicEvent._(type: 'mic', pcm: pcm, level: level.clamp(0.0, 1.0));

  factory LiveAudioMicEvent.error(String message) =>
      LiveAudioMicEvent._(type: 'error', message: message);

  /// An action of the OS call notification: `'toggle_mute'`, `'end_call'` or
  /// `'open_call_ui'`.
  factory LiveAudioMicEvent.control(String action) =>
      LiveAudioMicEvent._(type: 'control', controlAction: action);

  final String type;
  final Uint8List? pcm;
  final double level;
  final String? message;
  final String? controlAction;

  bool get isMic => type == 'mic' && pcm != null;
  bool get isError => type == 'error';
  bool get isControl => type == 'control';
}

abstract class LiveAudioBridge {
  Stream<LiveAudioMicEvent> get micEvents;
  Future<bool> requestPermission();
  Future<void> start({
    int inputSampleRate = 16000,
    int outputSampleRate = 24000,
    bool speakerphone = true,
  });
  Future<void> playPcm(Uint8List data, {int sampleRate = 24000});
  Future<void> playAudioFile(Uint8List data, {String mimeType = 'audio/mpeg'});
  Future<void> clearPlayback();
  Future<void> setMuted(bool muted);
  Future<void> setSpeakerphone(bool enabled);
  Future<void> stop();

  /// iOS only: a local notification that leads back to the running call. Android shows
  /// its own for as long as the call lasts.
  Future<void> showCallNotification({
    required String title,
    required String body,
  });
  Future<void> cancelCallNotification();
  void dispose();
}

typedef AudioOutput = ({int id, String label});

abstract interface class AudioOutputRouter {
  Future<List<AudioOutput>> listOutputs();
  Future<bool> selectOutput(int id);
}

abstract interface class AudioVolumeController {
  Future<void> setOutputVolume(double volume);
}

class MethodChannelLiveAudioBridge
    implements LiveAudioBridge, AudioOutputRouter, AudioVolumeController {
  @override
  Future<void> setOutputVolume(double volume) async {
    await _methodChannel.invokeMethod<void>(
      'setOutputVolume',
      volume.clamp(0.0, 2.0),
    );
  }
  @override
  Future<List<AudioOutput>> listOutputs() async {
    final items = await _methodChannel.invokeListMethod<dynamic>('listOutputs');
    return [
      (id: 0, label: '자동 (미디어 출력)'),
      for (final item in items ?? [])
        (id: item['id'] as int, label: item['label'] as String),
    ];
  }

  @override
  Future<bool> selectOutput(int id) async =>
      await _methodChannel.invokeMethod<bool>('selectOutput', id) ?? false;

  MethodChannelLiveAudioBridge({
    MethodChannel? methodChannel,
    EventChannel? eventChannel,
  }) : _methodChannel = methodChannel ?? const MethodChannel(methodChannelName),
       _eventChannel = eventChannel ?? const EventChannel(eventChannelName);

  static const String methodChannelName =
      'com.kameshell.kame_mobile/live_audio';
  static const String eventChannelName =
      'com.kameshell.kame_mobile/live_audio_mic';

  final MethodChannel _methodChannel;
  final EventChannel _eventChannel;
  Stream<LiveAudioMicEvent>? _micStream;

  @override
  Stream<LiveAudioMicEvent> get micEvents {
    return _micStream ??= _eventChannel.receiveBroadcastStream().map((event) {
      if (event is Map) {
        final type = event['type']?.toString() ?? '';
        if (type == 'mic') {
          final rawPcm = event['pcm'];
          final pcm = rawPcm is Uint8List
              ? rawPcm
              : (rawPcm is List<int>
                    ? Uint8List.fromList(rawPcm)
                    : Uint8List(0));
          final rawLevel = event['level'];
          final level = rawLevel is num
              ? rawLevel.toDouble()
              : computePcm16Level(pcm);
          return LiveAudioMicEvent.mic(pcm: pcm, level: level);
        }
        if (type == 'control') {
          return LiveAudioMicEvent.control(event['action']?.toString() ?? '');
        }
        if (type == 'error') {
          return LiveAudioMicEvent.error(
            event['message']?.toString() ?? '오디오 오류가 발생했습니다.',
          );
        }
      }
      return LiveAudioMicEvent.error('알 수 없는 오디오 이벤트입니다.');
    });
  }

  @override
  Future<bool> requestPermission() async {
    final granted = await _methodChannel.invokeMethod<bool>(
      'requestPermission',
    );
    return granted ?? false;
  }

  @override
  Future<void> start({
    int inputSampleRate = 16000,
    int outputSampleRate = 24000,
    bool speakerphone = true,
  }) async {
    await _methodChannel.invokeMethod<void>('start', {
      'inputSampleRate': inputSampleRate,
      'outputSampleRate': outputSampleRate,
      'speakerphone': speakerphone,
    });
  }

  @override
  Future<void> playPcm(Uint8List data, {int sampleRate = 24000}) async {
    await _methodChannel.invokeMethod<void>('playPcm', {
      'data': data,
      'sampleRate': sampleRate,
    });
  }

  @override
  Future<void> playAudioFile(
    Uint8List data, {
    String mimeType = 'audio/mpeg',
  }) async {
    await _methodChannel.invokeMethod<void>('playAudioFile', {
      'data': data,
      'mimeType': mimeType,
    });
  }

  @override
  Future<void> clearPlayback() async {
    await _methodChannel.invokeMethod<void>('clearPlayback');
  }

  @override
  Future<void> setMuted(bool muted) async {
    await _methodChannel.invokeMethod<void>('setMuted', muted);
  }

  @override
  Future<void> setSpeakerphone(bool enabled) async {
    await _methodChannel.invokeMethod<void>('setSpeakerphone', enabled);
  }

  @override
  Future<void> stop() async {
    await _methodChannel.invokeMethod<void>('stop');
  }

  @override
  Future<void> showCallNotification({
    required String title,
    required String body,
  }) async {
    await _methodChannel.invokeMethod<void>('showCallNotification', {
      'title': title,
      'body': body,
    });
  }

  @override
  Future<void> cancelCallNotification() async {
    await _methodChannel.invokeMethod<void>('cancelCallNotification');
  }

  @override
  void dispose() {
    _micStream = null;
  }
}
