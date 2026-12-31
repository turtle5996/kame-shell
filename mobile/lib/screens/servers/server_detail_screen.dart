import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import '../chat/session_chat_screen.dart';

class ServerDetailScreen extends StatelessWidget {
  const ServerDetailScreen({
    super.key,
    required this.controller,
    required this.nodeId,
    required this.fallbackNode,
  });

  final AppController controller;
  final String nodeId;
  final Node fallbackNode;

  Node _currentNode() {
    for (final node in controller.nodes) {
      if (node.id == nodeId) return node;
    }
    return fallbackNode;
  }

  String _elapsedLabel(String startedAt) {
    final parsed = DateTime.tryParse(startedAt);
    if (parsed == null) return '';
    final diff = DateTime.now().difference(parsed.toLocal());
    if (diff.inMinutes < 1) return '방금 시작';
    if (diff.inHours < 1) return '${diff.inMinutes}분째';
    return '${diff.inHours}시간째';
  }

  void _openWorkerDetail(BuildContext context, Worker worker) {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _WorkerDetailSheet(
        controller: controller,
        initialWorker: worker,
      ),
    );
  }

  Future<void> _ping(BuildContext context, Node node) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final result = await controller.pingNode(node.id);
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            result.ok
                ? '${node.name} 응답 정상 (${result.latencyMs}ms)'
                : '${node.name} 응답 실패: ${result.message}',
            style: TextStyle(
              color: result.ok ? KameColors.text : KameColors.danger,
            ),
          ),
        ),
      );
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '연결 테스트 실패: $e',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final node = _currentNode();
        final ping = controller.pingForNode(node.id);
        final pinging = controller.isPingingNode(node.id);
        final runningWorkers = controller.runningWorkersForNode(node.id);
        final recentWorkers = controller.recentFinishedWorkersForNode(node.id);
        final projects =
            controller.projects.where((p) => p.nodeId == node.id).toList();
        final canChat = node.isOnline ||
            controller.serverMainSessionForNode(node.id) != null;
        final version = node.version ??
            (node.id == controller.ownNode?.id ? controller.hubVersion : null);

        return Scaffold(
          appBar: AppBar(
            title: Text(
              node.name,
              style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600),
            ),
            centerTitle: true,
          ),
          body: LayoutBuilder(
            builder: (context, constraints) {
              final extra = constraints.maxWidth > 680
                  ? (constraints.maxWidth - 680) / 2
                  : 0.0;
              return ListView(
                keyboardDismissBehavior:
                    ScrollViewKeyboardDismissBehavior.onDrag,
                padding: EdgeInsets.fromLTRB(14 + extra, 6, 14 + extra, 24),
                children: [
              if (canChat) ...[
                FilledButton.icon(
                  key: const Key('server.detail.main_chat'),
                  style: FilledButton.styleFrom(
                    minimumSize: const Size.fromHeight(44),
                  ),
                  icon: const Icon(Icons.chat_bubble_outline, size: 18),
                  label: const Text('서버 메인 채팅'),
                  onPressed: () => openMainChat(
                    context,
                    controller,
                    () => controller.openOrCreateServerChat(node),
                  ),
                ),
                const SizedBox(height: 12),
              ],
              KameSectionCard(
                child: Column(
                  children: [
                    KameKeyValueRow(
                      label: '상태',
                      value: node.isOnline ? '연결됨' : '꺼짐',
                      valueColor:
                          node.isOnline ? KameColors.shell : KameColors.muted,
                    ),
                    const SizedBox(height: 8),
                    KameKeyValueRow(
                      label: '응답 시간',
                      value: ping != null ? '${ping.latencyMs}ms' : '-',
                    ),
                    const SizedBox(height: 8),
                    KameKeyValueRow(
                      label: '버전',
                      value: (version != null && version.isNotEmpty)
                          ? version
                          : '-',
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              KameSectionCard(
                child: node.hasResourceMetrics
                    ? Column(
                        children: [
                          if (node.cpuPercent != null)
                            _MetricBar(label: 'CPU', percent: node.cpuPercent!),
                          if (node.memoryPercent != null)
                            _MetricBar(
                              label: '메모리',
                              percent: node.memoryPercent!,
                              topSpacing: node.cpuPercent != null ? 10 : 0,
                            ),
                          if (node.diskPercent != null)
                            _MetricBar(
                              label: '디스크',
                              percent: node.diskPercent!,
                              topSpacing: (node.cpuPercent != null ||
                                      node.memoryPercent != null)
                                  ? 10
                                  : 0,
                            ),
                        ],
                      )
                    : const Row(
                        children: [
                          Icon(
                            Icons.analytics_outlined,
                            color: KameColors.muted,
                            size: 18,
                          ),
                          SizedBox(width: 8),
                          Text(
                            '서버 지표 준비 중',
                            style: TextStyle(
                              color: KameColors.muted,
                              fontSize: 13,
                            ),
                          ),
                        ],
                      ),
              ),
              const SizedBox(height: 16),
              const Text(
                '실행 중인 작업',
                style: TextStyle(
                  color: KameColors.text,
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 6),
              if (runningWorkers.isEmpty)
                Container(
                  padding: const EdgeInsets.symmetric(vertical: 14),
                  decoration: const BoxDecoration(
                    border: Border(bottom: BorderSide(color: KameColors.line)),
                  ),
                  child: const Text(
                    '실행 중인 작업이 없습니다.',
                    style: TextStyle(color: KameColors.muted, fontSize: 13),
                  ),
                )
              else
                for (final worker in runningWorkers)
                  _WorkerRow(
                    worker: worker,
                    aiName: controller.profileById(worker.aiProfileId)?.name ??
                        worker.aiProfileId,
                    elapsed: _elapsedLabel(worker.startedAt),
                    onTap: () => _openWorkerDetail(context, worker),
                  ),
              if (recentWorkers.isNotEmpty) ...[
                const SizedBox(height: 16),
                const Text(
                  '최근 작업',
                  style: TextStyle(
                    color: KameColors.text,
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6),
                for (final worker in recentWorkers)
                  _WorkerRow(
                    worker: worker,
                    aiName: controller.profileById(worker.aiProfileId)?.name ??
                        worker.aiProfileId,
                    elapsed: _workerStatusLabel(worker.status),
                    onTap: () => _openWorkerDetail(context, worker),
                  ),
              ],
              if (projects.isNotEmpty) ...[
                const SizedBox(height: 16),
                const Text(
                  '프로젝트',
                  style: TextStyle(
                    color: KameColors.text,
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6),
                for (final project in projects)
                  _ProjectRow(
                    project: project,
                    aiName: controller.defaultProfileForProject(project)?.name,
                    onTap: () => openMainChat(
                      context,
                      controller,
                      () => controller.openOrCreateProjectChat(project),
                    ),
                  ),
              ],
              const SizedBox(height: 18),
              OutlinedButton(
                onPressed: pinging ? null : () => _ping(context, node),
                style: OutlinedButton.styleFrom(
                  minimumSize: const Size.fromHeight(44),
                ),
                child: pinging
                    ? const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: KameColors.text,
                        ),
                      )
                    : const Text('연결 테스트'),
              ),
            ],
          );
            },
          ),
        );
      },
    );
  }
}

