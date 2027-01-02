import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import '../voice/live_call_screen.dart';
import 'permission_card.dart';
import 'session_chat_screen.dart';

/// Copies of one project on several servers, in the order they came in: those of
/// the same repository, and those of the same name.
List<List<Project>> groupProjects(List<Project> projects) {
  final groups = <List<Project>>[];
  for (final project in projects) {
    bool same(Project other) =>
        other.name.toLowerCase() == project.name.toLowerCase() ||
        (project.repoId != null && other.repoId == project.repoId);
    final matches = groups.where((group) => group.any(same)).toList();
    if (matches.isEmpty) {
      groups.add([project]);
      continue;
    }
    // It may connect groups that had nothing in common before.
    for (final other in matches.skip(1)) {
      matches.first.addAll(other);
      groups.remove(other);
    }
    matches.first.add(project);
  }
  return groups;
}

class ChatTabScreen extends StatefulWidget {
  const ChatTabScreen({
    super.key,
    required this.controller,
    this.onOpenSettings,
  });

  final AppController controller;
  final VoidCallback? onOpenSettings;

  @override
  State<ChatTabScreen> createState() => _ChatTabScreenState();
}

class _ChatTabScreenState extends State<ChatTabScreen> {
  /// Null shows every server.
  String? _selectedNodeId;

  void _openSession(String sessionId) {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => SessionChatScreen(
          controller: widget.controller,
          sessionId: sessionId,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final connected = widget.controller.isConfigured;
        return Scaffold(
          appBar: AppBar(
            title: const Text('채팅'),
            actions: [
              if (connected)
                IconButton(
                  key: const Key('chat.live_call_button'),
                  tooltip: '라이브 통화',
                  icon: Icon(
                    Icons.call_outlined,
                    color: widget.controller.liveCall.isActive
                        ? KameColors.shell
                        : KameColors.text,
                  ),
                  onPressed: () {
                    Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => LiveCallScreen(
                          liveCall: widget.controller.liveCall,
                          appController: widget.controller,
                        ),
                      ),
                    );
                  },
                ),
            ],
          ),
          body: connected
              ? _buildBody(context)
              : _buildDisconnected(context),
        );
      },
    );
  }

  Widget _buildDisconnected(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: KameSectionCard(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(
                Icons.chat_bubble_outline,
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
                '설정 탭에서 서버를 연결하면 프로젝트 대화와 도구 실행 승인을 사용할 수 있습니다.',
                textAlign: TextAlign.center,
                style: TextStyle(color: KameColors.muted, fontSize: 13),
              ),
              if (widget.onOpenSettings != null) ...[
                const SizedBox(height: 16),
                FilledButton(
                  onPressed: widget.onOpenSettings,
                  child: const Text('서버 연결하기'),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildBody(BuildContext context) {
    final pending = widget.controller.pendingPermissions;
    final allNodes = widget.controller.nodes;
    // Falls back to every server when the selected one has been removed.
    final selected = _selectedNodeId != null
        ? widget.controller.nodeById(_selectedNodeId!)
        : null;
    final nodes = selected != null ? [selected] : allNodes;
    final projects = widget.controller.projects
        .where((p) => selected == null || p.nodeId == selected.id)
        .toList();

    return RefreshIndicator(
      color: KameColors.shell,
      backgroundColor: KameColors.raised,
      onRefresh: widget.controller.refreshChatData,
      child: ListView(
        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 24),
        children: [
          if (pending.isNotEmpty) ...[
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Row(
                children: [
                  const Icon(
                    Icons.notifications_active_outlined,
                    size: 16,
                    color: KameColors.warn,
                  ),
                  const SizedBox(width: 6),
                  Text(
                    '승인 대기 중 (${pending.length})',
                    style: const TextStyle(
                      color: KameColors.warn,
                      fontSize: 13.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ],
              ),
            ),
            ...pending.map(
              (req) => Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: PermissionApprovalCard(
                  controller: widget.controller,
                  request: req,
                  onOpenSession: () => _openSession(req.sessionId),
                ),
              ),
            ),
            const SizedBox(height: 8),
          ],
          if (allNodes.isNotEmpty) ...[
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  _FilterChip(
                    label: '전체',
                    selected: selected == null,
                    onTap: () => setState(() => _selectedNodeId = null),
                  ),
                  for (final node in allNodes)
                    _FilterChip(
                      label: node.name,
                      selected: selected?.id == node.id,
                      onTap: () => setState(() => _selectedNodeId = node.id),
                    ),
                ],
              ),
            ),
            const SizedBox(height: 14),
          ],
          const _SectionTitle('서버 메인 채팅'),
          if (nodes.isEmpty) const _EmptyHint('등록된 서버가 없습니다.'),
          for (final node in nodes) _buildServerTile(context, node),
          const SizedBox(height: 10),
          const _SectionTitle('프로젝트 채팅'),
          if (projects.isEmpty) const _EmptyHint('프로젝트가 없습니다.'),
          for (final group in groupProjects(projects))
            if (group.length == 1)
              _buildProjectTile(context, group.single)
            else
              _buildProjectGroup(context, group),
        ],
      ),
    );
  }

  Widget _buildServerTile(BuildContext context, Node node) {
    final controller = widget.controller;
    final session = controller.serverMainSessionForNode(node.id);
    return _MainChatTile(
      key: Key('chat.server.${node.id}'),
      controller: controller,
      title: node.name,
      session: session,
      online: node.isOnline,
      meta: [
        ?_aiName(session, controller.primaryProfileForNode(node)),
        if (!node.isOnline) '꺼짐',
      ],
      onTap: () => openMainChat(
        context,
        controller,
        () => controller.openOrCreateServerChat(node),
      ),
    );
  }

  /// A project that several servers have, with one row for each of them.
  Widget _buildProjectGroup(BuildContext context, List<Project> group) {
    return Container(
      margin: const EdgeInsets.only(bottom: 8),
      padding: const EdgeInsets.fromLTRB(8, 10, 8, 0),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(13),
        border: Border.all(color: KameColors.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(left: 6, bottom: 8),
            child: Text(
              '${group.first.name} · 서버 ${group.length}곳',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                fontSize: 14.5,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          for (final project in group)
            _buildProjectTile(
              context,
              project,
              // Under a shared name, the server tells them apart.
              grouped: project.name == group.first.name,
            ),
        ],
      ),
    );
  }

  Widget _buildProjectTile(
    BuildContext context,
    Project project, {
    bool grouped = false,
  }) {
    final controller = widget.controller;
    final session = controller.projectMainSessionForProject(project.id);
    final node = controller.nodeById(project.nodeId);
    return _MainChatTile(
      key: Key('chat.project.${project.id}'),
      controller: controller,
      title: grouped ? node?.name ?? project.name : project.name,
      session: session,
      online: node?.isOnline ?? false,
      meta: [
        if (!grouped) ?node?.name,
        ?_aiName(session, controller.defaultProfileForProject(project)),
      ],
      onTap: () => openMainChat(
        context,
        controller,
        () => controller.openOrCreateProjectChat(project),
      ),
    );
  }

  /// The AI the existing chat uses, or the one a new chat would start with.
  String? _aiName(Session? session, AiProfile? fallback) {
    final current = session != null
        ? widget.controller.profileById(session.aiProfileId)
        : null;
    return (current ?? fallback)?.name;
  }
}

