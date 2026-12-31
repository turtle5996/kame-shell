import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'google_common.dart';

enum _CalendarRange {
  today('오늘', 0),
  week('7일', 6),
  month('30일', 29);

  const _CalendarRange(this.label, this.extraDays);
  final String label;
  final int extraDays;
}

class CalendarPane extends StatefulWidget {
  const CalendarPane({
    super.key,
    required this.controller,
    required this.account,
  });

  final AppController controller;
  final GoogleAccount account;

  @override
  State<CalendarPane> createState() => _CalendarPaneState();
}

class _CalendarPaneState extends State<CalendarPane> {
  _CalendarRange _range = _CalendarRange.week;
  List<CalendarEvent> _events = const [];
  bool _loading = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.account.calendar) {
      unawaited(_loadEvents());
    }
  }

  @override
  void didUpdateWidget(covariant CalendarPane oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.account.calendar && widget.account.calendar) {
      unawaited(_loadEvents());
    }
  }

  Future<void> _loadEvents() async {
    if (!mounted) return;
    setState(() {
      _loading = true;
      _error = null;
    });

    final now = DateTime.now();
    final from = formatIsoDate(now);
    final to = formatIsoDate(now.add(Duration(days: _range.extraDays)));

    try {
      final reply = await widget.controller.googleAction({
        'action': 'events',
        'from': from,
        'to': to,
      });
      if (!mounted) return;
      setState(() {
        _events = reply.events;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _error = e is ApiException ? e.message : e.toString();
      });
    } finally {
      if (mounted) {
        setState(() => _loading = false);
      }
    }
  }

  Future<void> _openEditor({CalendarEvent? existing}) async {
    final saved = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _EventEditorSheet(
        controller: widget.controller,
        existing: existing,
      ),
    );
    if (saved == true && mounted) {
      await _loadEvents();
    }
  }

  Future<void> _deleteEvent(CalendarEvent event) async {
    final confirmed = await confirmGoogleAction(
      context,
      title: '일정 삭제',
      message: '"${event.title}" 일정을 삭제할까요? 이 작업은 되돌릴 수 없습니다.',
      confirmLabel: '삭제',
    );
    if (!confirmed || !mounted) return;

    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({
        'action': 'delete_event',
        'id': event.id,
        'calendar': event.calendar,
      });
      if (!mounted) return;
      messenger.showSnackBar(
        const SnackBar(content: Text('일정을 삭제했습니다.')),
      );
      await _loadEvents();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '일정 삭제 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.account.calendar) {
      return const GoogleGuidanceState(
        icon: Icons.event_busy_outlined,
        title: '캘린더 권한이 필요합니다',
        message: '연결된 Google 계정에 캘린더 접근 권한이 없습니다. 데스크톱 설정에서 권한을 다시 연결해 주세요.',
      );
    }

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 6),
          child: Row(
            children: [
              Expanded(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: _CalendarRange.values
                        .map(
                          (r) => Padding(
                            padding: const EdgeInsets.only(right: 8),
                            child: ChoiceChip(
                              key: Key('google.calendar.range.${r.name}'),
                              label: Text(r.label),
                              selected: _range == r,
                              onSelected: (_) {
                                if (_range == r) return;
                                setState(() => _range = r);
                                unawaited(_loadEvents());
                              },
                              selectedColor: KameColors.deep,
                              backgroundColor: KameColors.raised,
                              side: BorderSide(
                                color: _range == r
                                    ? KameColors.shell
                                    : KameColors.line,
                              ),
                              labelStyle: TextStyle(
                                color: _range == r
                                    ? Colors.white
                                    : KameColors.text,
                                fontSize: 12.5,
                                fontWeight: _range == r
                                    ? FontWeight.w600
                                    : FontWeight.w400,
                              ),
                              showCheckmark: false,
                            ),
                          ),
                        )
                        .toList(),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton.icon(
                key: const Key('google.calendar.add'),
                onPressed: () => _openEditor(),
                style: FilledButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 8,
                  ),
                ),
                icon: const Icon(Icons.add, size: 16),
                label: const Text('추가', style: TextStyle(fontSize: 12.5)),
              ),
            ],
          ),
        ),
        if (_error != null)
          GoogleErrorBanner(message: _error!, onRetry: _loadEvents),
        Expanded(
          child: RefreshIndicator(
            color: KameColors.shell,
            backgroundColor: KameColors.raised,
            onRefresh: _loadEvents,
            child: _loading && _events.isEmpty
                ? const Center(
                    child: CircularProgressIndicator(color: KameColors.shell),
                  )
                : _events.isEmpty
                    ? ListView(
                        keyboardDismissBehavior:
                            ScrollViewKeyboardDismissBehavior.onDrag,
                        physics: const AlwaysScrollableScrollPhysics(),
                        padding: const EdgeInsets.all(20),
                        children: const [
                          KameSectionCard(
                            padding: EdgeInsets.all(22),
                            child: Column(
                              children: [
                                Icon(
                                  Icons.event_available_outlined,
                                  size: 32,
                                  color: KameColors.muted,
                                ),
                                SizedBox(height: 10),
                                Text(
                                  '예정된 일정이 없습니다',
                                  style: TextStyle(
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
                        padding: const EdgeInsets.fromLTRB(16, 6, 16, 20),
                        itemCount: _events.length,
                        separatorBuilder: (_, _) => const SizedBox(height: 8),
                        itemBuilder: (context, index) {
                          final event = _events[index];
                          return _EventCard(
                            event: event,
                            onEdit: event.writable
                                ? () => _openEditor(existing: event)
                                : null,
                            onDelete: event.writable
                                ? () => _deleteEvent(event)
                                : null,
                          );
                        },
                      ),
          ),
        ),
      ],
    );
  }
}

class _EventCard extends StatelessWidget {
  const _EventCard({
    required this.event,
    this.onEdit,
    this.onDelete,
  });

  final CalendarEvent event;
  final VoidCallback? onEdit;
  final VoidCallback? onDelete;

  @override
  Widget build(BuildContext context) {
    final startLabel = formatShortDateTime(event.start, allDay: event.allDay);
    final endLabel = formatShortDateTime(event.end, allDay: event.allDay);
    final timeRange = event.allDay
        ? (startLabel == endLabel || endLabel.isEmpty
            ? '$startLabel (종일)'
            : '$startLabel ~ $endLabel (종일)')
        : (endLabel.isNotEmpty ? '$startLabel ~ $endLabel' : startLabel);

    return KameSectionCard(
      padding: const EdgeInsets.fromLTRB(14, 12, 8, 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 3,
            height: 44,
            margin: const EdgeInsets.only(top: 2, right: 12),
            decoration: BoxDecoration(
              color: event.writable ? KameColors.shell : KameColors.muted,
              borderRadius: BorderRadius.circular(2),
            ),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  event.title,
                  style: const TextStyle(
                    fontSize: 14.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 3),
                Text(
                  timeRange,
                  style: const TextStyle(
                    color: KameColors.shell,
                    fontSize: 12,
                  ),
                ),
                if (event.location != null && event.location!.trim().isNotEmpty) ...[
                  const SizedBox(height: 3),
                  Row(
                    children: [
                      const Icon(
                        Icons.location_on_outlined,
                        size: 13,
                        color: KameColors.muted,
                      ),
                      const SizedBox(width: 3),
                      Expanded(
                        child: Text(
                          event.location!,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: KameColors.muted,
                            fontSize: 12,
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
                if (event.description != null &&
                    event.description!.trim().isNotEmpty) ...[
                  const SizedBox(height: 4),
                  Text(
                    event.description!,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.subtleText,
                      fontSize: 12,
                    ),
                  ),
                ],
              ],
            ),
          ),
          if (onEdit != null || onDelete != null)
            PopupMenuButton<String>(
              key: Key('google.calendar.menu.${event.id}'),
              color: KameColors.panel,
              icon: const Icon(Icons.more_vert, color: KameColors.muted, size: 20),
              onSelected: (action) {
                if (action == 'edit') onEdit?.call();
                if (action == 'delete') onDelete?.call();
              },
              itemBuilder: (_) => [
                if (onEdit != null)
                  const PopupMenuItem(value: 'edit', child: Text('수정')),
                if (onDelete != null)
                  const PopupMenuItem(
                    value: 'delete',
                    child: Text(
                      '삭제',
                      style: TextStyle(color: KameColors.danger),
                    ),
                  ),
              ],
            ),
        ],
      ),
    );
  }
}

class _EventEditorSheet extends StatefulWidget {
  const _EventEditorSheet({
    required this.controller,
    this.existing,
  });

  final AppController controller;
  final CalendarEvent? existing;

  @override
  State<_EventEditorSheet> createState() => _EventEditorSheetState();
}

class _EventEditorSheetState extends State<_EventEditorSheet> {
  late final TextEditingController _titleController;
  late final TextEditingController _startController;
  late final TextEditingController _endController;
  late final TextEditingController _locationController;
  late final TextEditingController _descriptionController;
  bool _saving = false;
  String? _error;

  bool get _isEdit => widget.existing != null;

  @override
  void initState() {
    super.initState();
    final e = widget.existing;
    final defaultDate = formatIsoDate(DateTime.now());
    _titleController = TextEditingController(text: e?.title ?? '');
    _startController =
        TextEditingController(text: e?.start ?? '${defaultDate}T09:00');
    _endController = TextEditingController(text: e?.end ?? '');
    _locationController = TextEditingController(text: e?.location ?? '');
    _descriptionController = TextEditingController(text: e?.description ?? '');
  }

  @override
  void dispose() {
    _titleController.dispose();
    _startController.dispose();
    _endController.dispose();
    _locationController.dispose();
    _descriptionController.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final title = _titleController.text.trim();
    final start = _startController.text.trim();
    if (title.isEmpty || start.isEmpty) {
      setState(() => _error = '제목과 시작 시간을 입력해 주세요.');
      return;
    }

    setState(() {
      _saving = true;
      _error = null;
    });

    final end = _endController.text.trim();
    final location = _locationController.text.trim();
    final description = _descriptionController.text.trim();

    final body = <String, dynamic>{
      'action': _isEdit ? 'update_event' : 'create_event',
      if (_isEdit) 'id': widget.existing!.id,
      if (_isEdit) 'calendar': widget.existing!.calendar,
      'title': title,
      'start': start,
      if (end.isNotEmpty) 'end': end,
      if (location.isNotEmpty) 'location': location,
      if (description.isNotEmpty) 'description': description,
    };

    try {
      await widget.controller.googleAction(body);
      if (mounted) {
        Navigator.of(context).pop(true);
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e is ApiException ? e.message : e.toString();
          _saving = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final bottomInset = MediaQuery.viewInsetsOf(context).bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: bottomInset),
      child: SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(20, 16, 20, 20),
          child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Center(
              child: Container(
                width: 36,
                height: 4,
                decoration: BoxDecoration(
                  color: KameColors.line,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            const SizedBox(height: 16),
            Text(
              _isEdit ? '일정 수정' : '새 일정',
              style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 14),
            TextField(
              key: const Key('google.calendar.form.title'),
              controller: _titleController,
              decoration: const InputDecoration(labelText: '제목'),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('google.calendar.form.start'),
              controller: _startController,
              decoration: const InputDecoration(
                labelText: '시작 (YYYY-MM-DD 또는 YYYY-MM-DDTHH:MM)',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('google.calendar.form.end'),
              controller: _endController,
              decoration: const InputDecoration(
                labelText: '종료 (선택)',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('google.calendar.form.location'),
              controller: _locationController,
              decoration: const InputDecoration(labelText: '장소 (선택)'),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('google.calendar.form.description'),
              controller: _descriptionController,
              maxLines: 3,
              decoration: const InputDecoration(labelText: '설명 (선택)'),
            ),
            if (_error != null) ...[
              const SizedBox(height: 10),
              Text(
                _error!,
                style: const TextStyle(color: KameColors.danger, fontSize: 12.5),
              ),
            ],
            const SizedBox(height: 16),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed: _saving ? null : () => Navigator.of(context).pop(),
                    child: const Text('취소'),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: FilledButton(
                    key: const Key('google.calendar.form.submit'),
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
                        : Text(_isEdit ? '저장' : '추가'),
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