class _MetricBar extends StatelessWidget {
  const _MetricBar({
    required this.label,
    required this.percent,
    this.topSpacing = 0,
  });

  final String label;
  final double percent;
  final double topSpacing;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.only(top: topSpacing),
      child: Column(
        children: [
          KameKeyValueRow(
            label: label,
            value: '${percent.round()}%',
          ),
          const SizedBox(height: 6),
          KameProgressBar(percent: percent, useQuotaThresholds: false),
        ],
      ),
    );
  }
}

String _workerStatusLabel(String status) => switch (status) {
  'running' => '실행 중',
  'done' => '완료',
  'failed' => '실패',
  'canceled' => '취소됨',
  _ => status,
};

Color _workerStatusColor(String status) => switch (status) {
  'running' => KameColors.warn,
  'done' => KameColors.shell,
  'failed' => KameColors.danger,
  'canceled' => KameColors.muted,
  _ => KameColors.muted,
};

String _formatWorkerTime(String? raw) {
  if (raw == null || raw.isEmpty) return '-';
  final parsed = DateTime.tryParse(raw)?.toLocal();
  if (parsed == null) return raw;
  final m = parsed.month.toString().padLeft(2, '0');
  final d = parsed.day.toString().padLeft(2, '0');
  final hh = parsed.hour.toString().padLeft(2, '0');
  final mm = parsed.minute.toString().padLeft(2, '0');
  return '$m/$d $hh:$mm';
}

