import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../services/live_file_picker.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import '../../widgets/kame_markdown.dart';
import 'permission_card.dart';

/// Resolves a main chat with [resolve] and shows it, reporting failures in a
/// snackbar. Does nothing if the user has left this page in the meantime.
Future<void> openMainChat(
  BuildContext context,
  AppController controller,
  Future<Session> Function() resolve, {
  bool replace = false,
}) async {
  final route = ModalRoute.of(context);
  final navigator = Navigator.of(context);
  final messenger = ScaffoldMessenger.of(context);
  try {
    final session = await resolve();
    if (!navigator.mounted || !(route?.isCurrent ?? true)) return;
    final next = MaterialPageRoute<void>(
      builder: (_) => SessionChatScreen(
        controller: controller,
        sessionId: session.id,
      ),
    );
    unawaited(
      replace ? navigator.pushReplacement(next) : navigator.push(next),
    );
  } catch (e) {
    if (!messenger.mounted) return;
    final msg = e is ApiException ? e.message : e.toString();
    messenger.showSnackBar(
      SnackBar(
        content: Text(
          '채팅 열기 실패: $msg',
          style: const TextStyle(color: KameColors.danger),
        ),
      ),
    );
  }
}

class SessionChatScreen extends StatefulWidget {
  const SessionChatScreen({
    super.key,
    required this.controller,
    required this.sessionId,
    this.pickFile = pickLocalFile,
  });

  final AppController controller;
  final String sessionId;
  final LiveFilePicker pickFile;

  static const int defaultVisibleMessages = 10;
  static const int maxAttachmentsPerMessage = 20;

  @override
  State<SessionChatScreen> createState() => _SessionChatScreenState();
}

class _SessionChatScreenState extends State<SessionChatScreen> {
  final TextEditingController _inputController = TextEditingController();
  final ScrollController _scrollController = ScrollController();
  final List<Attachment> _pendingAttachments = [];
  int _visibleLimit = SessionChatScreen.defaultVisibleMessages;
  bool _startingNewChat = false;
  bool _uploadingAttachment = false;
  int _lastMessageCount = 0;
  int _lastTailLength = 0;
  int _lastPendingCount = 0;

