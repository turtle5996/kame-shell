import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../services/live_file_picker.dart';
import '../../state/live_call_controller.dart';
import '../../theme/kame_theme.dart';
import '../../widgets/kame_markdown.dart';
import '../google/google_common.dart';
import '../google/google_files.dart';

const String _notConfigured = '서버 연결이 설정되지 않았습니다.';

KameApi _requireApi(LiveCallController liveCall) =>
    liveCall.api ?? (throw const ApiException(_notConfigured));

void _showMessage(ScaffoldMessengerState messenger, String message) {
  messenger
    ..hideCurrentSnackBar()
    ..showSnackBar(SnackBar(content: Text(message)));
}

/// Puts a file of this device into the live box, and into a running call.
///
/// Reports the outcome itself, and returns null if nothing was uploaded.
Future<LiveFileItem?> pickAndUploadLiveFile({
  required LiveCallController liveCall,
  required ScaffoldMessengerState messenger,
  LiveFilePicker pickFile = pickLocalFile,
}) async {
  try {
    final picked = await pickFile();
    if (picked == null) return null;
    if (picked.bytes.length > maxLiveFileBytes) {
      throw const LiveFileTooLargeException();
    }
    final inCall = liveCall.isActive;
    if (messenger.mounted) _showMessage(messenger, '${picked.name} 올리는 중…');
    final item = await _requireApi(liveCall).uploadLiveFile(
      name: picked.name,
      mimeType: picked.mimeType,
      bytes: picked.bytes,
    );
    final sent = liveCall.sendFileToCall(item, imageBytes: picked.bytes);
    if (messenger.mounted) {
      _showMessage(
        messenger,
        sent
            ? '${item.name} 파일을 통화로 보냈습니다.'
            : inCall
            ? '${item.name} 파일을 보관함에 올렸지만 통화로 보내지 못했습니다.'
            : '${item.name} 파일을 보관함에 올렸습니다.',
      );
    }
    return item;
  } catch (e) {
    if (messenger.mounted) {
      messenger.hideCurrentSnackBar();
      showGoogleError(messenger, '파일을 올리지 못했습니다: ${googleErrorText(e)}');
    }
    return null;
  }
}

/// "라이브 보관함": voice notes and files shared with the live AI.
class LiveFilesScreen extends StatefulWidget {
  const LiveFilesScreen({
    super.key,
    required this.liveCall,
    this.projects = const [],
    this.nodes = const [],
    this.pickFile = pickLocalFile,
  });

  final LiveCallController liveCall;

  /// Where a file can be sent to; asked from the server when empty.
  final List<Project> projects;
  final List<Node> nodes;
  final LiveFilePicker pickFile;

  @override
  State<LiveFilesScreen> createState() => _LiveFilesScreenState();
}

class _LiveFilesScreenState extends State<LiveFilesScreen> {
  /// `note`, `file` or null for all.
  String? _kind;
  List<LiveFileItem>? _files;
  String? _error;
  bool _uploading = false;
  int _loadSeq = 0;
  LiveFileItem? _latestSeen;