class _ProjectRow extends StatelessWidget {
  const _ProjectRow({
    required this.project,
    required this.aiName,
    required this.onTap,
  });

  final Project project;
  final String? aiName;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      key: Key('server.project.${project.id}'),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(vertical: 11, horizontal: 2),
        decoration: const BoxDecoration(
          border: Border(bottom: BorderSide(color: KameColors.line)),
        ),
        child: Row(
          children: [
            const Icon(
              Icons.folder_outlined,
              size: 18,
              color: KameColors.muted,
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    project.name,
                    style: const TextStyle(
                      color: KameColors.text,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                  if (aiName != null) ...[
                    const SizedBox(height: 2),
                    Text(
                      aiName!,
                      style: const TextStyle(
                        color: KameColors.muted,
                        fontSize: 12,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ],
              ),
            ),
            const Icon(
              Icons.chevron_right,
              size: 18,
              color: KameColors.muted,
            ),
          ],
        ),
      ),
    );
  }
}

class _WorkerRow extends StatelessWidget {
  const _WorkerRow({
    required this.worker,
    required this.aiName,
    required this.elapsed,
    required this.onTap,
  });

  final Worker worker;
  final String aiName;
  final String elapsed;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final subtitle = elapsed.isNotEmpty ? '$aiName · $elapsed' : aiName;
    final statusColor = _workerStatusColor(worker.status);
    return InkWell(
      key: Key('server.worker.${worker.id}'),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(vertical: 11, horizontal: 2),
        decoration: const BoxDecoration(
          border: Border(bottom: BorderSide(color: KameColors.line)),
        ),
        child: Row(
          children: [
            KameStatusDot(
              online: true,
              size: 8,
              color: statusColor,
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    worker.title,
                    style: const TextStyle(
                      color: KameColors.text,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                  const SizedBox(height: 2),
                  Text(
                    subtitle,
                    style:
                        const TextStyle(color: KameColors.muted, fontSize: 12),
                  ),
                ],
              ),
            ),
            const Icon(
              Icons.chevron_right,
              size: 18,
              color: KameColors.muted,
            ),
          ],
        ),
      ),
    );
  }
}

class _WorkerDetailSheet extends StatefulWidget {
  const _WorkerDetailSheet({
    required this.controller,
    required this.initialWorker,
  });

  final AppController controller;
  final Worker initialWorker;

  @override
  State<_WorkerDetailSheet> createState() => _WorkerDetailSheetState();
}

