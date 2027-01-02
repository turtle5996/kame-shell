import 'package:flutter/material.dart';

import '../models/models.dart';
import '../state/app_controller.dart';

/// Shows the computer tasks above [child], the app's navigator, so that no route
/// covers an approval while it can be given.
class ComputerApprovalHost extends StatelessWidget {
  const ComputerApprovalHost({
    super.key,
    required this.controller,
    required this.child,
  });
  final AppController controller;
  final Widget child;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: controller.computerStatuses,
    child: child,
    builder: (context, statuses, child) => ColoredBox(
      color: Theme.of(context).scaffoldBackgroundColor,
      // The navigator keeps its place in the tree, and so its routes, when the banner comes and goes.
      child: Column(
        children: [
          ComputerApprovalBanner(controller),
          Expanded(
            child: MediaQuery.removePadding(
              context: context,
              // The banner is below the status bar already.
              removeTop: statuses.isNotEmpty,
              child: child!,
            ),
          ),
        ],
      ),
    ),
  );
}

class ComputerApprovalBanner extends StatelessWidget {
  const ComputerApprovalBanner(this.controller, {super.key});
  final AppController controller;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: controller.computerStatuses,
    builder: (context, statuses, _) {
      if (statuses.isEmpty) return const SizedBox.shrink();
      final events = statuses.values.toList()
        ..sort((a, b) => a.state.compareTo(b.state));
      return SafeArea(
        bottom: false,
        child: ConstrainedBox(
          constraints: BoxConstraints(
            // Leaves room for the screen below, also with the keyboard open.
            maxHeight:
                (MediaQuery.sizeOf(context).height -
                    MediaQuery.viewInsetsOf(context).bottom) *
                .4,
          ),
          child: SingleChildScrollView(
            child: Column(
              children: [
                for (final event in events)
                  _ComputerControl(
                    controller,
                    event,
                    key: ValueKey((
                      event.nodeId,
                      event.taskId,
                      event.state,
                      event.approvalId,
                      event.confirmPrompt,
                    )),
                  ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class _ComputerControl extends StatefulWidget {
  const _ComputerControl(this.controller, this.event, {super.key});
  final AppController controller;
  final ComputerStatusEvent event;

  @override
  State<_ComputerControl> createState() => _ComputerControlState();
}

class _ComputerControlState extends State<_ComputerControl> {
  bool sending = false;

  Future<void> send(String action) async {
    final api = widget.controller.api;
    final event = widget.event;
    if (sending ||
        api == null ||
        widget.controller.computerStatuses.value[event.nodeId] != event) {
      return;
    }
    setState(() => sending = true);
    try {
      await api.controlComputer(
        event.nodeId,
        action: action,
        approvalId: action == 'abort' ? null : event.approvalId,
      );
      // Stays disabled until the server tells the next state, so that it is not sent twice.
    } catch (_) {
      if (mounted) {
        setState(() => sending = false);
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('컴퓨터 제어 요청을 보내지 못했습니다.')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final event = widget.event;
    final name = widget.controller.nodeById(event.nodeId)?.name ?? event.nodeId;
    if (event.state == 'idle') {
      return Card(
        child: ListTile(
          title: Text('$name · ${event.statusText}'),
          trailing: IconButton(
            // No tooltip: it needs an overlay, and this is above the navigator's.
            icon: const Icon(Icons.close, semanticLabel: '결과 닫기'),
            onPressed: () {
              final statuses = widget.controller.computerStatuses;
              if (statuses.value[event.nodeId] == event) {
                statuses.value = Map.unmodifiable(Map.of(statuses.value)..remove(event.nodeId));
              }
            },
          ),
        ),
      );
    }
    if (event.state == 'running') {
      return Card(
        shape: const StadiumBorder(),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(Icons.computer, size: 18),
              const SizedBox(width: 8),
              Flexible(
                child: Text(
                  '$name · ${event.statusText ?? "컴퓨터 작업 중"}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              TextButton(
                onPressed: sending ? null : () => send('abort'),
                child: const Text('중단'),
              ),
            ],
          ),
        ),
      );
    }
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              '$name · 컴퓨터 작업 승인',
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: 6),
            Text(event.confirmPrompt ?? event.statusText ?? '이 작업을 승인하시겠습니까?'),
            OverflowBar(
              alignment: MainAxisAlignment.end,
              spacing: 8,
              children: [
                TextButton(
                  onPressed: sending ? null : () => send('reject'),
                  child: const Text('거절'),
                ),
                FilledButton(
                  onPressed: sending ? null : () => send('approve'),
                  child: const Text('승인'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