  @override
  void initState() {
    super.initState();
    widget.controller.setActiveSession(widget.sessionId);
    widget.controller.addListener(_onControllerChanged);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      widget.controller.loadMessages(widget.sessionId);
    });
  }

  @override
  void dispose() {
    if (widget.controller.activeSessionId == widget.sessionId) {
      widget.controller.setActiveSession(null);
    }
    widget.controller.removeListener(_onControllerChanged);
    _inputController.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  void _onControllerChanged() {
    final messages = widget.controller.messagesForSession(widget.sessionId);
    final pending =
        widget.controller.pendingPermissionsForSession(widget.sessionId);
    final tailLen = messages.isNotEmpty ? messages.last.content.length : 0;

    if (messages.length != _lastMessageCount ||
        tailLen != _lastTailLength ||
        pending.length != _lastPendingCount) {
      _lastMessageCount = messages.length;
      _lastTailLength = tailLen;
      _lastPendingCount = pending.length;
      _scrollToBottom();
    }
  }

  void _scrollToBottom() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scrollController.hasClients) return;
      _scrollController.animateTo(
        _scrollController.position.maxScrollExtent,
        duration: const Duration(milliseconds: 180),
        curve: Curves.easeOut,
      );
    });
  }

  Future<void> _attachFile() async {
    if (_uploadingAttachment ||
        widget.controller.isSessionRunning(widget.sessionId)) {
      return;
    }
    final messenger = ScaffoldMessenger.of(context);
    if (_pendingAttachments.length >=
        SessionChatScreen.maxAttachmentsPerMessage) {
      messenger.showSnackBar(
        const SnackBar(
          content: Text('메시지 하나에 최대 20개까지 첨부할 수 있습니다.'),
        ),
      );
      return;
    }
    setState(() => _uploadingAttachment = true);
    try {
      final picked = await widget.pickFile();
      if (picked == null || !mounted) return;
      final attachment = await widget.controller.uploadAttachment(
        name: picked.name,
        mimeType: picked.mimeType,
        bytes: picked.bytes,
      );
      if (!mounted) return;
      setState(() => _pendingAttachments.add(attachment));
    } on LiveFileTooLargeException catch (e) {
      if (!mounted) return;
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            e.toString(),
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } catch (e) {
      if (!mounted) return;
      final msg = e is ApiException ? e.message : '파일 첨부에 실패했습니다.';
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '첨부 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _uploadingAttachment = false);
    }
  }

  void _removeAttachment(String id) {
    setState(() => _pendingAttachments.removeWhere((a) => a.id == id));
  }

  Future<void> _send() async {
    final text = _inputController.text.trim();
    if ((text.isEmpty && _pendingAttachments.isEmpty) ||
        _uploadingAttachment ||
        widget.controller.isSessionRunning(widget.sessionId)) {
      return;
    }
    final attachments = List<Attachment>.of(_pendingAttachments);
    _inputController.clear();
    setState(() => _pendingAttachments.clear());
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.sendMessage(
        widget.sessionId,
        text,
        attachments: attachments,
      );
    } catch (e) {
      if (mounted) {
        if (_inputController.text.isEmpty && text.isNotEmpty) {
          _inputController.value = TextEditingValue(
            text: text,
            selection: TextSelection.collapsed(offset: text.length),
          );
        }
        if (_pendingAttachments.isEmpty && attachments.isNotEmpty) {
          setState(() => _pendingAttachments.addAll(attachments));
        }
      }
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '전송 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  Future<void> _openSwitchModelSheet(Session? session) async {
    if (session == null) return;
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _SwitchModelSheet(
        controller: widget.controller,
        session: session,
      ),
    );
  }

  Future<void> _startNewChat(Session? session) async {
    if (session == null || _startingNewChat) return;
    _startingNewChat = true;
    await openMainChat(
      context,
      widget.controller,
      () => widget.controller.startFreshSessionFor(session),
      replace: true,
    );
    _startingNewChat = false;
  }

  Future<void> _compact() async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final result = await widget.controller.compactSession(widget.sessionId);
      final text = result.compacted
          ? '대화를 압축했습니다 (메시지 ${result.removedMessages}개 정리).'
          : (result.message ?? '압축할 메시지가 없습니다.');
      messenger.showSnackBar(SnackBar(content: Text(text)));
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '압축 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  Future<void> _confirmAndDelete() async {
    if (widget.controller.isSessionRunning(widget.sessionId)) return;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: KameColors.panel,
        title: const Text('대화 삭제'),
        content: const Text('이 대화와 기록을 삭제할까요? 이 작업은 되돌릴 수 없습니다.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('취소'),
          ),
          FilledButton(
            key: const Key('chat.delete.confirm'),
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
    final messenger = ScaffoldMessenger.of(context);
    final navigator = Navigator.of(context);
    try {
      await widget.controller.deleteSession(widget.sessionId);
      if (mounted) {
        navigator.pop();
      }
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
    }
  }

  Future<void> _cancel() async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.cancelSession(widget.sessionId);
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '중지 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final session = widget.controller.sessionById(widget.sessionId);
        final profile = session != null
            ? widget.controller.profileById(session.aiProfileId)
            : null;
        final project = session?.projectId != null
            ? widget.controller.projectById(session!.projectId!)
            : null;
        final title = session != null
            ? widget.controller.sessionDisplayTitle(session)
            : '대화';
        final node = session != null
            ? widget.controller.nodeById(session.nodeId)
            : null;
        final allMessages =
            widget.controller.messagesForSession(widget.sessionId);
        final hiddenCount = math.max(0, allMessages.length - _visibleLimit);
        final messages = allMessages.sublist(hiddenCount);
        final loading = widget.controller.isLoadingMessages(widget.sessionId);
        final running = widget.controller.isSessionRunning(widget.sessionId);
        final canceling = widget.controller.isCancelingSession(widget.sessionId);
        final error = widget.controller.sessionError(widget.sessionId);
        final streamingId =
            widget.controller.streamingMessageIdForSession(widget.sessionId);
        final pending =
            widget.controller.pendingPermissionsForSession(widget.sessionId);

        final subtitleParts = <String>[
          if (project != null) node?.name ?? project.name,
          if (profile != null) profile.name,
          running ? '실행 중' : '대기 중',
        ];

        return Scaffold(
          appBar: AppBar(
            titleSpacing: 0,
            title: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                Row(
                  children: [
                    KameStatusDot(
                      online: running,
                      size: 7,
                      color: running ? KameColors.warn : KameColors.shell,
                    ),
                    const SizedBox(width: 5),
                    Flexible(
                      child: Text(
                        subtitleParts.join(' · '),
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 11.5,
                          fontWeight: FontWeight.w400,
                          color: running ? KameColors.warn : KameColors.muted,
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
            actions: [
              IconButton(
                tooltip: '새로고침',
                icon: const Icon(Icons.refresh, color: KameColors.muted),
                onPressed: () =>
                    unawaited(widget.controller.loadMessages(widget.sessionId)),
              ),
              PopupMenuButton<String>(
                key: const Key('chat.session.menu'),
                tooltip: '더보기',
                icon: const Icon(Icons.more_vert, color: KameColors.muted),
                color: KameColors.panel,
                onSelected: (value) {
                  switch (value) {
                    case 'new_chat':
                      unawaited(_startNewChat(session));
                    case 'model':
                      unawaited(_openSwitchModelSheet(session));
                    case 'compact':
                      unawaited(_compact());
                    case 'delete':
                      unawaited(_confirmAndDelete());
                  }
                },
                itemBuilder: (context) => [
                  PopupMenuItem<String>(
                    key: const Key('chat.menu.new_chat'),
                    value: 'new_chat',
                    enabled: !running && session != null,
                    child: const Row(
                      children: [
                        Icon(
                          Icons.add_comment_outlined,
                          size: 18,
                          color: KameColors.text,
                        ),
                        SizedBox(width: 10),
                        Text('새 대화 시작'),
                      ],
                    ),
                  ),
                  const PopupMenuItem<String>(
                    key: Key('chat.menu.model'),
                    value: 'model',
                    child: Row(
                      children: [
                        Icon(Icons.tune, size: 18, color: KameColors.text),
                        SizedBox(width: 10),
                        Text('AI / 모델 변경'),
                      ],
                    ),
                  ),
                  PopupMenuItem<String>(
                    key: const Key('chat.menu.compact'),
                    value: 'compact',
                    enabled: !running,
                    child: const Row(
                      children: [
                        Icon(
                          Icons.compress,
                          size: 18,
                          color: KameColors.text,
                        ),
                        SizedBox(width: 10),
                        Text('대화 압축'),
                      ],
                    ),
                  ),
                  PopupMenuItem<String>(
                    key: const Key('chat.menu.delete'),
                    value: 'delete',
                    enabled: !running,
                    child: Row(
                      children: [
                        Icon(
                          Icons.delete_outline,
                          size: 18,
                          color: running
                              ? KameColors.muted
                              : KameColors.danger,
                        ),
                        const SizedBox(width: 10),
                        Text(
                          '대화 삭제',
                          style: TextStyle(
                            color: running
                                ? KameColors.muted
                                : KameColors.danger,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ],
          ),
          body: Column(
            children: [
              if (error != null && error.isNotEmpty)
                Container(
                  width: double.infinity,
                  margin: const EdgeInsets.fromLTRB(14, 8, 14, 0),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 9,
                  ),
                  decoration: BoxDecoration(
                    color: KameColors.danger.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(
                      color: KameColors.danger.withValues(alpha: 0.45),
                    ),
                  ),
                  child: Row(
                    children: [
                      const Icon(
                        Icons.error_outline,
                        size: 16,
                        color: KameColors.danger,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          error,
                          style: const TextStyle(
                            color: KameColors.danger,
                            fontSize: 12.5,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              Expanded(
                child: loading && messages.isEmpty
                    ? const Center(
                        child: CircularProgressIndicator(
                          color: KameColors.shell,
                        ),
                      )
                    : messages.isEmpty && pending.isEmpty
                        ? Center(
                            child: Padding(
                              padding: const EdgeInsets.all(24),
                              child: Text(
                                '메시지를 보내 대화를 시작해 보세요.',
                                style: const TextStyle(
                                  color: KameColors.muted,
                                  fontSize: 13.5,
                                ),
                              ),
                            ),
                          )
                        : ListView.builder(
                            controller: _scrollController,
                            keyboardDismissBehavior:
                                ScrollViewKeyboardDismissBehavior.onDrag,
                            padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
                            itemCount: (hiddenCount > 0 ? 1 : 0) +
                                messages.length +
                                pending.length +
                                (running && streamingId == null ? 1 : 0),
                            itemBuilder: (context, itemIndex) {
                              if (hiddenCount > 0 && itemIndex == 0) {
                                return Center(
                                  child: TextButton(
                                    key: const Key('chat.load_older'),
                                    style: TextButton.styleFrom(
                                      foregroundColor: KameColors.muted,
                                      visualDensity: VisualDensity.compact,
                                      textStyle: const TextStyle(fontSize: 12),
                                    ),
                                    onPressed: () => setState(
                                      () => _visibleLimit += SessionChatScreen
                                          .defaultVisibleMessages,
                                    ),
                                    child: Text('이전 메시지 더 보기 ($hiddenCount개)'),
                                  ),
                                );
                              }
                              final index =
                                  itemIndex - (hiddenCount > 0 ? 1 : 0);
                              if (index < messages.length) {
                                final message = messages[index];
                                final isStreaming = message.id == streamingId;
                                return _MessageBubble(
                                  message: message,
                                  isStreaming: isStreaming,
                                );
                              }
                              final afterMessages = index - messages.length;
                              if (running &&
                                  streamingId == null &&
                                  afterMessages == 0) {
                                return const _ThinkingIndicator();
                              }
                              final permIdx = afterMessages -
                                  (running && streamingId == null ? 1 : 0);
                              final request = pending[permIdx];
                              return Padding(
                                padding: const EdgeInsets.only(top: 8),
                                child: PermissionApprovalCard(
                                  controller: widget.controller,
                                  request: request,
                                  compact: true,
                                ),
                              );
                            },
                          ),
              ),
              _ComposerBar(
                controller: _inputController,
                running: running,
                canceling: canceling,
                uploading: _uploadingAttachment,
                attachments: _pendingAttachments,
                onAttach: _attachFile,
                onRemoveAttachment: _removeAttachment,
                onSend: _send,
                onCancel: _cancel,
              ),
            ],
          ),
        );
      },
    );
  }
}

class _MessageBubble extends StatelessWidget {
  const _MessageBubble({
    required this.message,
    required this.isStreaming,
  });

  final ChatMessage message;
  final bool isStreaming;

  @override
  Widget build(BuildContext context) {
    final role = message.role;

    if (role == 'tool' || role == 'system') {
      final isTool = role == 'tool';
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 8),
          decoration: BoxDecoration(
            color: KameColors.panel,
            borderRadius: BorderRadius.circular(10),
            border: Border.all(color: KameColors.line),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                isTool ? Icons.build_outlined : Icons.info_outline,
                size: 14,
                color: isTool ? KameColors.warn : KameColors.muted,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      isTool ? '도구' : '안내',
                      style: TextStyle(
                        color: isTool ? KameColors.warn : KameColors.muted,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 2),
                    SelectableText(
                      message.content,
                      style: const TextStyle(
                        color: KameColors.subtleText,
                        fontSize: 12.5,
                        height: 1.35,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      );
    }

    final isUser = role == 'user';
    final maxWidth = math.min(MediaQuery.sizeOf(context).width * 0.78, 560.0);

    return Align(
      alignment: isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: Container(
        constraints: BoxConstraints(maxWidth: maxWidth),
        margin: const EdgeInsets.symmetric(vertical: 4),
        padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 10),
        decoration: BoxDecoration(
          color: isUser ? KameColors.deep : KameColors.raised,
          borderRadius: BorderRadius.only(
            topLeft: const Radius.circular(14),
            topRight: const Radius.circular(14),
            bottomLeft: Radius.circular(isUser ? 14 : 4),
            bottomRight: Radius.circular(isUser ? 4 : 14),
          ),
          border: isUser ? null : Border.all(color: KameColors.line),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (message.attachments.isNotEmpty) ...[
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: message.attachments
                    .map(
                      (a) => Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8,
                          vertical: 4,
                        ),
                        decoration: BoxDecoration(
                          color: isUser
                              ? Colors.white.withValues(alpha: 0.14)
                              : KameColors.panel,
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(
                            color: isUser
                                ? Colors.white.withValues(alpha: 0.24)
                                : KameColors.line,
                          ),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              a.mimeType.startsWith('image/')
                                  ? Icons.image_outlined
                                  : Icons.insert_drive_file_outlined,
                              size: 13,
                              color: isUser ? Colors.white : KameColors.muted,
                            ),
                            const SizedBox(width: 4),
                            ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 180),
                              child: Text(
                                a.name,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: isUser
                                      ? Colors.white
                                      : KameColors.subtleText,
                                  fontSize: 11.5,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    )
                    .toList(),
              ),
              if (message.content.isNotEmpty) const SizedBox(height: 6),
            ],
            if (message.content.isNotEmpty)
              if (isUser)
                SelectableText(
                  message.content,
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 14,
                    height: 1.42,
                  ),
                )
              else
                KameMarkdown(data: message.content),
            if (isStreaming) ...[
              const SizedBox(height: 6),
              const Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  SizedBox(
                    width: 10,
                    height: 10,
                    child: CircularProgressIndicator(
                      strokeWidth: 1.6,
                      color: KameColors.shell,
                    ),
                  ),
                  SizedBox(width: 6),
                  Text(
                    '응답 생성 중...',
                    style: TextStyle(color: KameColors.muted, fontSize: 11),
                  ),
                ],
              ),
            ] else if (!isUser && message.content.isNotEmpty) ...[
              const SizedBox(height: 6),
              Align(
                alignment: Alignment.centerRight,
                child: InkWell(
                  key: Key('chat.message.copy.${message.id}'),
                  borderRadius: BorderRadius.circular(6),
                  onTap: () async {
                    await Clipboard.setData(
                      ClipboardData(text: message.content),
                    );
                    if (!context.mounted) return;
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(
                        content: Text('답변을 복사했습니다.'),
                        duration: Duration(seconds: 2),
                      ),
                    );
                  },
                  child: const Padding(
                    padding: EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(
                          Icons.copy_outlined,
                          size: 13,
                          color: KameColors.muted,
                        ),
                        SizedBox(width: 4),
                        Text(
                          '복사',
                          style: TextStyle(
                            color: KameColors.muted,
                            fontSize: 11,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _ThinkingIndicator extends StatelessWidget {
  const _ThinkingIndicator();

  @override
  Widget build(BuildContext context) {
    return Align(
      alignment: Alignment.centerLeft,
      child: Container(
        margin: const EdgeInsets.symmetric(vertical: 4),
        padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 10),
        decoration: BoxDecoration(
          color: KameColors.raised,
          borderRadius: BorderRadius.circular(12),
          border: Border.all(color: KameColors.line),
        ),
        child: const Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox(
              width: 12,
              height: 12,
              child: CircularProgressIndicator(
                strokeWidth: 1.8,
                color: KameColors.shell,
              ),
            ),
            SizedBox(width: 8),
            Text(
              '응답 준비 중...',
              style: TextStyle(color: KameColors.muted, fontSize: 12.5),
            ),
          ],
        ),
      ),
    );
  }
}

class _ComposerBar extends StatelessWidget {
  const _ComposerBar({
    required this.controller,
    required this.running,
    required this.canceling,
    required this.uploading,
    required this.attachments,
    required this.onAttach,
    required this.onRemoveAttachment,
    required this.onSend,
    required this.onCancel,
  });

  final TextEditingController controller;
  final bool running;
  final bool canceling;
  final bool uploading;
  final List<Attachment> attachments;
  final VoidCallback onAttach;
  final ValueChanged<String> onRemoveAttachment;
  final VoidCallback onSend;
  final VoidCallback onCancel;

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 12, 10),
        decoration: const BoxDecoration(
          color: KameColors.panel,
          border: Border(top: BorderSide(color: KameColors.line)),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (attachments.isNotEmpty) ...[
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: attachments
                      .map(
                        (a) => Padding(
                          padding: const EdgeInsets.only(right: 6, bottom: 8),
                          child: InputChip(
                            key: Key('chat.composer.attachment.${a.id}'),
                            avatar: Icon(
                              a.mimeType.startsWith('image/')
                                  ? Icons.image_outlined
                                  : Icons.insert_drive_file_outlined,
                              size: 15,
                              color: KameColors.muted,
                            ),
                            label: ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 160),
                              child: Text(
                                a.name,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                            backgroundColor: KameColors.raised,
                            side: const BorderSide(color: KameColors.line),
                            deleteIconColor: KameColors.muted,
                            onDeleted: running || uploading
                                ? null
                                : () => onRemoveAttachment(a.id),
                          ),
                        ),
                      )
                      .toList(),
                ),
              ),
            ],
            Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                IconButton(
                  key: const Key('chat.composer.attach'),
                  tooltip: '파일 첨부',
                  onPressed: running || uploading ? null : onAttach,
                  icon: uploading
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(
                            strokeWidth: 2,
                            color: KameColors.shell,
                          ),
                        )
                      : const Icon(
                          Icons.attach_file,
                          size: 20,
                          color: KameColors.muted,
                        ),
                ),
                Expanded(
                  child: TextField(
                    key: const Key('chat.composer.input'),
                    controller: controller,
                    minLines: 1,
                    maxLines: 5,
                    keyboardType: TextInputType.multiline,
                    textInputAction: TextInputAction.newline,
                    decoration: const InputDecoration(
                      hintText: '메시지를 입력하세요...',
                      isDense: true,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                if (running)
                  FilledButton.icon(
                    key: const Key('chat.composer.cancel'),
                    onPressed: canceling ? null : onCancel,
                    style: FilledButton.styleFrom(
                      backgroundColor: KameColors.danger.withValues(alpha: 0.2),
                      foregroundColor: KameColors.danger,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 11,
                      ),
                    ),
                    icon: const Icon(Icons.stop_circle_outlined, size: 18),
                    label: const Text('중지'),
                  )
                else
                  IconButton.filled(
                    key: const Key('chat.composer.send'),
                    tooltip: '전송',
                    onPressed: uploading ? null : onSend,
                    style: IconButton.styleFrom(
                      backgroundColor: KameColors.deep,
                      foregroundColor: Colors.white,
                    ),
                    icon: const Icon(Icons.send_rounded, size: 19),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _SwitchModelSheet extends StatefulWidget {
  const _SwitchModelSheet({
    required this.controller,
    required this.session,
  });

  final AppController controller;
  final Session session;

  @override
  State<_SwitchModelSheet> createState() => _SwitchModelSheetState();
}

class _SwitchModelSheetState extends State<_SwitchModelSheet> {
  static const _efforts = ['', 'low', 'medium', 'high', 'max'];

  late String _profileId;
  late TextEditingController _modelController;
  late String _effort;
  bool _saving = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _profileId = widget.session.aiProfileId;
    _modelController = TextEditingController(text: widget.session.model ?? '');
    _effort = widget.session.effort ?? '';
  }

  @override
  void dispose() {
    _modelController.dispose();
    super.dispose();
  }

  String _effortLabel(String value) => switch (value) {
    'low' => '낮음 (low)',
    'medium' => '중간 (medium)',
    'high' => '높음 (high)',
    'max' => '최대 (max)',
    _ => '기본값',
  };

  Future<void> _save() async {
    setState(() {
      _saving = true;
      _error = null;
    });
    final navigator = Navigator.of(context);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.switchSessionModel(
        widget.session.id,
        aiProfileId: _profileId,
        model: _modelController.text.trim(),
        effort: _effort,
      );
      if (mounted) {
        navigator.pop();
        messenger.showSnackBar(
          const SnackBar(content: Text('AI / 모델 설정을 변경했습니다.')),
        );
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _saving = false;
          _error = e is ApiException ? e.message : e.toString();
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final profiles = widget.controller.profiles;
    final bottomInset = MediaQuery.viewInsetsOf(context).bottom;

    return Padding(
      padding: EdgeInsets.only(bottom: bottomInset),
      child: SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(16, 16, 16, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'AI / 모델 변경',
                style: TextStyle(
                  color: KameColors.text,
                  fontSize: 17,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 14),
              if (profiles.isNotEmpty) ...[
                DropdownButtonFormField<String>(
                  key: const Key('chat.model.profile'),
                  isExpanded: true,
                  initialValue: profiles.any((p) => p.id == _profileId)
                      ? _profileId
                      : profiles.first.id,
                  dropdownColor: KameColors.raised,
                  decoration: const InputDecoration(labelText: 'AI 프로필'),
                  items: profiles
                      .map(
                        (p) => DropdownMenuItem<String>(
                          value: p.id,
                          child: Text(
                            p.model.isNotEmpty
                                ? '${p.name} (${p.model})'
                                : p.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (value) {
                    if (value != null) setState(() => _profileId = value);
                  },
                ),
                const SizedBox(height: 12),
              ],
              TextField(
                key: const Key('chat.model.input'),
                controller: _modelController,
                autocorrect: false,
                decoration: const InputDecoration(
                  labelText: '모델 (비우면 프로필 기본값)',
                  hintText: '예: claude-sonnet-4-5',
                ),
              ),
              const SizedBox(height: 12),
              DropdownButtonFormField<String>(
                key: const Key('chat.model.effort'),
                isExpanded: true,
                initialValue: _efforts.contains(_effort) ? _effort : '',
                dropdownColor: KameColors.raised,
                decoration: const InputDecoration(labelText: '추론 강도 (effort)'),
                items: _efforts
                    .map(
                      (e) => DropdownMenuItem<String>(
                        value: e,
                        child: Text(
                          _effortLabel(e),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    )
                    .toList(),
                onChanged: (value) {
                  if (value != null) setState(() => _effort = value);
                },
              ),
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
              const SizedBox(height: 16),
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton(
                      onPressed:
                          _saving ? null : () => Navigator.of(context).pop(),
                      child: const Text('취소'),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: FilledButton(
                      key: const Key('chat.model.submit'),
                      onPressed: _saving ? null : _save,
                      child: _saving
                          ? const SizedBox(
                              width: 16,
                              height: 16,
                              child: CircularProgressIndicator(
                                strokeWidth: 2,
                                color: Colors.white,
                              ),
                            )
                          : const Text('적용'),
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