class _WorkerDetailSheetState extends State<_WorkerDetailSheet> {
  late Worker _worker;
  bool _loading = false;
  bool _canceling = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _worker = widget.initialWorker;
    unawaited(_refresh());
  }

  Future<void> _refresh() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final fetched = await widget.controller.getWorker(_worker.id);
      if (mounted) {
        setState(() => _worker = fetched);
      }
    } catch (_) {
      // Keep cached worker data when detail endpoint fails.
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _cancel() async {
    setState(() {
      _canceling = true;
      _error = null;
    });
    final messenger = ScaffoldMessenger.of(context);
    try {
      final updated = await widget.controller.cancelWorker(_worker.id);
      if (mounted) {
        setState(() => _worker = updated);
        messenger.showSnackBar(
          const SnackBar(content: Text('작업을 취소했습니다.')),
        );
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e is ApiException ? e.message : e.toString();
        });
      }
    } finally {
      if (mounted) setState(() => _canceling = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final aiName =
        widget.controller.profileById(_worker.aiProfileId)?.name ??
        _worker.aiProfileId;
    final statusColor = _workerStatusColor(_worker.status);
    final statusLabel = _workerStatusLabel(_worker.status);
    final maxHeight = MediaQuery.sizeOf(context).height * 0.8;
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
            Row(
              children: [
                Expanded(
                  child: Text(
                    _worker.title,
                    style: const TextStyle(
                      color: KameColors.text,
                      fontSize: 16.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8,
                    vertical: 3,
                  ),
                  decoration: BoxDecoration(
                    color: statusColor.withValues(alpha: 0.16),
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    statusLabel,
                    style: TextStyle(
                      color: statusColor,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
              ],
            ),
            if (_loading) ...[
              const SizedBox(height: 8),
              const LinearProgressIndicator(
                minHeight: 2,
                color: KameColors.shell,
                backgroundColor: KameColors.line,
              ),
            ],
            const SizedBox(height: 12),
            Flexible(
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    KameSectionCard(
                      child: Column(
                        children: [
                          KameKeyValueRow(label: 'AI', value: aiName),
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: '시작',
                            value: _formatWorkerTime(_worker.startedAt),
                          ),
                          const SizedBox(height: 6),
                          KameKeyValueRow(
                            label: '완료',
                            value: _formatWorkerTime(_worker.finishedAt),
                          ),
                        ],
                      ),
                    ),
                    if (_worker.error != null &&
                        _worker.error!.trim().isNotEmpty) ...[
                      const SizedBox(height: 12),
                      const Text(
                        '오류',
                        style: TextStyle(
                          color: KameColors.danger,
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      const SizedBox(height: 6),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(11),
                        decoration: BoxDecoration(
                          color: KameColors.danger.withValues(alpha: 0.1),
                          borderRadius: BorderRadius.circular(10),
                          border: Border.all(
                            color: KameColors.danger.withValues(alpha: 0.4),
                          ),
                        ),
                        child: SelectableText(
                          _worker.error!,
                          style: const TextStyle(
                            color: KameColors.danger,
                            fontSize: 12.5,
                            fontFamily: 'monospace',
                          ),
                        ),
                      ),
                    ],
                    if (_worker.output != null &&
                        _worker.output!.trim().isNotEmpty) ...[
                      const SizedBox(height: 12),
                      const Text(
                        '결과',
                        style: TextStyle(
                          color: KameColors.text,
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      const SizedBox(height: 6),
                      Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(11),
                        decoration: BoxDecoration(
                          color: KameColors.ink,
                          borderRadius: BorderRadius.circular(10),
                          border: Border.all(color: KameColors.line),
                        ),
                        child: SelectableText(
                          _worker.output!,
                          style: const TextStyle(
                            color: KameColors.text,
                            fontSize: 12.5,
                            fontFamily: 'monospace',
                            height: 1.4,
                          ),
                        ),
                      ),
                    ],
                    if (_error != null) ...[
                      const SizedBox(height: 10),
                      Text(
                        _error!,
                        style: const TextStyle(
                          color: KameColors.danger,
                          fontSize: 12.5,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            const SizedBox(height: 14),
            Row(
              children: [
                if (_worker.isRunning) ...[
                  Expanded(
                    child: FilledButton.icon(
                      key: const Key('worker.detail.cancel'),
                      onPressed: _canceling ? null : _cancel,
                      style: FilledButton.styleFrom(
                        backgroundColor:
                            KameColors.danger.withValues(alpha: 0.2),
                        foregroundColor: KameColors.danger,
                      ),
                      icon: _canceling
                          ? const SizedBox(
                              width: 15,
                              height: 15,
                              child: CircularProgressIndicator(
                                strokeWidth: 2,
                                color: KameColors.danger,
                              ),
                            )
                          : const Icon(Icons.stop_circle_outlined, size: 18),
                      label: const Text('작업 취소'),
                    ),
                  ),
                  const SizedBox(width: 8),
                ],
                Expanded(
                  child: OutlinedButton(
                    onPressed: () => Navigator.of(context).pop(),
                    child: const Text('닫기'),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
      ),
      ),
    );
  }
}
