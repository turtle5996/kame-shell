import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'google_common.dart';
import 'mail_reader_screen.dart';

enum _MailboxFilter {
  inbox('받은편지함', 'in:inbox'),
  unread('안 읽음', 'is:unread in:inbox'),
  starred('별표', 'is:starred'),
  spam('스팸', 'in:spam'),
  trash('휴지통', 'in:trash');

  const _MailboxFilter(this.label, this.query);
  final String label;
  final String query;
}

class MailPane extends StatefulWidget {
  const MailPane({
    super.key,
    required this.controller,
    required this.account,
  });

  final AppController controller;
  final GoogleAccount account;

  @override
  State<MailPane> createState() => _MailPaneState();
}

class _MailPaneState extends State<MailPane> {
  _MailboxFilter _filter = _MailboxFilter.inbox;
  final TextEditingController _searchController = TextEditingController();
  List<MailMessage> _mails = const [];
  final Set<String> _selectedIds = {};
  bool _loading = false;
  bool _mutating = false;
  String? _error;

  bool get _isTrashView => _filter == _MailboxFilter.trash;
  bool get _canModify => widget.account.mailModify == true;
  bool get _canEmptyTrash => widget.account.mailDelete == true;
  bool get _selecting => _selectedIds.isNotEmpty;

  @override
  void initState() {
    super.initState();
    if (widget.account.mail) {
      unawaited(_loadMail());
    }
  }

