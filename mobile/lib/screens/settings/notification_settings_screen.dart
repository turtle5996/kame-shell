import 'package:flutter/material.dart';

import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';

class NotificationSettingsScreen extends StatelessWidget {
  const NotificationSettingsScreen({super.key, required this.controller});

  final AppController controller;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final prefs = controller.notificationPrefs;

        final items = [
          (
            title: '도구 실행 승인',
            subtitle: 'AI가 허락을 기다릴 때',
            value: prefs.toolApproval,
            onChanged: (bool v) => controller.updateNotificationPrefs(
              prefs.copyWith(toolApproval: v),
            ),
          ),
          (
            title: '답변 완료',
            subtitle: 'AI가 답변을 마쳤을 때',
            value: prefs.replyDone,
            onChanged: (bool v) => controller.updateNotificationPrefs(
              prefs.copyWith(replyDone: v),
            ),
          ),
          (
            title: '작업 완료와 실패',
            subtitle: '직접 시킨 워커 작업과 자동화가 끝났을 때',
            value: prefs.workerResult,
            onChanged: (bool v) => controller.updateNotificationPrefs(
              prefs.copyWith(workerResult: v),
            ),
          ),
          (
            title: '서버 연결 끊김',
            subtitle: '서버가 1분 넘게 응답하지 않을 때',
            value: prefs.nodeOffline,
            onChanged: (bool v) => controller.updateNotificationPrefs(
              prefs.copyWith(nodeOffline: v),
            ),
          ),
          if (prefs.nodeOffline)
            for (final node in controller.nodes)
              (
                title: node.name,
                subtitle: null,
                value: !prefs.mutesNode(node.name),
                onChanged: (bool v) => controller.updateNotificationPrefs(
                  prefs.withNodeMuted(node.name, !v),
                ),
              ),
          (
            title: '토큰 부족',
            subtitle: '남은 양이 20% 아래일 때',
            value: prefs.lowQuota,
            onChanged: (bool v) =>
                controller.updateNotificationPrefs(prefs.copyWith(lowQuota: v)),
          ),
          (
            title: '새 메일',
            subtitle: '읽지 않은 기본 메일',
            value: prefs.newMail,
            onChanged: (bool v) =>
                controller.updateNotificationPrefs(prefs.copyWith(newMail: v)),
          ),
          (
            title: '일정 미리 알림',
            subtitle: '시작 10분 전',
            value: prefs.calendarReminder,
            onChanged: (bool v) => controller.updateNotificationPrefs(
              prefs.copyWith(calendarReminder: v),
            ),
          ),
        ];

        return Scaffold(
          appBar: AppBar(
            title: const Text(
              '알림',
              style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600),
            ),
            centerTitle: true,
          ),
          body: LayoutBuilder(
            builder: (context, constraints) {
              final extra = constraints.maxWidth > 680
                  ? (constraints.maxWidth - 680) / 2
                  : 0.0;
              return ListView.builder(
                keyboardDismissBehavior:
                    ScrollViewKeyboardDismissBehavior.onDrag,
                padding: EdgeInsets.fromLTRB(14 + extra, 4, 14 + extra, 24),
                itemCount: items.length + 1,
                itemBuilder: (context, index) {
                  if (index == items.length) {
                    return ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: const Icon(Icons.notifications_outlined),
                      title: Text(controller.pushStatus),
                    );
                  }
                  final item = items[index];
                  // Servers are listed below the setting that they belong to.
                  final nested = item.subtitle == null;
                  return Container(
                    padding: nested
                        ? const EdgeInsets.fromLTRB(18, 2, 2, 2)
                        : const EdgeInsets.symmetric(
                            horizontal: 2,
                            vertical: 10,
                          ),
                    decoration: const BoxDecoration(
                      border: Border(
                        bottom: BorderSide(color: KameColors.line),
                      ),
                    ),
                    child: Row(
                      children: [
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                item.title,
                                style: TextStyle(
                                  color: KameColors.text,
                                  fontSize: nested ? 13.5 : 15,
                                  fontWeight: nested
                                      ? FontWeight.w400
                                      : FontWeight.w600,
                                ),
                              ),
                              if (item.subtitle case final subtitle?) ...[
                                const SizedBox(height: 2),
                                Text(
                                  subtitle,
                                  style: const TextStyle(
                                    color: KameColors.muted,
                                    fontSize: 12,
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                        const SizedBox(width: 12),
                        Switch(
                          key: nested ? Key('notify.node.${item.title}') : null,
                          value: item.value,
                          onChanged: item.onChanged,
                        ),
                      ],
                    ),
                  );
                },
              );
            },
          ),
        );
      },
    );
  }
}