class _SectionTitle extends StatelessWidget {
  const _SectionTitle(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(left: 2, bottom: 8),
      child: Text(
        text,
        style: const TextStyle(
          color: KameColors.muted,
          fontSize: 12.5,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

class _EmptyHint extends StatelessWidget {
  const _EmptyHint(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(left: 2, bottom: 8),
      child: Text(
        text,
        style: const TextStyle(color: KameColors.muted, fontSize: 13),
      ),
    );
  }
}

class _FilterChip extends StatelessWidget {
  const _FilterChip({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: ChoiceChip(
        label: Text(label),
        selected: selected,
        onSelected: (_) => onTap(),
        selectedColor: KameColors.deep,
        backgroundColor: KameColors.raised,
        side: BorderSide(
          color: selected ? KameColors.shell : KameColors.line,
        ),
        labelStyle: TextStyle(
          color: selected ? Colors.white : KameColors.text,
          fontSize: 12.5,
          fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
        ),
        showCheckmark: false,
      ),
    );
  }
}

class _MainChatTile extends StatelessWidget {
  const _MainChatTile({
    super.key,
    required this.controller,
    required this.title,
    required this.session,
    required this.online,
    required this.meta,
    required this.onTap,
  });

  final AppController controller;
  final String title;

  /// Null until the chat is first opened.
  final Session? session;
  final bool online;
  final List<String> meta;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final sessionId = session?.id;
    final running = sessionId != null && controller.isSessionRunning(sessionId);
    final pendingCount = sessionId != null
        ? controller.pendingPermissionsForSession(sessionId).length
        : 0;

    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: KameColors.raised,
        borderRadius: BorderRadius.circular(13),
        child: InkWell(
          borderRadius: BorderRadius.circular(13),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 13),
            child: Row(
              children: [
                KameStatusDot(
                  online: online || running,
                  size: 9,
                  color: running ? KameColors.warn : KameColors.shell,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          fontSize: 14.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      const SizedBox(height: 3),
                      Text(
                        [...meta, if (running) '실행 중'].join(' · '),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: running ? KameColors.warn : KameColors.muted,
                          fontSize: 12,
                        ),
                      ),
                    ],
                  ),
                ),
                if (pendingCount > 0) ...[
                  Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
                    decoration: BoxDecoration(
                      color: KameColors.warn.withValues(alpha: 0.18),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Text(
                      '승인 $pendingCount',
                      style: const TextStyle(
                        color: KameColors.warn,
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  const SizedBox(width: 6),
                ],
                const Icon(
                  Icons.chevron_right,
                  size: 18,
                  color: KameColors.muted,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