  @override
  void initState() {
    super.initState();
    _latestSeen = widget.liveCall.latestFile;
    widget.liveCall.addListener(_onCallChanged);
    unawaited(_load());
    // Its listeners must not be called while this is being built.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.liveCall.clearUnreadFiles();
    });
  }

  @override
  void dispose() {
    widget.liveCall.removeListener(_onCallChanged);
    super.dispose();
  }

  void _onCallChanged() {
    final latest = widget.liveCall.latestFile;
    if (identical(latest, _latestSeen)) return;
    _latestSeen = latest;
    widget.liveCall.clearUnreadFiles();
    unawaited(_load());
  }

  Future<void> _load() async {
    final seq = ++_loadSeq;
    try {
      final files = await _requireApi(widget.liveCall).listLiveFiles();
      if (!mounted || seq != _loadSeq) return;
      setState(() {
        _files = files;
        _error = null;
      });
    } catch (e) {
      if (!mounted || seq != _loadSeq) return;
      setState(() => _error = googleErrorText(e));
    }
  }

  Future<void> _upload() async {
    setState(() => _uploading = true);
    final item = await pickAndUploadLiveFile(
      liveCall: widget.liveCall,
      messenger: ScaffoldMessenger.of(context),
      pickFile: widget.pickFile,
    );
    if (!mounted) return;
    setState(() {
      _uploading = false;
      if (item != null) {
        _files = [item, ...?_files?.where((f) => f.id != item.id)];
      }
    });
    if (item != null) await _load();
  }

  Future<void> _open(LiveFileItem item) async {
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => LiveFileDetailScreen(
          liveCall: widget.liveCall,
          item: item,
          projects: widget.projects,
          nodes: widget.nodes,
        ),
      ),
    );
    // It may have been edited or deleted.
    if (mounted) await _load();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('라이브 보관함'),
        actions: [
          IconButton(
            key: const Key('live_files.upload_button'),
            tooltip: '파일 올리기',
            onPressed: _uploading ? null : _upload,
            icon: _uploading
                ? const _ButtonSpinner()
                : const Icon(Icons.upload_file_outlined),
          ),
          IconButton(
            key: const Key('live_files.refresh_button'),
            tooltip: '새로고침',
            onPressed: _load,
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              ListenableBuilder(
                listenable: widget.liveCall,
                builder: (context, _) => widget.liveCall.isLive
                    ? const _InCallStrip()
                    : const SizedBox.shrink(),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
                child: Wrap(
                  spacing: 8,
                  children: [
                    for (final (kind, label) in const [
                      (null, '전체'),
                      ('note', '음성 메모'),
                      ('file', '파일'),
                    ])
                      ChoiceChip(
                        key: Key('live_files.filter.${kind ?? 'all'}'),
                        label: Text(label),
                        selected: _kind == kind,
                        onSelected: (_) => setState(() => _kind = kind),
                      ),
                  ],
                ),
              ),
              Expanded(
                child: RefreshIndicator(onRefresh: _load, child: _buildList()),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildList() {
    final files = _files;
    final error = _error;
    if (files == null && error == null) {
      return const Center(child: CircularProgressIndicator());
    }
    final shown = [
      for (final file in files ?? const <LiveFileItem>[])
        if (_kind == null || file.kind == _kind) file,
    ];
    return ListView(
      physics: const AlwaysScrollableScrollPhysics(),
      padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
      children: [
        if (error != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Text(
              error,
              key: const Key('live_files.error'),
              style: const TextStyle(color: KameColors.danger, fontSize: 13),
            ),
          ),
        if (files != null && shown.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 60),
            child: Text(
              _kind == 'note' ? '저장된 음성 메모가 없습니다' : '보관된 파일이 없습니다',
              textAlign: TextAlign.center,
              style: const TextStyle(color: KameColors.muted, fontSize: 13),
            ),
          ),
        for (final file in shown)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: _LiveFileCard(
              key: Key('live_files.item.${file.id}'),
              file: file,
              onTap: () => _open(file),
            ),
          ),
      ],
    );
  }
}

class _InCallStrip extends StatelessWidget {
  const _InCallStrip();

  @override
  Widget build(BuildContext context) {
    return Container(
      key: const Key('live_files.in_call_strip'),
      color: KameColors.deep.withValues(alpha: 0.45),
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      child: const Row(
        children: [
          Icon(Icons.call, size: 15, color: KameColors.shell),
          SizedBox(width: 8),
          Expanded(
            child: Text(
              '통화 중 — 파일을 올리면 AI에게 바로 전달됩니다',
              style: TextStyle(color: KameColors.text, fontSize: 12.5),
            ),
          ),
        ],
      ),
    );
  }
}

class _ButtonSpinner extends StatelessWidget {
  const _ButtonSpinner();

  @override
  Widget build(BuildContext context) => const SizedBox(
    width: 18,
    height: 18,
    child: CircularProgressIndicator(strokeWidth: 2, color: KameColors.shell),
  );
}

IconData _fileIcon(LiveFileItem file) {
  final mime = baseMimeType(file.mimeType);
  if (file.isNote) return Icons.mic_none;
  if (mime.startsWith('image/')) return Icons.image_outlined;
  if (mime.startsWith('audio/')) return Icons.audiotrack_outlined;
  if (mime.startsWith('video/')) return Icons.movie_outlined;
  if (mime.startsWith('text/')) return Icons.description_outlined;
  if (mime == 'application/pdf') return Icons.picture_as_pdf_outlined;
  return Icons.insert_drive_file_outlined;
}