  @override
  void didUpdateWidget(covariant MailPane oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.account.mail && widget.account.mail) {
      unawaited(_loadMail());
    }
  }

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  String _effectiveQuery() {
    final search = _searchController.text.trim();
    if (search.isEmpty) return _filter.query;
    return '${_filter.query} $search';
  }

  Future<void> _loadMail() async {
    if (!mounted) return;
    setState(() {
      _loading = true;
      _error = null;
      _selectedIds.clear();
    });

    try {
      final reply = await widget.controller.googleAction({
        'action': 'mail',
        'query': _effectiveQuery(),
        'limit': 25,
      });
      if (!mounted) return;
      setState(() => _mails = reply.mails);
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = e is ApiException ? e.message : e.toString());
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _toggleSelect(String id) {
    setState(() {
      if (_selectedIds.contains(id)) {
        _selectedIds.remove(id);
      } else {
        _selectedIds.add(id);
      }
    });
  }

  void _selectAll(bool all) {
    setState(() {
      _selectedIds.clear();
      if (all) _selectedIds.addAll(_mails.map((m) => m.id));
    });
  }

  void _openReader(MailMessage mail) {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) =>
            MailReaderScreen(controller: widget.controller, summary: mail),
      ),
    );
  }

  Future<void> _bulkModify({
    bool? starred,
    bool? unread,
    bool? archive,
    bool? trash,
    required String label,
  }) async {
    if (!_canModify) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text(
            '메일 정리 권한이 필요합니다.',
            style: TextStyle(color: KameColors.warn),
          ),
        ),
      );
      return;
    }
    final ids = _selectedIds.toList();
    if (ids.isEmpty) return;

    setState(() => _mutating = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({
        'action': 'modify_mail',
        'ids': ids,
        'starred': ?starred,
        'unread': ?unread,
        'archive': ?archive,
        'trash': ?trash,
      });
      if (!mounted) return;
      messenger.showSnackBar(
        SnackBar(content: Text('${ids.length}건 $label 완료')),
      );
      await _loadMail();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '메일 처리 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _mutating = false);
    }
  }

  Future<void> _emptyTrash() async {
    if (!_canEmptyTrash) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text(
            '메일 휴지통 비우기 권한이 필요합니다.',
            style: TextStyle(color: KameColors.warn),
          ),
        ),
      );
      return;
    }

    final confirmed = await confirmGoogleAction(
      context,
      title: '메일 휴지통 비우기',
      message: '휴지통의 모든 메일이 영구 삭제됩니다. 계속할까요?',
      confirmLabel: '비우기',
    );
    if (!confirmed || !mounted) return;

    setState(() => _mutating = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({'action': 'empty_mail_trash'});
      if (!mounted) return;
      messenger.showSnackBar(
        const SnackBar(content: Text('메일 휴지통을 비웠습니다.')),
      );
      await _loadMail();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '휴지통 비우기 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _mutating = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.account.mail) {
      return const GoogleGuidanceState(
        icon: Icons.mail_lock_outlined,
        title: '메일 권한이 필요합니다',
        message: '연결된 Google 계정에 Gmail 접근 권한이 없습니다. 데스크톱 설정에서 권한을 다시 연결해 주세요.',
      );
    }

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 6),
          child: TextField(
            key: const Key('google.mail.search'),
            controller: _searchController,
            textInputAction: TextInputAction.search,
            onSubmitted: (_) => _loadMail(),
            decoration: InputDecoration(
              hintText: '메일 검색...',
              isDense: true,
              prefixIcon: const Icon(
                Icons.search,
                size: 18,
                color: KameColors.muted,
              ),
              suffixIcon: _searchController.text.isNotEmpty
                  ? IconButton(
                      tooltip: '검색 지우기',
                      icon: const Icon(Icons.close, size: 16),
                      onPressed: () {
                        _searchController.clear();
                        unawaited(_loadMail());
                      },
                    )
                  : null,
            ),
            onChanged: (_) => setState(() {}),
          ),
        ),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
          child: Row(
            children: _MailboxFilter.values.map((f) {
              final selected = _filter == f;
              return Padding(
                padding: const EdgeInsets.only(right: 8),
                child: ChoiceChip(
                  key: Key('google.mail.filter.${f.name}'),
                  label: Text(f.label),
                  selected: selected,
                  onSelected: (_) {
                    if (_filter == f) return;
                    setState(() => _filter = f);
                    unawaited(_loadMail());
                  },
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
            }).toList(),
          ),
        ),
        if (_isTrashView)
          Container(
            width: double.infinity,
            margin: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: BoxDecoration(
              color: KameColors.danger.withValues(alpha: 0.1),
              borderRadius: BorderRadius.circular(10),
              border: Border.all(
                color: KameColors.danger.withValues(alpha: 0.35),
              ),
            ),
            child: Row(
              children: [
                const Expanded(
                  child: Text(
                    '휴지통 메일은 영구 삭제할 수 있습니다.',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: KameColors.subtleText,
                      fontSize: 12,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                OutlinedButton.icon(
                  key: const Key('google.mail.empty_trash'),
                  onPressed: _mutating ? null : _emptyTrash,
                  style: OutlinedButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    backgroundColor: KameColors.danger.withValues(alpha: 0.16),
                    foregroundColor: KameColors.danger,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 6,
                    ),
                    minimumSize: Size.zero,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  icon: const Icon(Icons.delete_sweep_outlined, size: 16),
                  label: const Text('휴지통 비우기', style: TextStyle(fontSize: 12)),
                ),
              ],
            ),
          ),
        if (_mails.isNotEmpty) _buildSelectAll(),
        if (_selecting) _buildBulkBar(),
        if (_error != null)
          GoogleErrorBanner(message: _error!, onRetry: _loadMail),
        Expanded(
          child: RefreshIndicator(
            color: KameColors.shell,
            backgroundColor: KameColors.raised,
            onRefresh: _loadMail,
            child: _loading && _mails.isEmpty
                ? const Center(
                    child: CircularProgressIndicator(color: KameColors.shell),
                  )
                : _mails.isEmpty
                    ? ListView(
                        keyboardDismissBehavior:
                            ScrollViewKeyboardDismissBehavior.onDrag,
                        physics: const AlwaysScrollableScrollPhysics(),
                        padding: const EdgeInsets.all(20),
                        children: [
                          KameSectionCard(
                            padding: const EdgeInsets.all(22),
                            child: Column(
                              children: [
                                const Icon(
                                  Icons.inbox_outlined,
                                  size: 32,
                                  color: KameColors.muted,
                                ),
                                const SizedBox(height: 10),
                                Text(
                                  '${_filter.label}에 메일이 없습니다',
                                  style: const TextStyle(
                                    fontSize: 15,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ],
                      )
                    : ListView.separated(
                        keyboardDismissBehavior:
                            ScrollViewKeyboardDismissBehavior.onDrag,
                        physics: const AlwaysScrollableScrollPhysics(),
                        padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
                        itemCount: _mails.length,
                        separatorBuilder: (_, _) => const SizedBox(height: 8),
                        itemBuilder: (context, index) {
                          final mail = _mails[index];
                          final selected = _selectedIds.contains(mail.id);
                          return _MailRow(
                            mail: mail,
                            selected: selected,
                            selecting: _selecting,
                            onTap: () {
                              if (_selecting) {
                                _toggleSelect(mail.id);
                              } else {
                                _openReader(mail);
                              }
                            },
                            onToggleSelect: () => _toggleSelect(mail.id),
                          );
                        },
                      ),
          ),
        ),
      ],
    );
  }

  Widget _buildSelectAll() {
    final all = _selectedIds.length == _mails.length;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
      child: InkWell(
        key: const Key('google.mail.select_all'),
        borderRadius: BorderRadius.circular(8),
        onTap: () => _selectAll(!all),
        child: Row(
          children: [
            const SizedBox(width: 6),
            IgnorePointer(
              child: Checkbox(
                tristate: true,
                value: all
                    ? true
                    : _selecting
                    ? null
                    : false,
                onChanged: (_) {},
                activeColor: KameColors.shell,
                checkColor: KameColors.onAccent,
                side: const BorderSide(color: KameColors.muted),
                visualDensity: VisualDensity.compact,
              ),
            ),
            Text(
              all ? '전체 해제' : '전체 선택 (${_mails.length}건)',
              style: const TextStyle(
                color: KameColors.subtleText,
                fontSize: 12.5,
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildBulkBar() {
    final selectedMails =
        _mails.where((m) => _selectedIds.contains(m.id)).toList();
    final allStarred =
        selectedMails.isNotEmpty && selectedMails.every((m) => m.starred == true);
    final anyUnread = selectedMails.any((m) => m.unread);
    final anyInInbox = selectedMails.any((m) => m.inInbox != false);
    final allTrashed =
        _isTrashView || (selectedMails.isNotEmpty && selectedMails.every((m) => m.trashed == true));

    return Container(
      width: double.infinity,
      margin: const EdgeInsets.fromLTRB(16, 0, 16, 8),
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      decoration: BoxDecoration(
        color: KameColors.panel,
        borderRadius: BorderRadius.circular(11),
        border: Border.all(color: KameColors.shell.withValues(alpha: 0.45)),
      ),
      child: Row(
        children: [
          Flexible(
            child: Text(
              '${_selectedIds.length}건 선택',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                color: KameColors.shell,
                fontSize: 12.5,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
          const Spacer(),
          IconButton(
            key: const Key('google.mail.bulk.star'),
            tooltip: allStarred ? '별표 해제' : '별표',
            visualDensity: VisualDensity.compact,
            constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
            padding: const EdgeInsets.all(6),
            onPressed: _mutating
                ? null
                : () => _bulkModify(
                      starred: !allStarred,
                      label: allStarred ? '별표 해제' : '별표',
                    ),
            icon: Icon(
              allStarred ? Icons.star : Icons.star_border,
              size: 19,
              color: KameColors.warn,
            ),
          ),
          IconButton(
            key: const Key('google.mail.bulk.read'),
            tooltip: anyUnread ? '읽음 표시' : '안 읽음 표시',
            visualDensity: VisualDensity.compact,
            constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
            padding: const EdgeInsets.all(6),
            onPressed: _mutating
                ? null
                : () => _bulkModify(
                      unread: !anyUnread,
                      label: anyUnread ? '읽음 표시' : '안 읽음 표시',
                    ),
            icon: Icon(
              anyUnread ? Icons.mark_email_read_outlined : Icons.mark_email_unread_outlined,
              size: 19,
              color: KameColors.text,
            ),
          ),
          IconButton(
            key: const Key('google.mail.bulk.archive'),
            tooltip: anyInInbox ? '보관' : '받은편지함으로',
            visualDensity: VisualDensity.compact,
            constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
            padding: const EdgeInsets.all(6),
            onPressed: _mutating
                ? null
                : () => _bulkModify(
                      archive: anyInInbox,
                      label: anyInInbox ? '보관' : '받은편지함 이동',
                    ),
            icon: Icon(
              anyInInbox ? Icons.archive_outlined : Icons.unarchive_outlined,
              size: 19,
              color: KameColors.text,
            ),
          ),
          IconButton(
            key: const Key('google.mail.bulk.trash'),
            tooltip: allTrashed ? '복원' : '휴지통으로',
            visualDensity: VisualDensity.compact,
            constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
            padding: const EdgeInsets.all(6),
            onPressed: _mutating
                ? null
                : () => _bulkModify(
                      trash: !allTrashed,
                      label: allTrashed ? '복원' : '휴지통 이동',
                    ),
            icon: Icon(
              allTrashed ? Icons.restore_from_trash_outlined : Icons.delete_outline,
              size: 19,
              color: allTrashed ? KameColors.shell : KameColors.danger,
            ),
          ),
          IconButton(
            tooltip: '선택 해제',
            visualDensity: VisualDensity.compact,
            constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
            padding: const EdgeInsets.all(6),
            onPressed: () => setState(() => _selectedIds.clear()),
            icon: const Icon(Icons.close, size: 18, color: KameColors.muted),
          ),
        ],
      ),
    );
  }
}

class _MailRow extends StatelessWidget {
  const _MailRow({
    required this.mail,
    required this.selected,
    required this.selecting,
    required this.onTap,
    required this.onToggleSelect,
  });

  final MailMessage mail;
  final bool selected;
  final bool selecting;
  final VoidCallback onTap;
  final VoidCallback onToggleSelect;

  @override
  Widget build(BuildContext context) {
    return Material(
      color: selected
          ? KameColors.deep.withValues(alpha: 0.35)
          : KameColors.raised,
      borderRadius: BorderRadius.circular(13),
      child: InkWell(
        key: Key('google.mail.item.${mail.id}'),
        borderRadius: BorderRadius.circular(13),
        onTap: onTap,
        onLongPress: onToggleSelect,
        child: Container(
          padding: const EdgeInsets.fromLTRB(6, 10, 12, 10),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(13),
            border: selected
                ? Border.all(color: KameColors.shell.withValues(alpha: 0.6))
                : null,
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Checkbox(
                key: Key('google.mail.check.${mail.id}'),
                value: selected,
                onChanged: (_) => onToggleSelect(),
                activeColor: KameColors.shell,
                checkColor: KameColors.onAccent,
                side: const BorderSide(color: KameColors.muted),
                visualDensity: VisualDensity.compact,
              ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        if (mail.unread)
                          Container(
                            width: 7,
                            height: 7,
                            margin: const EdgeInsets.only(right: 6),
                            decoration: const BoxDecoration(
                              shape: BoxShape.circle,
                              color: KameColors.shell,
                            ),
                          ),
                        Expanded(
                          child: Text(
                            mail.from,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 12.5,
                              fontWeight: mail.unread
                                  ? FontWeight.w700
                                  : FontWeight.w500,
                              color: mail.unread
                                  ? KameColors.text
                                  : KameColors.subtleText,
                            ),
                          ),
                        ),
                        if (mail.starred == true)
                          const Padding(
                            padding: EdgeInsets.only(left: 4),
                            child: Icon(
                              Icons.star,
                              size: 14,
                              color: KameColors.warn,
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 3),
                    Text(
                      mail.subject.isEmpty ? '(제목 없음)' : mail.subject,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 14,
                        fontWeight:
                            mail.unread ? FontWeight.w700 : FontWeight.w500,
                      ),
                    ),
                    if (mail.snippet.isNotEmpty) ...[
                      const SizedBox(height: 2),
                      Text(
                        mail.snippet,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          color: KameColors.muted,
                          fontSize: 12,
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
    );
  }
}
