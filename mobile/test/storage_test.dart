import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/services/kame_api.dart';
import 'package:kame_mobile/services/storage.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  group('normalizeBaseUrl', () {
    test('trims whitespace, adds scheme, and removes trailing slashes', () {
      expect(normalizeBaseUrl(' 100.64.0.10:7878/ '), 'http://100.64.0.10:7878');
      expect(normalizeBaseUrl('https://kame.example.com///'), 'https://kame.example.com');
      expect(normalizeBaseUrl(''), '');
    });
  });

  group('parsePairingCode', () {
    test('parses valid kame://pair URI', () {
      final conn = parsePairingCode(
        'kame://pair?host=100.64.0.10:7878&name=turtleserver&os=linux&token=secret-123',
      );
      expect(conn.url, 'http://100.64.0.10:7878');
      expect(conn.token, 'secret-123');
      expect(conn.name, 'turtleserver');
      expect(conn.os, 'linux');
    });

    test('parses URI with https host and optional fields omitted', () {
      final conn = parsePairingCode(
        'kame://pair?host=https://hub.example.com:8443&token=tok',
      );
      expect(conn.url, 'https://hub.example.com:8443');
      expect(conn.token, 'tok');
      expect(conn.name, isNull);
    });

    test('rejects invalid pairing codes', () {
      expect(() => parsePairingCode(''), throwsFormatException);
      expect(() => parsePairingCode('http://127.0.0.1:7878'), throwsFormatException);
      expect(() => parsePairingCode('kame://pair?host=127.0.0.1:7878'), throwsFormatException);
      expect(() => parsePairingCode('kame://pair?token=abc'), throwsFormatException);
      expect(() => parsePairingCode('kame://pair?host=ssh://bad&token=abc'), throwsFormatException);
    });
  });

  group('PrefsAppStorage', () {
    test('saves and restores connection and all 7 notification prefs', () async {
      SharedPreferences.setMockInitialValues({});
      final storage = PrefsAppStorage();

      expect(await storage.loadConnection(), isNull);
      const connection = ServerConnection(
        url: 'http://100.64.0.10:7878',
        token: 'abc',
        name: 'turtleserver',
      );
      await storage.saveConnection(connection);
      expect(await storage.loadConnection(), connection);

      final defaults = await storage.loadNotificationPrefs();
      expect(defaults.toolApproval, isTrue);
      expect(defaults.replyDone, isTrue);
      expect(defaults.workerResult, isTrue);
      expect(defaults.nodeOffline, isTrue);
      expect(defaults.lowQuota, isTrue);
      expect(defaults.newMail, isFalse);
      expect(defaults.calendarReminder, isFalse);

      final updated = defaults.copyWith(lowQuota: false, newMail: true, calendarReminder: true);
      await storage.saveNotificationPrefs(updated);
      expect(await storage.loadNotificationPrefs(), updated);

      await storage.clearConnection();
      expect(await storage.loadConnection(), isNull);
    });
  });
}
