import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../services/kame_ws.dart';
import '../../services/storage.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'app_update_card.dart';
import 'automations_screen.dart';
import 'failover_screen.dart';
import 'notification_settings_screen.dart';

class SettingsScreen extends StatefulWidget {
  const SettingsScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  final TextEditingController _urlController = TextEditingController();
  final TextEditingController _tokenController = TextEditingController();
  final TextEditingController _pairController = TextEditingController();

  bool _testing = false;
  bool _saving = false;
  bool _showManual = false;
  String? _statusMessage;
  bool _statusOk = false;

  @override
  void initState() {
    super.initState();
    final conn = widget.controller.connection;
    if (conn != null) {
      _urlController.text = conn.url;
      _tokenController.text = conn.token;
    }
  }

  @override
  void dispose() {
    _urlController.dispose();
    _tokenController.dispose();
    _pairController.dispose();
    super.dispose();
  }

  ServerConnection _draftConnection() => ServerConnection(
    url: normalizeBaseUrl(_urlController.text),
    token: _tokenController.text.trim(),
  );

  Future<void> _connectWithPairingCode(String raw) async {
    final ServerConnection parsed;
    try {
      parsed = parsePairingCode(raw);
    } on FormatException catch (e) {
      setState(() {
        _statusOk = false;
        _statusMessage = e.message;
      });
      return;
    }

    setState(() {
      _urlController.text = parsed.url;
      _tokenController.text = parsed.token;
      _saving = true;
      _statusMessage = null;
    });

    try {
      await widget.controller.saveConnection(parsed);
      if (!mounted) return;
      final err = widget.controller.error;
      final serverName =
          widget.controller.ownNode?.name ?? parsed.name ?? '서버';
      setState(() {
        _saving = false;
        if (err == null) {
          _pairController.clear();
          _statusOk = true;
          _statusMessage = '$serverName에 연결했습니다.';
        } else {
          _statusOk = false;
          _statusMessage = '설정은 저장했지만 $err';
        }
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _statusOk = false;
        _statusMessage = e is ApiException ? '연결 실패: ${e.message}' : '연결 실패';
      });
    }
  }

  Future<void> _pasteAndConnectPairingCode() async {
    final data = await Clipboard.getData('text/plain');
    final text = (data?.text ?? '').trim();
    if (text.isEmpty) {
      setState(() {
        _statusOk = false;
        _statusMessage = '클립보드에 페어링 코드가 없습니다.';
      });
      return;
    }
    _pairController.text = text;
    await _connectWithPairingCode(text);
  }

  Future<void> _testConnection() async {
    final candidate = _showManual
        ? _draftConnection()
        : (widget.controller.connection ?? _draftConnection());
    setState(() {
      _testing = true;
      _statusMessage = null;
    });
    final result = await widget.controller.testConnection(candidate);
    if (!mounted) return;
    setState(() {
      _testing = false;
      _statusOk = result.ok;
      _statusMessage = result.message;
    });
  }

