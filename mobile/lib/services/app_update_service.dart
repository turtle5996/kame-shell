import 'dart:io';

import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import '../models/app_update_models.dart';
import 'kame_api.dart';

typedef AppVersion = ({String name, int code});

class AppUpdateService {
  static const _channel = MethodChannel('com.kameshell.kame_mobile/update');

  static Future<AppVersion?> current() async {
    if (!Platform.isAndroid) return null;
    final data = await _channel.invokeMapMethod<String, dynamic>(
      'getAppVersion',
    );
    if (data == null) return null;
    return (
      name: data['versionName'] as String,
      code: data['versionCode'] as int,
    );
  }

  static Future<File?> download(
    KameApi api,
    AndroidUpdateInfo update,
    void Function(int, int) progress,
  ) async {
    if (!Platform.isAndroid) return null;
    final cache = await getTemporaryDirectory();
    final dir = await Directory(
      '${cache.path}/updates',
    ).create(recursive: true);
    final file = File('${dir.path}/${update.versionCode}.apk');
    await api.downloadAndroidApk(file, onProgress: progress);
    if (!await _verify(file, update)) {
      await file.delete();
      throw const FormatException('APK 검증 실패');
    }
    return file;
  }

  static Future<bool> _verify(File file, AndroidUpdateInfo update) async =>
      await file.length() == update.sizeBytes &&
      await _channel.invokeMethod<bool>('verifySha256', {
            'path': file.path,
            'expectedHex': update.sha256,
          }) ==
          true;

  static Future<bool> install(File file, AndroidUpdateInfo update) async {
    if (!Platform.isAndroid) return false;
    if (await _channel.invokeMethod<bool>('canRequestPackageInstalls') !=
        true) {
      await _channel.invokeMethod<void>('openUnknownSourcesSettings');
      return false;
    }
    if (!await _verify(file, update)) throw const FormatException('APK 검증 실패');
    await _channel.invokeMethod<void>('installApk', {'path': file.path});
    return true;
  }
}
