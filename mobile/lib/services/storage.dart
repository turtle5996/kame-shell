import 'dart:convert';
import 'dart:math';

import 'package:shared_preferences/shared_preferences.dart';

import '../models/models.dart';
import 'kame_api.dart';

/// Parses a `kame://pair?host=...&name=...&os=...&token=...` pairing code.
ServerConnection parsePairingCode(String raw) {
  final trimmed = raw.trim();
  final uri = Uri.tryParse(trimmed);
  if (uri == null || uri.scheme != 'kame' || uri.host != 'pair') {
    throw const FormatException(
      '페어링 코드 형식이 올바르지 않습니다. (kame://pair?host=...&token=...)',
    );
  }

  final host = (uri.queryParameters['host'] ?? '').trim();
  final token = (uri.queryParameters['token'] ?? '').trim();
  final name = (uri.queryParameters['name'] ?? '').trim();
  final os = (uri.queryParameters['os'] ?? '').trim();

  if (host.isEmpty) {
    throw const FormatException('페어링 코드에 서버 주소(host)가 없습니다.');
  }
  if (token.isEmpty) {
    throw const FormatException('페어링 코드에 토큰(token)이 없습니다.');
  }

  final normalizedUrl = normalizeBaseUrl(host);
  final parsedHost = Uri.tryParse(normalizedUrl);
  if (parsedHost == null ||
      (parsedHost.scheme != 'http' && parsedHost.scheme != 'https') ||
      parsedHost.host.isEmpty) {
    throw const FormatException('페어링 코드의 서버 주소가 올바르지 않습니다.');
  }

  return ServerConnection(
    url: normalizedUrl,
    token: token,
    name: name.isNotEmpty ? name : null,
    os: os.isNotEmpty ? os : null,
  );
}

abstract class AppStorage {
  Future<ServerConnection?> loadConnection();
  Future<void> saveConnection(ServerConnection connection);
  Future<void> clearConnection();
  Future<NotificationPrefs> loadNotificationPrefs();
  Future<void> saveNotificationPrefs(NotificationPrefs prefs);
}

class AudioPrefs {
  const AudioPrefs({
    this.micVolume = 1.0,
    this.voiceVolume = 1.0,
    this.musicVolume = 0.6,
    this.musicDucking = 'smart',
  });

  final double micVolume;
  final double voiceVolume;
  final double musicVolume;
  final String musicDucking;

  AudioPrefs copyWith({
    double? micVolume,
    double? voiceVolume,
    double? musicVolume,
    String? musicDucking,
  }) => AudioPrefs(
    micVolume: micVolume ?? this.micVolume,
    voiceVolume: voiceVolume ?? this.voiceVolume,
    musicVolume: musicVolume ?? this.musicVolume,
    musicDucking: musicDucking ?? this.musicDucking,
  );

  Map<String, dynamic> toJson() => {
    'micVolume': micVolume,
    'voiceVolume': voiceVolume,
    'musicVolume': musicVolume,
    'musicDucking': musicDucking,
  };

  factory AudioPrefs.fromJson(Map<String, dynamic> json) {
    double readDouble(String key, double fallback, double max) {
      final v = json[key];
      if (v is num && v.isFinite) return v.toDouble().clamp(0.0, max);
      return fallback;
    }

    final rawDuck = json['musicDucking'];
    final duck = rawDuck == 'ai_only' || rawDuck == 'off' ? rawDuck as String : 'smart';
    return AudioPrefs(
      micVolume: readDouble('micVolume', 1.0, 2.0),
      voiceVolume: readDouble('voiceVolume', 1.0, 2.0),
      musicVolume: readDouble('musicVolume', 0.6, 1.0),
      musicDucking: duck,
    );
  }
}

abstract interface class AudioPrefsStorage {
  Future<AudioPrefs> loadAudioPrefs();
  Future<void> saveAudioPrefs(AudioPrefs prefs);
}

class PrefsAppStorage implements AppStorage, AudioPrefsStorage {
  PrefsAppStorage([SharedPreferences? prefs]) : _prefs = prefs;

  static const String connectionKey = 'kame.server_connection';
  static const String notificationPrefsKey = 'kame.notification_prefs';
  static const String audioPrefsKey = 'kame.audio_prefs';

  SharedPreferences? _prefs;

  Future<SharedPreferences> _instance() async =>
      _prefs ??= await SharedPreferences.getInstance();

  Future<String> deviceId() async {
    final prefs = await _instance();
    const key = 'kame.push_device_id';
    final saved = prefs.getString(key);
    if (saved != null) return saved;
    final random = Random.secure();
    final id = base64UrlEncode(List.generate(18, (_) => random.nextInt(256)));
    await prefs.setString(key, id);
    return id;
  }

  @override
  Future<ServerConnection?> loadConnection() async {
    final prefs = await _instance();
    final raw = prefs.getString(connectionKey);
    if (raw == null || raw.isEmpty) return null;
    try {
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        final connection = ServerConnection.fromJson(decoded);
        return connection.isConfigured ? connection : null;
      }
      if (decoded is Map) {
        final connection = ServerConnection.fromJson(
          Map<String, dynamic>.from(decoded),
        );
        return connection.isConfigured ? connection : null;
      }
    } catch (_) {
      return null;
    }
    return null;
  }

  @override
  Future<void> saveConnection(ServerConnection connection) async {
    final prefs = await _instance();
    await prefs.setString(connectionKey, jsonEncode(connection.toJson()));
  }

  @override
  Future<void> clearConnection() async {
    final prefs = await _instance();
    await prefs.remove(connectionKey);
  }

  @override
  Future<NotificationPrefs> loadNotificationPrefs() async {
    final prefs = await _instance();
    final raw = prefs.getString(notificationPrefsKey);
    if (raw == null || raw.isEmpty) return const NotificationPrefs();
    try {
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        return NotificationPrefs.fromJson(decoded);
      }
      if (decoded is Map) {
        return NotificationPrefs.fromJson(Map<String, dynamic>.from(decoded));
      }
    } catch (_) {
      return const NotificationPrefs();
    }
    return const NotificationPrefs();
  }

  @override
  Future<void> saveNotificationPrefs(NotificationPrefs prefsValue) async {
    final prefs = await _instance();
    await prefs.setString(
      notificationPrefsKey,
      jsonEncode(prefsValue.toJson()),
    );
  }

  @override
  Future<AudioPrefs> loadAudioPrefs() async {
    final prefs = await _instance();
    final raw = prefs.getString(audioPrefsKey);
    if (raw == null || raw.isEmpty) return const AudioPrefs();
    try {
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) return AudioPrefs.fromJson(decoded);
      if (decoded is Map) {
        return AudioPrefs.fromJson(Map<String, dynamic>.from(decoded));
      }
    } catch (_) {
      return const AudioPrefs();
    }
    return const AudioPrefs();
  }

  @override
  Future<void> saveAudioPrefs(AudioPrefs prefsValue) async {
    final prefs = await _instance();
    await prefs.setString(audioPrefsKey, jsonEncode(prefsValue.toJson()));
  }
}