  Future<void> _saveManualConnection() async {
    final draft = _draftConnection();
    if (!draft.isConfigured) {
      setState(() {
        _statusOk = false;
        _statusMessage = '서버 주소와 서버 접속 토큰을 모두 입력해 주세요.';
      });
      return;
    }
    setState(() {
      _saving = true;
      _statusMessage = null;
    });
    try {
      await widget.controller.saveConnection(draft);
      if (!mounted) return;
      final err = widget.controller.error;
      setState(() {
        _saving = false;
        if (err == null) {
          _statusOk = true;
          _statusMessage = '연결 정보를 저장했습니다.';
        } else {
          _statusOk = false;
          _statusMessage = '설정은 저장했지만 $err';
        }
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _statusOk = false;
        _statusMessage = e is ApiException ? '저장 실패: ${e.message}' : '저장 실패';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final conn = widget.controller.connection;
        final prefs = widget.controller.notificationPrefs;
        final enabledCount = [
          prefs.toolApproval,
          prefs.replyDone,
          prefs.workerResult,
          prefs.nodeOffline,
          prefs.lowQuota,
          prefs.newMail,
          prefs.calendarReminder,
        ].where((v) => v).length;

        return Scaffold(
          appBar: AppBar(title: const Text('설정')),
          body: LayoutBuilder(
            builder: (context, constraints) {
              final extra = constraints.maxWidth > 680
                  ? (constraints.maxWidth - 680) / 2
                  : 0.0;
              return ListView(
                keyboardDismissBehavior:
                    ScrollViewKeyboardDismissBehavior.onDrag,
                padding: EdgeInsets.fromLTRB(14 + extra, 4, 14 + extra, 24),
                children: [
              KameSectionCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text(
                      '서버 연결',
                      style: TextStyle(
                        color: KameColors.text,
                        fontSize: 15,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 4),
                    const Text(
                      '데스크톱 페어링 코드 하나로 주소와 서버 인증을 한 번에 연결합니다.',
                      style: TextStyle(
                        color: KameColors.muted,
                        fontSize: 12.5,
                      ),
                    ),
                    if (conn != null && conn.isConfigured) ...[
                      const SizedBox(height: 10),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 8,
                        ),
                        decoration: BoxDecoration(
                          color: KameColors.panel,
                          borderRadius: BorderRadius.circular(10),
                          border: Border.all(color: KameColors.line),
                        ),
                        child: Row(
                          children: [
                            Container(
                              width: 8,
                              height: 8,
                              decoration: BoxDecoration(
                                color: widget.controller.linkState == WsLinkState.online
                                    ? KameColors.shell
                                    : KameColors.danger,
                                shape: BoxShape.circle,
                              ),
                            ),
                            const SizedBox(width: 8),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    widget.controller.ownNode?.name ??
                                        conn.name ??
                                        '연결된 서버',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                      color: KameColors.text,
                                      fontSize: 13,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  Text(
                                    '${widget.controller.linkLabel} · ${conn.url}',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                      color: KameColors.muted,
                                      fontSize: 11.5,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            TextButton(
                              onPressed: _testing ? null : _testConnection,
                              style: TextButton.styleFrom(
                                visualDensity: VisualDensity.compact,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8,
                                ),
                              ),
                              child: _testing
                                  ? const SizedBox(
                                      width: 14,
                                      height: 14,
                                      child: CircularProgressIndicator(
                                        strokeWidth: 2,
                                        color: KameColors.text,
                                      ),
                                    )
                                  : const Text('연결 확인'),
                            ),
                          ],
                        ),
                      ),
                      TextButton.icon(
                        onPressed: () => Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => FailoverScreen(
                              controller: widget.controller,
                            ),
                          ),
                        ),
                        icon: const Icon(Icons.swap_vert),
                        label: Text('자동 서버 전환 · ${conn.servers.length}대'),
                      ),
                    ],
                    const SizedBox(height: 12),
                    TextField(
                      key: const Key('settings.pair_field'),
                      controller: _pairController,
                      autocorrect: false,
                      textInputAction: TextInputAction.done,
                      onSubmitted: (value) {
                        if (!_saving && value.trim().isNotEmpty) {
                          _connectWithPairingCode(value);
                        }
                      },
                      decoration: const InputDecoration(
                        labelText: '페어링 코드',
                        hintText: 'kame://pair?host=...&token=...',
                      ),
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        Expanded(
                          child: OutlinedButton.icon(
                            onPressed: _saving
                                ? null
                                : _pasteAndConnectPairingCode,
                            icon: const Icon(Icons.content_paste, size: 16),
                            label: const FittedBox(
                              fit: BoxFit.scaleDown,
                              child: Text('붙여넣고 연결'),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: FilledButton(
                            key: const Key('settings.pair_connect_button'),
                            onPressed: _saving
                                ? null
                                : () {
                                    if (_pairController.text
                                        .trim()
                                        .isNotEmpty) {
                                      _connectWithPairingCode(
                                        _pairController.text,
                                      );
                                    } else {
                                      _pasteAndConnectPairingCode();
                                    }
                                  },
                            child: _saving
                                ? const SizedBox(
                                    width: 15,
                                    height: 15,
                                    child: CircularProgressIndicator(
                                      strokeWidth: 2,
                                      color: Colors.white,
                                    ),
                                  )
                                : const Text('연결'),
                          ),
                        ),
                      ],
                    ),
                    if (_statusMessage != null) ...[
                      const SizedBox(height: 8),
                      Text(
                        _statusMessage!,
                        style: TextStyle(
                          color: _statusOk
                              ? KameColors.shell
                              : KameColors.danger,
                          fontSize: 12.5,
                        ),
                      ),
                    ],
                    const SizedBox(height: 8),
                    InkWell(
                      key: const Key('settings.manual_toggle'),
                      borderRadius: BorderRadius.circular(8),
                      onTap: () {
                        setState(() {
                          _showManual = !_showManual;
                          if (_showManual && conn != null) {
                            _urlController.text = conn.url;
                            _tokenController.text = conn.token;
                          }
                        });
                      },
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 6),
                        child: Row(
                          children: [
                            const Expanded(
                              child: Text(
                                '주소·토큰 직접 입력',
                                style: TextStyle(
                                  color: KameColors.muted,
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                            ),
                            Icon(
                              _showManual
                                  ? Icons.expand_less
                                  : Icons.expand_more,
                              color: KameColors.muted,
                              size: 18,
                            ),
                          ],
                        ),
                      ),
                    ),
                    if (_showManual) ...[
                      const SizedBox(height: 8),
                      TextField(
                        key: const Key('settings.url_field'),
                        controller: _urlController,
                        keyboardType: TextInputType.url,
                        autocorrect: false,
                        decoration: const InputDecoration(
                          labelText: '서버 주소',
                          hintText: 'http://100.64.0.10:7878',
                        ),
                      ),
                      const SizedBox(height: 10),
                      TextField(
                        key: const Key('settings.token_field'),
                        controller: _tokenController,
                        autocorrect: false,
                        obscureText: true,
                        decoration: const InputDecoration(
                          labelText: '서버 접속 토큰',
                          hintText: '페어링 코드에 포함된 서버 인증 비밀번호',
                        ),
                      ),
                      const SizedBox(height: 12),
                      Row(
                        children: [
                          Expanded(
                            child: OutlinedButton(
                              onPressed: _testing ? null : _testConnection,
                              child: _testing
                                  ? const SizedBox(
                                      width: 15,
                                      height: 15,
                                      child: CircularProgressIndicator(
                                        strokeWidth: 2,
                                        color: KameColors.text,
                                      ),
                                    )
                                  : const Text('연결 테스트'),
                            ),
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: FilledButton(
                              onPressed:
                                  _saving ? null : _saveManualConnection,
                              child: _saving
                                  ? const SizedBox(
                                      width: 15,
                                      height: 15,
                                      child: CircularProgressIndicator(
                                        strokeWidth: 2,
                                        color: Colors.white,
                                      ),
                                    )
                                  : const Text('저장'),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ],
                ),
              ),
              const SizedBox(height: 12),
              if (Platform.isAndroid) ...[
                AppUpdateCard(api: widget.controller.api),
                const SizedBox(height: 12),
              ],
              KameSectionCard(
                padding: EdgeInsets.zero,
                child: InkWell(
                  borderRadius: BorderRadius.circular(13),
                  onTap: () {
                    Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => NotificationSettingsScreen(
                          controller: widget.controller,
                        ),
                      ),
                    );
                  },
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 14,
                    ),
                    child: Row(
                      children: [
                        const Icon(
                          Icons.notifications_none,
                          color: KameColors.shell,
                          size: 20,
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              const Text(
                                '알림',
                                style: TextStyle(
                                  color: KameColors.text,
                                  fontSize: 15,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              const SizedBox(height: 2),
                              Text(
                                '7개 항목 중 $enabledCount개 켜짐',
                                style: const TextStyle(
                                  color: KameColors.muted,
                                  fontSize: 12,
                                ),
                              ),
                            ],
                          ),
                        ),
                        const Icon(
                          Icons.chevron_right,
                          color: KameColors.muted,
                          size: 20,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              KameSectionCard(
                padding: EdgeInsets.zero,
                child: InkWell(
                  key: const Key('settings.automations_row'),
                  borderRadius: BorderRadius.circular(13),
                  onTap: () {
                    Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => AutomationsScreen(
                          controller: widget.controller,
                        ),
                      ),
                    );
                  },
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 14,
                    ),
                    child: Row(
                      children: [
                        const Icon(
                          Icons.schedule_outlined,
                          color: KameColors.shell,
                          size: 20,
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              const Text(
                                '자동화',
                                style: TextStyle(
                                  color: KameColors.text,
                                  fontSize: 15,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              const SizedBox(height: 2),
                              Text(
                                widget.controller.automations.isEmpty
                                    ? '예약 작업 및 실행 기록 관리'
                                    : '${widget.controller.automations.where((a) => a.enabled).length}개 활성 / 총 ${widget.controller.automations.length}개',
                                style: const TextStyle(
                                  color: KameColors.muted,
                                  fontSize: 12,
                                ),
                              ),
                            ],
                          ),
                        ),
                        const Icon(
                          Icons.chevron_right,
                          color: KameColors.muted,
                          size: 20,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              if (widget.controller.isConfigured) ...[
                const SizedBox(height: 12),
                KameSectionCard(
                  child: Column(
                    children: [
                      KameKeyValueRow(
                        label: '연결된 호스트',
                        value: widget.controller.ownNode?.name ?? '-',
                      ),
                      const SizedBox(height: 8),
                      KameKeyValueRow(
                        label: '버전',
                        value: widget.controller.hubVersion ?? '-',
                      ),
                    ],
                  ),
                ),
              ],
            ],
          );
            },
          ),
        );
      },
    );
  }
}
