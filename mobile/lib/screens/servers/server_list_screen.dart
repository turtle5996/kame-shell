import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import '../chat/session_chat_screen.dart';
import '../voice/live_call_screen.dart';
import 'server_detail_screen.dart';

class ServerListScreen extends StatelessWidget {
  const ServerListScreen({
    super.key,
    required this.controller,
    required this.onOpenSettings,
  });

  final AppController controller;
  final VoidCallback onOpenSettings;

  Future<void> _wake(BuildContext context, Node node) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final result = await controller.wakeNode(node.id);
      final text = result.message.trim().isNotEmpty
          ? result.message
          : (result.ok
              ? '${node.name} 켜기 신호를 보냈습니다.'
              : '${node.name} 켜기 신호를 보내지 못했습니다.');
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            text,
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
            '${node.name} 켜기 실패: $e',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  String _subtitleFor(Node node) {
    if (!node.isOnline) {
      return '꺼짐';
    }
    final runningCount = controller.runningWorkersForNode(node.id).length;
    final parts = <String>[];
    if (node.isMainHost) parts.add('메인 호스트');
    if (runningCount > 0) {
      parts.add('작업 $runningCount개 실행 중');
    } else if (!node.isMainHost) {
      parts.add('대기 중');
    }
    return parts.join(', ');
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        return Scaffold(
          appBar: AppBar(
            title: const Text('서버'),
            actions: [
              if (controller.isConfigured)
                IconButton(
                  key: const Key('servers.live_call_button'),
                  tooltip: '라이브 통화',
                  icon: Icon(
                    Icons.call_outlined,
                    color: controller.liveCall.isActive
                        ? KameColors.shell
                        : KameColors.text,
                  ),
                  onPressed: () {
                    Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => LiveCallScreen(
                          liveCall: controller.liveCall,
                          appController: controller,
                        ),
                      ),
                    );
                  },
                ),
              IconButton(
                tooltip: '서버 연결 설정',
                icon: const Icon(Icons.add, color: KameColors.shell),
                onPressed: onOpenSettings,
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
                const Icon(
                  Icons.dns_outlined,
                  size: 36,
                  color: KameColors.shell,
                ),
                const SizedBox(height: 12),
                const Text(
                  '연결된 서버가 없습니다',
                  style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 6),
                const Text(
                  '설정 탭에서 페어링 코드를 붙여넣어 서버를 연결해 주세요.',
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

    if (controller.loading && controller.nodes.isEmpty) {
      return const Center(
        child: CircularProgressIndicator(color: KameColors.shell),
      );
    }

    final nodes = controller.nodes;
    final onlineCount = nodes.where((n) => n.isOnline).length;

    return RefreshIndicator(
      color: KameColors.shell,
      backgroundColor: KameColors.raised,
      onRefresh: controller.refreshAll,
      child: ListView(
        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(14, 4, 14, 24),
        children: [
          Text(
            '${controller.linkLabel} · ${controller.connection?.url ?? ''}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          const SizedBox(height: 8),
          if (controller.error != null) ...[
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
                      controller.error!,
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
          Padding(
            padding: const EdgeInsets.only(bottom: 8, left: 2),
            child: Text(
              '${nodes.length}대 중 $onlineCount대 연결됨',
              style: const TextStyle(color: KameColors.muted, fontSize: 12),
            ),
          ),
          if (nodes.isEmpty)
            const KameSectionCard(
              padding: EdgeInsets.all(20),
              child: Center(
                child: Text(
                  '등록된 서버가 없습니다.',
                  style: TextStyle(color: KameColors.muted, fontSize: 13),
                ),
              ),
            )
          else
            for (final node in nodes)
              _ServerRow(
                node: node,
                subtitle: _subtitleFor(node),
                waking: controller.isWakingNode(node.id),
                onWake: () => _wake(context, node),
                onChat: () => openMainChat(
                  context,
                  controller,
                  () => controller.openOrCreateServerChat(node),
                ),
                onTap: () {
                  Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => ServerDetailScreen(
                        controller: controller,
                        nodeId: node.id,
                        fallbackNode: node,
                      ),
                    ),
                  );
                },
              ),
        ],
      ),
    );
  }
}

class _ServerRow extends StatelessWidget {
  const _ServerRow({
    required this.node,
    required this.subtitle,
    required this.waking,
    required this.onWake,
    required this.onChat,
    required this.onTap,
  });

  final Node node;
  final String subtitle;
  final bool waking;
  final VoidCallback onWake;
  final VoidCallback onChat;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(8),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 12),
        decoration: const BoxDecoration(
          border: Border(bottom: BorderSide(color: KameColors.line)),
        ),
        child: Row(
          children: [
            KameStatusDot(online: node.isOnline),
            const SizedBox(width: 11),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    node.name,
                    style: const TextStyle(
                      color: KameColors.text,
                      fontSize: 15,
                      fontWeight: FontWeight.w600,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                  const SizedBox(height: 2),
                  Text(
                    subtitle,
                    style: const TextStyle(
                      color: KameColors.muted,
                      fontSize: 12,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ],
              ),
            ),
            const SizedBox(width: 10),
            if (!node.isOnline)
              FilledButton(
                onPressed: waking ? null : onWake,
                style: FilledButton.styleFrom(
                  minimumSize: const Size(54, 34),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 13,
                    vertical: 6,
                  ),
                ),
                child: waking
                    ? const SizedBox(
                        width: 14,
                        height: 14,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: Colors.white,
                        ),
                      )
                    : const Text('켜기'),
              )
            else ...[
              IconButton(
                key: Key('servers.chat.${node.id}'),
                tooltip: '서버 메인 채팅',
                visualDensity: VisualDensity.compact,
                icon: const Icon(
                  Icons.chat_bubble_outline,
                  color: KameColors.shell,
                  size: 20,
                ),
                onPressed: onChat,
              ),
              const Icon(
                Icons.chevron_right,
                color: KameColors.muted,
                size: 20,
              ),
            ],
          ],
        ),
      ),
    );
  }
}
