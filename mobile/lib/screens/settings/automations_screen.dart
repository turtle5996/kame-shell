import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';

String _formatDateTime(String? raw) {
  if (raw == null || raw.isEmpty) return '-';
  final dt = DateTime.tryParse(raw)?.toLocal();
  if (dt == null) return raw;
  final m = dt.month.toString().padLeft(2, '0');
  final d = dt.day.toString().padLeft(2, '0');
  final hh = dt.hour.toString().padLeft(2, '0');
  final mm = dt.minute.toString().padLeft(2, '0');
  return '$m/$d $hh:$mm';
}

String _triggerLabel(Automation a) {
  final sched = a.schedule?.trim();
  if (sched != null && sched.isNotEmpty) return sched;
  return switch (a.triggerType) {
    'once' => '1회 실행',
    'webhook' => '웹훅',
    _ => a.triggerType,
  };
}

String _runStatusLabel(String status) => switch (status) {
  'running' => '실행 중',
  'done' => '완료',
  'failed' => '실패',
  _ => status,
};

Color _runStatusColor(String status) => switch (status) {
  'running' => KameColors.warn,
  'done' => KameColors.shell,
  'failed' => KameColors.danger,
  _ => KameColors.muted,
};

class AutomationsScreen extends StatefulWidget {
  const AutomationsScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<AutomationsScreen> createState() => _AutomationsScreenState();
}

class _AutomationsScreenState extends State<AutomationsScreen> {
  final Set<String> _busyIds = {};

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (widget.controller.isConfigured) {
        unawaited(widget.controller.refreshAutomations());
      }
    });
  }

  Future<void> _toggle(Automation automation, bool enabled) async {
    setState(() => _busyIds.add(automation.id));
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.updateAutomation(
        automation.id,
        enabled: enabled,
      );
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '변경 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _busyIds.remove(automation.id));
    }
  }

  Future<void> _runNow(Automation automation) async {
    setState(() => _busyIds.add(automation.id));
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.runAutomation(automation.id);
      messenger.showSnackBar(
        SnackBar(content: Text('"${automation.name}" 실행을 시작했습니다.')),
      );
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '실행 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _busyIds.remove(automation.id));
    }
  }

  Future<void> _delete(Automation automation) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: KameColors.panel,
        title: const Text('자동화 삭제'),
        content: Text('"${automation.name}" 자동화를 삭제할까요? 이 작업은 되돌릴 수 없습니다.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('취소'),
          ),
          FilledButton(
            key: const Key('automation.delete.confirm'),
            style: FilledButton.styleFrom(
              backgroundColor: KameColors.danger,
              foregroundColor: KameColors.ink,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('삭제'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;

    setState(() => _busyIds.add(automation.id));
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.deleteAutomation(automation.id);
      messenger.showSnackBar(
        SnackBar(content: Text('"${automation.name}" 자동화를 삭제했습니다.')),
      );
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '삭제 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _busyIds.remove(automation.id));
    }
  }

  void _openDetail(Automation automation) {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _AutomationDetailSheet(
        controller: widget.controller,
        automation: automation,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final connected = widget.controller.isConfigured;
        final items = widget.controller.automations;
        final loading = widget.controller.automationsLoading;
        final error = widget.controller.automationsError;

        return Scaffold(
          appBar: AppBar(
            title: const Text(
              '자동화',
              style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600),
            ),
            centerTitle: true,
            actions: [
              if (connected)
                IconButton(
                  tooltip: '새로고침',
                  icon: const Icon(Icons.refresh, color: KameColors.muted),
                  onPressed: widget.controller.refreshAutomations,
                ),
            ],
          ),
          body: !connected
              ? const Center(
                  child: Text(
                    '서버를 먼저 연결해 주세요.',
                    style: TextStyle(color: KameColors.muted, fontSize: 13.5),
                  ),
                )
              : RefreshIndicator(
                  color: KameColors.shell,
                  backgroundColor: KameColors.raised,
                  onRefresh: widget.controller.refreshAutomations,
                  child: loading && items.isEmpty
                      ? const Center(
                          child: CircularProgressIndicator(
                            color: KameColors.shell,
                          ),
                        )
                      : LayoutBuilder(
                          builder: (context, constraints) {
                            final extra = constraints.maxWidth > 680
                                ? (constraints.maxWidth - 680) / 2
                                : 0.0;
                            return ListView(
                              keyboardDismissBehavior:
                                  ScrollViewKeyboardDismissBehavior.onDrag,
                              physics: const AlwaysScrollableScrollPhysics(),
                              padding: EdgeInsets.fromLTRB(
                                14 + extra,
                                8,
                                14 + extra,
                                24,
                              ),
                              children: [
                            if (error != null && error.isNotEmpty) ...[
                              Container(
                                margin: const EdgeInsets.only(bottom: 10),
                                padding: const EdgeInsets.all(11),
                                decoration: BoxDecoration(
                                  color: KameColors.danger.withValues(
                                    alpha: 0.14,
                                  ),
                                  borderRadius: BorderRadius.circular(10),
                                ),
                                child: Text(
                                  error,
                                  style: const TextStyle(
                                    color: KameColors.danger,
                                    fontSize: 12.5,
                                  ),
                                ),
                              ),
                            ],
                            if (items.isEmpty)
                              const KameSectionCard(
                                padding: EdgeInsets.all(22),
                                child: Column(
                                  children: [
                                    Icon(
                                      Icons.schedule_outlined,
                                      size: 32,
                                      color: KameColors.muted,
                                    ),
                                    SizedBox(height: 10),
                                    Text(
                                      '등록된 자동화가 없습니다',
                                      style: TextStyle(
                                        fontSize: 15,
                                        fontWeight: FontWeight.w600,
                                      ),
                                    ),
                                  ],
                                ),
                              )
                            else
                              for (final item in items)
                                _AutomationCard(
                                  automation: item,
                                  nodeName:
                                      widget.controller
                                          .nodeById(item.nodeId)
                                          ?.name ??
                                      item.nodeId,
                                  aiName:
                                      widget.controller
                                          .profileById(item.aiProfileId)
                                          ?.name ??
                                      item.aiProfileId,
                                  busy: _busyIds.contains(item.id),
                                  onTap: () => _openDetail(item),
                                  onToggle: (v) => _toggle(item, v),
                                  onRunNow: () => _runNow(item),
                                  onDelete: () => _delete(item),
                                ),
                          ],
                        );
                          },
                        ),
                ),
        );
      },
    );
  }
}