class _Tag extends StatelessWidget {
  const _Tag(this.label, {this.color = KameColors.subtleText});

  final String label;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Container(
      constraints: const BoxConstraints(maxWidth: 180),
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: color.withValues(alpha: 0.45)),
      ),
      child: Text(
        label,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: color, fontSize: 11),
      ),
    );
  }
}

/// Source, project, date and size of a file.
class _FileFacts extends StatelessWidget {
  const _FileFacts({required this.file});

  final LiveFileItem file;

  @override
  Widget build(BuildContext context) {
    final date = file.updatedAt.isEmpty ? file.createdAt : file.updatedAt;
    final project = file.project ?? '';
    return Wrap(
      spacing: 6,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        _Tag(file.sourceLabel, color: KameColors.shell),
        if (project.isNotEmpty) _Tag(project),
        Text(
          '${formatShortDateTime(date)} · ${formatBytes(file.sizeBytes)}',
          style: const TextStyle(color: KameColors.muted, fontSize: 11.5),
        ),
      ],
    );
  }
}

class _LiveFileCard extends StatelessWidget {
  const _LiveFileCard({super.key, required this.file, required this.onTap});

  final LiveFileItem file;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final preview = file.preview?.trim() ?? '';
    return Material(
      color: KameColors.raised,
      borderRadius: BorderRadius.circular(13),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(13),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(_fileIcon(file), size: 22, color: KameColors.shell),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      file.displayName,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        color: KameColors.text,
                        fontSize: 14,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 6),
                    _FileFacts(file: file),
                    if (preview.isNotEmpty) ...[
                      const SizedBox(height: 6),
                      Text(
                        preview,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          color: KameColors.subtleText,
                          fontSize: 12.5,
                          height: 1.35,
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

class LiveFileDetailScreen extends StatefulWidget {
  const LiveFileDetailScreen({
    super.key,
    required this.liveCall,
    required this.item,
    this.projects = const [],
    this.nodes = const [],
  });

  final LiveCallController liveCall;
  final LiveFileItem item;
  final List<Project> projects;
  final List<Node> nodes;

  @override
  State<LiveFileDetailScreen> createState() => _LiveFileDetailScreenState();
}

class _LiveFileDetailScreenState extends State<LiveFileDetailScreen> {
  final TextEditingController _editor = TextEditingController();
  late LiveFileItem _item = widget.item;
  String? _text;
  Uint8List? _bytes;
  bool _loading = true;
  bool _editing = false;
  bool _busy = false;
  String? _error;

  bool get _isImage => isPreviewableImageMime(_item.mimeType);
  bool get _dirty => _editing && _editor.text != _text;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _editor.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final api = _requireApi(widget.liveCall);
      if (_isImage) {
        final bytes = await api.downloadLiveFileBytes(_item.id);
        if (mounted) setState(() => _bytes = bytes);
      } else {
        final detail = await api.getLiveFile(_item.id);
        if (mounted) {
          setState(() {
            _item = detail.item;
            _text = detail.text;
          });
        }
      }
    } catch (e) {
      if (mounted) setState(() => _error = googleErrorText(e));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  /// Runs one action at a time, and shows why it failed.
  Future<void> _run(
    Future<void> Function(KameApi api, ScaffoldMessengerState messenger) action,
  ) async {
    if (_busy) return;
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _busy = true);
    try {
      await action(_requireApi(widget.liveCall), messenger);
    } catch (e) {
      if (messenger.mounted) showGoogleError(messenger, googleErrorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _startEditing() {
    _editor.text = _text ?? '';
    setState(() => _editing = true);
  }

  Future<bool> _confirmDiscard() async =>
      !_dirty ||
      await confirmGoogleAction(
        context,
        title: '수정 취소',
        message: '저장하지 않은 내용이 사라집니다.',
        confirmLabel: '버리기',
      );

  Future<void> _stopEditing() async {
    if (await _confirmDiscard() && mounted) setState(() => _editing = false);
  }

  Future<void> _save() => _run((api, messenger) async {
    final content = _editor.text;
    final detail = await api.updateLiveFile(_item.id, content);
    if (!mounted) return;
    setState(() {
      _item = detail.item;
      _text = detail.text ?? content;
      _editing = false;
    });
    _showMessage(messenger, '저장했습니다.');
  });

  Future<void> _download() => _run((api, messenger) async {
    final bytes = _bytes ?? await api.downloadLiveFileBytes(_item.id);
    final savedName = await saveFileToDownloads(
      MediaPayload(bytes: bytes, contentType: _item.mimeType),
      name: _item.name,
      mimeType: _item.mimeType,
    );
    if (messenger.mounted) {
      _showMessage(messenger, '다운로드 폴더에 저장했습니다: $savedName');
    }
  });

  Future<void> _share(Rect? origin) => _run((api, _) async {
    final bytes = _bytes ?? await api.downloadLiveFileBytes(_item.id);
    await shareGoogleFile(
      MediaPayload(bytes: bytes, contentType: _item.mimeType),
      name: _item.name,
      mimeType: _item.mimeType,
      origin: origin,
    );
  });

  Future<void> _copy() => _run((_, messenger) async {
    await Clipboard.setData(ClipboardData(text: _text ?? ''));
    if (messenger.mounted) _showMessage(messenger, '클립보드에 복사했습니다.');
  });

  Future<void> _sendToCall() => _run((api, messenger) async {
    final canShow = LiveCallController.canSendImage(
      _item.mimeType,
      _item.sizeBytes,
    );
    final image = canShow
        ? _bytes ?? await api.downloadLiveFileBytes(_item.id)
        : null;
    final sent = widget.liveCall.sendFileToCall(_item, imageBytes: image);
    if (!messenger.mounted) return;
    if (sent) {
      _showMessage(messenger, '${_item.name} 파일을 통화로 보냈습니다.');
    } else {
      showGoogleError(messenger, '통화로 보내지 못했습니다.');
    }
  });

  Future<void> _dispatch() async {
    final request = await showModalBottomSheet<_DispatchRequest>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _DispatchSheet(
        liveCall: widget.liveCall,
        item: _item,
        projects: widget.projects,
        nodes: widget.nodes,
      ),
    );
    if (request == null || !mounted) return;
    await _run((api, messenger) async {
      final result = await api.dispatchLiveFile(
        _item.id,
        projectId: request.project.id,
        nodeId: request.project.nodeId,
        mode: request.mode,
        instruction: request.instruction,
      );
      if (!messenger.mounted) return;
      _showMessage(
        messenger,
        result.message.isEmpty
            ? '${request.project.name} 프로젝트로 보냈습니다.'
            : result.message,
      );
    });
  }

  Future<void> _delete() async {
    final confirmed = await confirmGoogleAction(
      context,
      title: '파일 삭제',
      message: '${_item.displayName}을(를) 보관함에서 삭제할까요?',
      confirmLabel: '삭제',
    );
    if (!confirmed || !mounted) return;
    await _run((api, _) async {
      await api.deleteLiveFile(_item.id);
      if (mounted) Navigator.of(context).pop();
    });
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _editor,
      builder: (context, _) => PopScope(
        canPop: !_dirty,
        onPopInvokedWithResult: (didPop, _) async {
          if (didPop) return;
          final navigator = Navigator.of(context);
          if (await _confirmDiscard() && mounted) {
            setState(() => _editing = false);
            navigator.pop();
          }
        },
        child: Scaffold(
          appBar: AppBar(
            title: Text(_item.displayName, style: googleScreenTitleStyle),
            actions: [
              if (_editing) ...[
                TextButton(
                  key: const Key('live_file.cancel_edit_button'),
                  onPressed: _busy ? null : _stopEditing,
                  child: const Text('취소'),
                ),
                TextButton(
                  key: const Key('live_file.save_button'),
                  onPressed: _busy ? null : _save,
                  child: const Text('저장'),
                ),
              ] else if (_text != null)
                TextButton(
                  key: const Key('live_file.edit_button'),
                  onPressed: _busy ? null : _startEditing,
                  child: const Text('편집'),
                ),
            ],
          ),
          body: SafeArea(
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 720),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (_busy) const LinearProgressIndicator(minHeight: 2),
                    Expanded(child: _buildContent()),
                    if (!_editing) _buildActions(),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildContent() {
    if (_loading) return const Center(child: CircularProgressIndicator());
    final error = _error;
    if (error != null) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Padding(
              padding: const EdgeInsets.all(16),
              child: Text(
                error,
                textAlign: TextAlign.center,
                style: const TextStyle(color: KameColors.danger),
              ),
            ),
            TextButton(onPressed: _load, child: const Text('다시 시도')),
          ],
        ),
      );
    }
    if (_editing) {
      return Padding(
        padding: const EdgeInsets.all(16),
        child: TextField(
          key: const Key('live_file.editor'),
          controller: _editor,
          readOnly: _busy,
          expands: true,
          maxLines: null,
          textAlignVertical: TextAlignVertical.top,
          keyboardType: TextInputType.multiline,
          style: const TextStyle(fontSize: 14, height: 1.45),
        ),
      );
    }
    final bytes = _bytes;
    if (bytes != null) {
      return InteractiveViewer(
        maxScale: 5,
        child: Image.memory(
          bytes,
          key: const Key('live_file.image'),
          fit: BoxFit.contain,
          errorBuilder: (_, _, _) => const Center(
            child: Text(
              '이 이미지는 미리 볼 수 없습니다.',
              style: TextStyle(color: KameColors.muted),
            ),
          ),
        ),
      );
    }
    final text = _text;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        if (text != null) ...[
          _FileFacts(file: _item),
          const SizedBox(height: 14),
          KameMarkdown(data: text),
        ] else
          KameSectionCard(
            key: const Key('live_file.metadata'),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(_fileIcon(_item), size: 34, color: KameColors.shell),
                const SizedBox(height: 10),
                SelectableText(_item.name),
                const SizedBox(height: 6),
                Text(
                  _item.mimeType,
                  style: const TextStyle(
                    color: KameColors.muted,
                    fontSize: 12.5,
                  ),
                ),
                const SizedBox(height: 8),
                _FileFacts(file: _item),
              ],
            ),
          ),
      ],
    );
  }

  Widget _buildActions() {
    Widget action(
      String id,
      IconData icon,
      String label,
      VoidCallback onPressed, {
      Color? color,
    }) => OutlinedButton.icon(
      key: Key('live_file.$id'),
      style: OutlinedButton.styleFrom(
        foregroundColor: color,
        visualDensity: VisualDensity.compact,
      ),
      onPressed: _busy || _loading ? null : onPressed,
      icon: Icon(icon, size: 17),
      label: Text(label),
    );

    return Container(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 12),
      decoration: const BoxDecoration(
        color: KameColors.panel,
        border: Border(top: BorderSide(color: KameColors.line)),
      ),
      child: ListenableBuilder(
        listenable: widget.liveCall,
        builder: (context, _) => Wrap(
          spacing: 8,
          runSpacing: 4,
          children: [
            if (canSaveToDownloads)
              action(
                'download_button',
                Icons.download_outlined,
                '저장',
                _download,
              ),
            // For its own place on the screen, which an iPad needs.
            Builder(
              builder: (context) => action(
                'share_button',
                Icons.ios_share,
                canSaveToDownloads ? '공유' : '공유 / 저장',
                () => _share(shareOrigin(context)),
              ),
            ),
            if (_text != null)
              action('copy_button', Icons.copy, '복사', _copy),
            action(
              'dispatch_button',
              Icons.send_outlined,
              '프로젝트로 보내기',
              _dispatch,
            ),
            if (widget.liveCall.isLive)
              action(
                'send_to_call_button',
                Icons.call_outlined,
                '통화로 보내기',
                _sendToCall,
              ),
            action(
              'delete_button',
              Icons.delete_outline,
              '삭제',
              _delete,
              color: KameColors.danger,
            ),
          ],
        ),
      ),
    );
  }
}

