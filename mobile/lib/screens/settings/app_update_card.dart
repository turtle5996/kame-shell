import 'dart:io';

import 'package:flutter/material.dart';

import '../../models/app_update_models.dart';
import '../../services/app_update_service.dart';
import '../../services/kame_api.dart';
import '../../theme/kame_theme.dart';

class AppUpdateCard extends StatefulWidget {
  const AppUpdateCard({super.key, required this.api});
  final KameApi? api;

  @override
  State<AppUpdateCard> createState() => _AppUpdateCardState();
}

class _AppUpdateCardState extends State<AppUpdateCard> {
  AppVersion? _current;
  AndroidUpdateInfo? _update;
  File? _apk;
  bool _busy = false;
  double? _progress;
  String? _message;

  @override
  void initState() {
    super.initState();
    _run(() async => _current = await AppUpdateService.current());
  }

  Future<void> _run(Future<void> Function() action) async {
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      await action();
    } catch (e) {
      _apk = null;
      _message = e is FormatException
          ? '파일 검증에 실패했습니다. 다시 다운로드하세요.'
          : '업데이트 작업에 실패했습니다. 다시 시도하세요.';
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _progress = null;
        });
      }
    }
  }

  Future<void> _check() async {
    _apk = null;
    _update = null;
    final current = _current ??= await AppUpdateService.current();
    if (current == null) return;
    final latest = await widget.api!.getLatestAndroidUpdate();
    if (latest != null && latest.versionCode > current.code) {
      _update = latest;
    } else {
      _message = '사용 가능한 업데이트가 없습니다.';
    }
  }

  Future<void> _apply() async {
    final update = _update!;
    final apk = _apk;
    if (apk == null) {
      _progress = 0;
      _apk = await AppUpdateService.download(widget.api!, update, (
        received,
        total,
      ) {
        if (mounted) {
          setState(() => _progress = total > 0 ? received / total : null);
        }
      });
    } else if (!await AppUpdateService.install(apk, update)) {
      _message = '이 출처의 앱 설치를 허용한 뒤 다시 설치를 누르세요.';
    }
  }

  @override
  Widget build(BuildContext context) {
    final current = _current;
    final update = _update;
    final disabled = _busy || widget.api == null;
    return KameSectionCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('앱 업데이트', style: Theme.of(context).textTheme.titleMedium),
          if (current != null) Text('현재 버전 ${current.name} (${current.code})'),
          if (update != null) ...[
            Text(
              '새 버전 ${update.versionName} (${update.versionCode}) · ${(update.sizeBytes / 1048576).toStringAsFixed(1)} MB',
            ),
            if (update.notes.isNotEmpty) Text(update.notes),
          ],
          if (_busy) LinearProgressIndicator(value: _progress),
          if (_message != null) Text(_message!),
          Wrap(
            spacing: 8,
            children: [
              TextButton(
                onPressed: disabled ? null : () => _run(_check),
                child: const Text('업데이트 확인'),
              ),
              if (update != null)
                FilledButton(
                  onPressed: disabled ? null : () => _run(_apply),
                  child: Text(_apk == null ? '다운로드' : '설치'),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
