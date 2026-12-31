import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';

/// Displays a pending tool permission request with backend-compatible decisions:
/// `allow`, `always_allow`, and `deny`.
class PermissionApprovalCard extends StatelessWidget {
  const PermissionApprovalCard({
    super.key,
    required this.controller,
    required this.request,
    this.onOpenSession,
    this.compact = false,
  });

  final AppController controller;
  final PermissionRequest request;
  final VoidCallback? onOpenSession;
  final bool compact;

  Future<void> _decide(BuildContext context, String decision) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      await controller.decidePermission(request.id, decision);
      final label = switch (decision) {
        'allow' => '허용됨',
        'always_allow' => '항상 허용됨',
        'deny' => '거절됨',
        _ => '처리됨',
      };
      messenger.hideCurrentSnackBar();
      messenger.showSnackBar(
        SnackBar(content: Text('${request.toolName}: $label')),
      );
    } catch (e) {
      final message = e is ApiException ? e.message : e.toString();
      messenger.hideCurrentSnackBar();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '승인 처리 실패: $message',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final busy = controller.isDecidingPermission(request.id);
    final profile = controller.profileById(request.aiProfileId);
    final profileName = profile?.name ?? request.aiProfileId;
    final project = request.projectId != null
        ? controller.projectById(request.projectId!)
        : null;

    return Container(
      width: double.infinity,
      padding: EdgeInsets.all(compact ? 11 : 13),
      decoration: BoxDecoration(
        color: KameColors.raised,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: KameColors.warn.withValues(alpha: 0.45),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(
                Icons.shield_outlined,
                size: 16,
                color: KameColors.warn,
              ),
              const SizedBox(width: 6),
              Flexible(
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 2,
                  ),
                  decoration: BoxDecoration(
                    color: KameColors.warn.withValues(alpha: 0.16),
                    borderRadius: BorderRadius.circular(6),
                  ),
                  child: Text(
                    request.toolName,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.warn,
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  project != null ? '$profileName · ${project.name}' : profileName,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    color: KameColors.muted,
                    fontSize: 12,
                  ),
                ),
              ),
              if (onOpenSession != null)
                TextButton(
                  style: TextButton.styleFrom(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 4,
                    ),
                    minimumSize: Size.zero,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  onPressed: onOpenSession,
                  child: const Text('대화 열기', style: TextStyle(fontSize: 12)),
                ),
            ],
          ),
          const SizedBox(height: 8),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            decoration: BoxDecoration(
              color: KameColors.panel,
              borderRadius: BorderRadius.circular(8),
              border: Border.all(color: KameColors.line),
            ),
            child: SelectableText(
              request.prompt,
              maxLines: compact ? 3 : 6,
              style: const TextStyle(
                color: KameColors.text,
                fontSize: 12.5,
                fontFamily: 'monospace',
                height: 1.35,
              ),
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: FilledButton(
                  key: Key('perm.${request.id}.allow'),
                  onPressed: busy ? null : () => _decide(context, 'allow'),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 8,
                    ),
                    minimumSize: const Size(0, 36),
                  ),
                  child: const FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      '허용',
                      maxLines: 1,
                      softWrap: false,
                      style: TextStyle(fontSize: 12),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: OutlinedButton(
                  key: Key('perm.${request.id}.always_allow'),
                  onPressed:
                      busy ? null : () => _decide(context, 'always_allow'),
                  style: OutlinedButton.styleFrom(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 8,
                    ),
                    minimumSize: const Size(0, 36),
                  ),
                  child: const FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      '항상 허용',
                      maxLines: 1,
                      softWrap: false,
                      style: TextStyle(fontSize: 12),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: OutlinedButton(
                  key: Key('perm.${request.id}.deny'),
                  onPressed: busy ? null : () => _decide(context, 'deny'),
                  style: OutlinedButton.styleFrom(
                    backgroundColor: KameColors.danger.withValues(alpha: 0.14),
                    foregroundColor: KameColors.danger,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 8,
                    ),
                    minimumSize: const Size(0, 36),
                  ),
                  child: const FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      '거절',
                      maxLines: 1,
                      softWrap: false,
                      style: TextStyle(fontSize: 12),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
