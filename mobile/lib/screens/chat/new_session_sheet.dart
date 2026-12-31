import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';

/// Bottom sheet to create a new chat session by picking project, AI profile,
/// and an optional local display title.
class NewSessionSheet extends StatefulWidget {
  const NewSessionSheet({
    super.key,
    required this.controller,
    this.initialProjectId,
  });

  final AppController controller;
  final String? initialProjectId;

  @override
  State<NewSessionSheet> createState() => _NewSessionSheetState();
}

class _NewSessionSheetState extends State<NewSessionSheet> {
  String? _selectedProjectId;
  String? _selectedProfileId;
  final TextEditingController _titleController = TextEditingController();
  bool _submitting = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    final projects = widget.controller.projects;
    final profiles = widget.controller.profiles;

    if (widget.initialProjectId != null &&
        projects.any((p) => p.id == widget.initialProjectId)) {
      _selectedProjectId = widget.initialProjectId;
    }

    if (_selectedProjectId != null) {
      final project = widget.controller.projectById(_selectedProjectId!);
      final defaultProfileId = project?.defaultAiProfileId;
      if (defaultProfileId != null &&
          profiles.any((p) => p.id == defaultProfileId)) {
        _selectedProfileId = defaultProfileId;
      }
    }
    _selectedProfileId ??= profiles.isNotEmpty ? profiles.first.id : null;
  }

  @override
  void dispose() {
    _titleController.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    final profileId = _selectedProfileId;
    if (profileId == null || profileId.isEmpty) {
      setState(() => _error = 'AI 프로필을 선택해 주세요.');
      return;
    }

    setState(() {
      _submitting = true;
      _error = null;
    });

    try {
      final session = await widget.controller.createSession(
        aiProfileId: profileId,
        projectId: _selectedProjectId,
        title: _titleController.text.trim(),
      );
      if (mounted) {
        Navigator.of(context).pop(session);
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e is ApiException ? e.message : e.toString();
          _submitting = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final projects = widget.controller.projects;
    final profiles = widget.controller.profiles;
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
            const Text(
              '새 대화 시작',
              style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 16),
            const Text(
              '프로젝트',
              style: TextStyle(
                color: KameColors.muted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 6),
            DropdownButtonFormField<String?>(
              key: const Key('chat.new_session.project'),
              isExpanded: true,
              initialValue: _selectedProjectId,
              dropdownColor: KameColors.raised,
              decoration: const InputDecoration(hintText: '프로젝트 선택'),
              items: [
                const DropdownMenuItem<String?>(
                  value: null,
                  child: Text(
                    '일반 (프로젝트 없음)',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                ...projects.map(
                  (Project p) => DropdownMenuItem<String?>(
                    value: p.id,
                    child: Text(
                      p.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ],
              onChanged: (value) {
                setState(() {
                  _selectedProjectId = value;
                  if (value != null) {
                    final project = widget.controller.projectById(value);
                    final defaultId = project?.defaultAiProfileId;
                    if (defaultId != null &&
                        profiles.any((p) => p.id == defaultId)) {
                      _selectedProfileId = defaultId;
                    }
                  }
                });
              },
            ),
            const SizedBox(height: 14),
            const Text(
              'AI 프로필',
              style: TextStyle(
                color: KameColors.muted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 6),
            if (profiles.isEmpty)
              const KameSectionCard(
                padding: EdgeInsets.all(12),
                child: Text(
                  '사용 가능한 AI 프로필이 없습니다.',
                  style: TextStyle(color: KameColors.muted, fontSize: 13),
                ),
              )
            else
              DropdownButtonFormField<String>(
                key: const Key('chat.new_session.profile'),
                isExpanded: true,
                initialValue: _selectedProfileId,
                dropdownColor: KameColors.raised,
                items: profiles
                    .map(
                      (AiProfile p) => DropdownMenuItem<String>(
                        value: p.id,
                        child: Text(
                          p.model.isNotEmpty ? '${p.name} (${p.model})' : p.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    )
                    .toList(),
                onChanged: (value) => setState(() => _selectedProfileId = value),
              ),
            const SizedBox(height: 14),
            const Text(
              '제목 (선택 · 기기 표시용)',
              style: TextStyle(
                color: KameColors.muted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 6),
            TextField(
              key: const Key('chat.new_session.title'),
              controller: _titleController,
              textInputAction: TextInputAction.done,
              onSubmitted: (_) => _submitting ? null : _create(),
              decoration: const InputDecoration(
                hintText: '예: 인증 버그 확인',
              ),
            ),
            if (_error != null) ...[
              const SizedBox(height: 10),
              Text(
                _error!,
                style: const TextStyle(color: KameColors.danger, fontSize: 12.5),
              ),
            ],
            const SizedBox(height: 18),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed:
                        _submitting ? null : () => Navigator.of(context).pop(),
                    child: const Text('취소'),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: FilledButton(
                    key: const Key('chat.new_session.submit'),
                    onPressed: _submitting || profiles.isEmpty ? null : _create,
                    child: _submitting
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(
                              strokeWidth: 2,
                              color: Colors.white,
                            ),
                          )
                        : const Text('시작'),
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