typedef _DispatchRequest = ({
  Project project,
  String mode,
  String? instruction,
});

class _DispatchSheet extends StatefulWidget {
  const _DispatchSheet({
    required this.liveCall,
    required this.item,
    required this.projects,
    required this.nodes,
  });

  final LiveCallController liveCall;
  final LiveFileItem item;
  final List<Project> projects;
  final List<Node> nodes;

  @override
  State<_DispatchSheet> createState() => _DispatchSheetState();
}

class _DispatchSheetState extends State<_DispatchSheet> {
  final TextEditingController _instruction = TextEditingController();
  late List<Project> _projects = widget.projects;
  late bool _loading = _projects.isEmpty;
  Project? _selected;
  String _mode = 'chat';
  String? _error;

  @override
  void initState() {
    super.initState();
    _selected = _suggested();
    if (_loading) unawaited(_loadProjects());
  }

  @override
  void dispose() {
    _instruction.dispose();
    super.dispose();
  }

  /// The project the note was taken for.
  Project? _suggested() {
    final name = widget.item.project;
    final node = widget.item.node;
    if (name == null || name.isEmpty) return null;
    final matches = _projects.where((p) => p.name == name || p.id == name);
    if (node == null || node.isEmpty) {
      // The same project on several nodes is for the user to choose from.
      return matches.length == 1 ? matches.first : null;
    }
    return matches
        .where((p) => p.nodeId == node || _nodeName(p) == node)
        .firstOrNull;
  }

