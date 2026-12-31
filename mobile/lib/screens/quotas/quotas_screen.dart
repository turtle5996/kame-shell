import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';

class QuotasScreen extends StatelessWidget {
  const QuotasScreen({
    super.key,
    required this.controller,
    required this.onOpenSettings,
  });

  final AppController controller;
  final VoidCallback onOpenSettings;

  String _formatReset(String? raw) {
    if (raw == null || raw.trim().isEmpty) return '초기화 시각 미정';
    final parsed = DateTime.tryParse(raw);
    if (parsed == null) return '$raw 초기화';
    final local = parsed.toLocal();
    final hh = local.hour.toString().padLeft(2, '0');
    final mm = local.minute.toString().padLeft(2, '0');
    final now = DateTime.now();
    final sameDay = local.year == now.year &&
        local.month == now.month &&
        local.day == now.day;
    if (sameDay) {
      return '$hh:$mm 초기화';
    }
    const weekdays = ['월', '화', '수', '목', '금', '토', '일'];
    final wd = weekdays[(local.weekday - 1).clamp(0, 6)];
    return '$wd요일 $hh:$mm 초기화';
  }

  String _windowLabel(QuotaWindow bucket) {
    if (bucket.isFiveHour) return '5시간';
    if (bucket.isWeekly) return '주간';
    return bucket.label.isNotEmpty ? bucket.label : bucket.window;
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        return Scaffold(
          appBar: AppBar(
            title: const Text('사용량'),
            actions: [
              IconButton(
                tooltip: '새로고침',
                icon: controller.quotasLoading
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: KameColors.shell,
                        ),
                      )
                    : const Icon(Icons.refresh, color: KameColors.shell),
                onPressed: (!controller.isConfigured || controller.quotasLoading)
                    ? null
                    : () => controller.refreshQuotas(force: true),
              ),
            ],
          ),
          body: _buildBody(context),
        );
      },
    );
  }

  Widget _buildBody(BuildContext context) {
    if (!controller.isConfigured) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: KameSectionCard(
            padding: const EdgeInsets.all(20),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.speed, size: 36, color: KameColors.shell),
                const SizedBox(height: 12),
                const Text(
                  '연결된 서버가 없습니다',
                  style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 6),
                const Text(
                  '서버를 연결하면 AI별 남은 사용량을 확인할 수 있습니다.',
                  textAlign: TextAlign.center,
                  style: TextStyle(color: KameColors.muted, fontSize: 13),
                ),
                const SizedBox(height: 16),
                FilledButton(
                  onPressed: onOpenSettings,
                  child: const Text('서버 연결하기'),
                ),
              ],
            ),
          ),
        ),
      );
    }

    final snapshot = controller.quotas;
    final providers = snapshot?.providers ?? const [];

    if (controller.quotasLoading && snapshot == null) {
      return const Center(
        child: CircularProgressIndicator(color: KameColors.shell),
      );
    }

    final wide = MediaQuery.sizeOf(context).width >= 600;

    return RefreshIndicator(
      color: KameColors.shell,
      backgroundColor: KameColors.raised,
      onRefresh: () => controller.refreshQuotas(force: true),
      child: ListView(
        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(14, 4, 14, 24),
        children: [
          if (controller.quotasError != null) ...[
            KameSectionCard(
              padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 10),
              child: Row(
                children: [
                  const Icon(
                    Icons.error_outline,
                    color: KameColors.danger,
                    size: 18,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      controller.quotasError!,
                      style: const TextStyle(
                        color: KameColors.danger,
                        fontSize: 12.5,
                      ),
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 10),
          ],
          if (providers.isEmpty)
            const KameSectionCard(
              padding: EdgeInsets.all(20),
              child: Center(
                child: Text(
                  '표시할 사용량 정보가 없습니다.',
                  style: TextStyle(color: KameColors.muted, fontSize: 13),
                ),
              ),
            )
          else if (wide)
            for (var i = 0; i < providers.length; i += 2) ...[
              if (i > 0) const SizedBox(height: 10),
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(
                    child: _ProviderQuotaCard(
                      quota: providers[i],
                      windowLabelBuilder: _windowLabel,
                      resetLabelBuilder: _formatReset,
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: i + 1 < providers.length
                        ? _ProviderQuotaCard(
                            quota: providers[i + 1],
                            windowLabelBuilder: _windowLabel,
                            resetLabelBuilder: _formatReset,
                          )
                        : const SizedBox.shrink(),
                  ),
                ],
              ),
            ]
          else
            for (final provider in providers) ...[
              _ProviderQuotaCard(
                quota: provider,
                windowLabelBuilder: _windowLabel,
                resetLabelBuilder: _formatReset,
              ),
              const SizedBox(height: 10),
            ],
        ],
      ),
    );
  }
}

class _ProviderQuotaCard extends StatelessWidget {
  const _ProviderQuotaCard({
    required this.quota,
    required this.windowLabelBuilder,
    required this.resetLabelBuilder,
  });

  final ProviderQuota quota;
  final String Function(QuotaWindow) windowLabelBuilder;
  final String Function(String?) resetLabelBuilder;

  @override
  Widget build(BuildContext context) {
    return KameSectionCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  quota.name.isNotEmpty ? quota.name : quota.provider,
                  style: const TextStyle(
                    color: KameColors.text,
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              if (quota.plan != null && quota.plan!.isNotEmpty) ...[
                const SizedBox(width: 8),
                Flexible(
                  child: Text(
                    quota.plan!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.muted,
                      fontSize: 12,
                    ),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: 8),
          if (quota.buckets.isEmpty)
            Text(
              quota.error?.isNotEmpty == true
                  ? quota.error!
                  : (quota.todayCostUsd != null
                      ? '오늘 사용 금액: \$${quota.todayCostUsd!.toStringAsFixed(2)}'
                      : '한도 정보를 불러오지 못했습니다.'),
              style: TextStyle(
                color: quota.status == 'unavailable'
                    ? KameColors.danger
                    : KameColors.muted,
                fontSize: 12.5,
              ),
            )
          else
            for (var i = 0; i < quota.buckets.length; i++) ...[
              if (i > 0) const SizedBox(height: 10),
              _QuotaBucketRow(
                label: windowLabelBuilder(quota.buckets[i]),
                remainingPercent: quota.buckets[i].remainingPercent,
                resetText: resetLabelBuilder(
                  quota.buckets[i].resetAt ?? quota.resetAt,
                ),
              ),
            ],
        ],
      ),
    );
  }
}

class _QuotaBucketRow extends StatelessWidget {
  const _QuotaBucketRow({
    required this.label,
    required this.remainingPercent,
    required this.resetText,
  });

  final String label;
  final double remainingPercent;
  final String resetText;

  @override
  Widget build(BuildContext context) {
    final rounded = remainingPercent.clamp(0.0, 100.0).round();
    final color = kameQuotaColor(remainingPercent);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        KameKeyValueRow(
          label: label,
          value: '$rounded% 남음',
          valueColor: remainingPercent < 40 ? color : KameColors.text,
        ),
        const SizedBox(height: 5),
        KameProgressBar(percent: remainingPercent),
        const SizedBox(height: 4),
        Text(
          resetText,
          style: const TextStyle(color: KameColors.muted, fontSize: 12),
        ),
      ],
    );
  }
}