class _AutomationCard extends StatelessWidget {
  const _AutomationCard({
    required this.automation,
    required this.nodeName,
    required this.aiName,
    required this.busy,
    required this.onTap,
    required this.onToggle,
    required this.onRunNow,
    required this.onDelete,
  });

  final Automation automation;
  final String nodeName;
  final String aiName;
  final bool busy;
  final VoidCallback onTap;
  final ValueChanged<bool> onToggle;
  final VoidCallback onRunNow;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      decoration: BoxDecoration(
        color: KameColors.raised,
        borderRadius: BorderRadius.circular(13),
      ),
      child: InkWell(
        key: Key('automation.item.${automation.id}'),
        borderRadius: BorderRadius.circular(13),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 12, 10, 10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          automation.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: KameColors.text,
                            fontSize: 15,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          '${_triggerLabel(automation)} · $aiName ($nodeName)',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: KameColors.muted,
                            fontSize: 12,
                          ),
                        ),
                      ],
                    ),
                  ),
                  Switch(
                    key: Key('automation.toggle.${automation.id}'),
                    value: automation.enabled,
                    onChanged: busy ? null : onToggle,
                  ),
                ],
              ),
              const SizedBox(height: 6),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      automation.nextRunAt != null
                          ? '다음 실행: ${_formatDateTime(automation.nextRunAt)}'
                          : (automation.lastRunAt != null
                              ? '최근 실행: ${_formatDateTime(automation.lastRunAt)}'
                              : '실행 기록 없음'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        color: KameColors.subtleText,
                        fontSize: 11.5,
                      ),
                    ),
                  ),
                  const SizedBox(width: 4),
                  TextButton.icon(
                    key: Key('automation.run.${automation.id}'),
                    onPressed: busy ? null : onRunNow,
                    icon: const Icon(Icons.play_arrow_rounded, size: 17),
                    label: const Text('지금 실행'),
                    style: TextButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      minimumSize: Size.zero,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 6,
                        vertical: 6,
                      ),
                    ),
                  ),
                  IconButton(
                    key: Key('automation.delete.${automation.id}'),
                    tooltip: '삭제',
                    visualDensity: VisualDensity.compact,
                    constraints: const BoxConstraints(
                      minWidth: 32,
                      minHeight: 32,
                    ),
                    padding: const EdgeInsets.all(6),
                    onPressed: busy ? null : onDelete,
                    icon: const Icon(
                      Icons.delete_outline,
                      size: 18,
                      color: KameColors.danger,
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _AutomationDetailSheet extends StatefulWidget {
  const _AutomationDetailSheet({
    required this.controller,
    required this.automation,
  });

  final AppController controller;
  final Automation automation;

  @override
  State<_AutomationDetailSheet> createState() => _AutomationDetailSheetState();
}

class _AutomationDetailSheetState extends State<_AutomationDetailSheet> {
  List<AutomationRun> _runs = const [];
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_loadRuns());
  }

  Future<void> _loadRuns() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final runs = await widget.controller.listAutomationRuns(
        widget.automation.id,
      );
      if (mounted) setState(() => _runs = runs);
    } catch (e) {
      if (mounted) {
        setState(() => _error = e is ApiException ? e.message : e.toString());
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final a = widget.automation;
    final maxHeight = MediaQuery.sizeOf(context).height * 0.82;
    final bottomInset = MediaQuery.viewInsetsOf(context).bottom;

    return Padding(
      padding: EdgeInsets.only(bottom: bottomInset),
      child: SafeArea(
        top: false,
        child: ConstrainedBox(
          constraints: BoxConstraints(maxHeight: maxHeight),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 20),
            child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              a.name,
              style: const TextStyle(
                color: KameColors.text,
                fontSize: 17,
                fontWeight: FontWeight.w700,
              ),
            ),
            const SizedBox(height: 12),
            Flexible(
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    KameSectionCard(
                      child: Column(
                        children: [
                          KameKeyValueRow(
                            label: '상태',
                            value: a.enabled ? '활성' : '비활성',
                            valueColor:
                                a.enabled ? KameColors.shell : KameColors.muted,
                          ),
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: '스케줄',
                            value: _triggerLabel(a),
                          ),
                          if (a.timezone != null && a.timezone!.isNotEmpty) ...[
                            const SizedBox(height: 6),
                            KameKeyValueRow(
                              label: '시간대',
                              value: a.timezone!,
                            ),
                          ],
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: 'Discord 알림',
                            value: a.notifyDiscord ? '켜짐' : '꺼짐',
                          ),
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: '최근 실행',
                            value: _formatDateTime(a.lastRunAt),
                          ),
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: '다음 실행',
                            value: _formatDateTime(a.nextRunAt),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 12),
                    const Text(
                      '프롬프트',
                      style: TextStyle(
                        color: KameColors.text,
                        fontSize: 13.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Container(
                      padding: const EdgeInsets.all(11),
                      decoration: BoxDecoration(
                        color: KameColors.ink,
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(color: KameColors.line),
                      ),
                      child: SelectableText(
                        a.prompt,
                        style: const TextStyle(
                          color: KameColors.text,
                          fontSize: 13,
                          height: 1.4,
                        ),
                      ),
                    ),
                    const SizedBox(height: 14),
                    const Text(
                      '최근 실행 기록',
                      style: TextStyle(
                        color: KameColors.text,
                        fontSize: 13.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 6),
                    if (_loading)
                      const Padding(
                        padding: EdgeInsets.symmetric(vertical: 16),
                        child: Center(
                          child: CircularProgressIndicator(
                            strokeWidth: 2,
                            color: KameColors.shell,
                          ),
                        ),
                      )
                    else if (_error != null)
                      Text(
                        _error!,
                        style: const TextStyle(
                          color: KameColors.danger,
                          fontSize: 12.5,
                        ),
                      )
                    else if (_runs.isEmpty)
                      const Padding(
                        padding: EdgeInsets.symmetric(vertical: 10),
                        child: Text(
                          '실행 기록이 없습니다.',
                          style: TextStyle(
                            color: KameColors.muted,
                            fontSize: 12.5,
                          ),
                        ),
                      )
                    else
                      for (final run in _runs)
                        Container(
                          margin: const EdgeInsets.only(bottom: 8),
                          padding: const EdgeInsets.all(10),
                          decoration: BoxDecoration(
                            color: KameColors.raised,
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                mainAxisAlignment:
                                    MainAxisAlignment.spaceBetween,
                                children: [
                                  Text(
                                    _runStatusLabel(run.status),
                                    style: TextStyle(
                                      color: _runStatusColor(run.status),
                                      fontSize: 12,
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                  Text(
                                    _formatDateTime(run.startedAt),
                                    style: const TextStyle(
                                      color: KameColors.muted,
                                      fontSize: 11.5,
                                    ),
                                  ),
                                ],
                              ),
                              if (run.outputSummary != null &&
                                  run.outputSummary!.trim().isNotEmpty) ...[
                                const SizedBox(height: 4),
                                Text(
                                  run.outputSummary!,
                                  style: const TextStyle(
                                    color: KameColors.subtleText,
                                    fontSize: 12.5,
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            OutlinedButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('닫기'),
            ),
          ],
        ),
      ),
      ),
      ),
    );
  }
}