  Future<void> _loadProjects() async {
    try {
      final projects = await _requireApi(widget.liveCall).listProjects();
      if (!mounted) return;
      setState(() {
        _projects = projects;
        _selected = _suggested();
      });
    } catch (e) {
      if (mounted) setState(() => _error = googleErrorText(e));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  String _nodeName(Project project) =>
      widget.nodes.where((n) => n.id == project.nodeId).firstOrNull?.name ??
      project.nodeId;

  void _submit() {
    final project = _selected;
    if (project == null) return;
    final instruction = _instruction.text.trim();
    Navigator.of(context).pop<_DispatchRequest>((
      project: project,
      mode: _mode,
      instruction: instruction.isEmpty ? null : instruction,
    ));
  }

  @override
  Widget build(BuildContext context) {
    final media = MediaQuery.of(context);
    return Padding(
      padding: EdgeInsets.only(bottom: media.viewInsets.bottom),
      child: SafeArea(
        child: ConstrainedBox(
          constraints: BoxConstraints(maxHeight: media.size.height * 0.75),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 12),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Text('프로젝트로 보내기', style: googleScreenTitleStyle),
                const SizedBox(height: 12),
                SegmentedButton<String>(
                  segments: const [
                    ButtonSegment(value: 'chat', label: Text('채팅')),
                    ButtonSegment(value: 'worker', label: Text('워커')),
                  ],
                  selected: {_mode},
                  onSelectionChanged: (value) =>
                      setState(() => _mode = value.first),
                ),
                const SizedBox(height: 8),
                Flexible(child: _buildProjects()),
                const SizedBox(height: 8),
                TextField(
                  key: const Key('live_file.dispatch.instruction'),
                  controller: _instruction,
                  minLines: 1,
                  maxLines: 3,
                  decoration: const InputDecoration(
                    hintText: '추가 지시 (선택)',
                    isDense: true,
                  ),
                ),
                const SizedBox(height: 12),
                FilledButton(
                  key: const Key('live_file.dispatch.submit'),
                  onPressed: _selected == null ? null : _submit,
                  child: const Text('보내기'),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildProjects() {
    if (_loading) {
      return const Padding(
        padding: EdgeInsets.all(20),
        child: Center(child: CircularProgressIndicator()),
      );
    }
    if (_projects.isEmpty) {
      return Padding(
        padding: const EdgeInsets.all(20),
        child: Text(
          _error ?? '프로젝트가 없습니다',
          textAlign: TextAlign.center,
          style: TextStyle(
            color: _error == null ? KameColors.muted : KameColors.danger,
          ),
        ),
      );
    }
    return Material(
      type: MaterialType.transparency,
      child: ListView(
        shrinkWrap: true,
        children: [
          for (final project in _projects)
            ListTile(
              key: Key('live_file.dispatch.project.${project.id}'),
              dense: true,
              contentPadding: const EdgeInsets.symmetric(horizontal: 4),
              selected: project.id == _selected?.id,
              title: Text(project.name),
              subtitle: Text(_nodeName(project)),
              trailing: project.id == _selected?.id
                  ? const Icon(Icons.check, size: 18)
                  : null,
              onTap: () => setState(() => _selected = project),
            ),
        ],
      ),
    );
  }
}
