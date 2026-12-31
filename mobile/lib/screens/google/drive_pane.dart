import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'drive_file_screen.dart';
import 'google_common.dart';

class _FolderCrumb {
  const _FolderCrumb({required this.id, required this.name});

  final String id;
  final String name;
}

class DrivePane extends StatefulWidget {
  const DrivePane({
    super.key,
    required this.controller,
    required this.account,
  });

  final AppController controller;
  final GoogleAccount account;

  @override
  State<DrivePane> createState() => _DrivePaneState();
}

class _DrivePaneState extends State<DrivePane> {
  final TextEditingController _searchController = TextEditingController();
  List<_FolderCrumb> _breadcrumbs = const [
    _FolderCrumb(id: 'root', name: '내 드라이브'),
  ];
  List<DriveItem> _items = const [];
  String? _nextPageToken;
  final Set<String> _selectedIds = {};
  bool _loading = false;
  bool _loadingMore = false;
  bool _mutating = false;
  String? _error;

  _FolderCrumb get _currentFolder => _breadcrumbs.last;
  bool get _isTrashView => _currentFolder.id == 'trash';
  bool get _isSearching => _searchController.text.trim().isNotEmpty;
  bool get _canModify => widget.account.driveModify == true;
  bool get _selecting => _selectedIds.isNotEmpty;

  @override
  void initState() {
    super.initState();
    if (widget.account.drive) {
      unawaited(_loadFiles());
    }
  }

  @override
  void didUpdateWidget(covariant DrivePane oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.account.drive && widget.account.drive) {
      unawaited(_loadFiles());
    }
  }

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  Future<void> _loadFiles({bool loadMore = false}) async {
    if (!mounted) return;
    setState(() {
      if (loadMore) {
        _loadingMore = true;
      } else {
        _loading = true;
        _error = null;
        _selectedIds.clear();
      }
    });

    final query = _searchController.text.trim();
    try {
      final reply = await widget.controller.googleAction({
        'action': 'drive',
        if (query.isNotEmpty) 'query': query,
        if (query.isEmpty) 'folder_id': _currentFolder.id,
        'limit': 50,
        if (loadMore && _nextPageToken != null) 'page_token': _nextPageToken,
      });
      if (!mounted) return;
      setState(() {
        _items = loadMore ? [..._items, ...reply.files] : reply.files;
        _nextPageToken = reply.nextPageToken;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = e is ApiException ? e.message : e.toString());
    } finally {
      if (mounted) {
        setState(() {
          _loading = false;
          _loadingMore = false;
        });
      }
    }
  }

  void _switchRoot(String id, String name) {
    _searchController.clear();
    setState(() {
      _breadcrumbs = [_FolderCrumb(id: id, name: name)];
    });
    unawaited(_loadFiles());
  }

  void _openFolder(DriveItem item) {
    if (!item.isFolder || _isTrashView) return;
    _searchController.clear();
    setState(() {
      _breadcrumbs = [
        ..._breadcrumbs,
        _FolderCrumb(id: item.id, name: item.name),
      ];
    });
    unawaited(_loadFiles());
  }

  void _openFile(DriveItem item) {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) =>
            DriveFileScreen(controller: widget.controller, item: item),
      ),
    );
  }

  void _jumpToBreadcrumb(int index) {
    if (index == _breadcrumbs.length - 1 && !_isSearching) return;
    _searchController.clear();
    setState(() {
      _breadcrumbs = _breadcrumbs.sublist(0, index + 1);
    });
    unawaited(_loadFiles());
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

  Future<void> _bulkTrash(bool trash) async {
    if (!_canModify) {
      _showModifyPermissionWarning();
      return;
    }
    final ids = _selectedIds.toList();
    if (ids.isEmpty) return;

    setState(() => _mutating = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({
        'action': 'modify_drive',
        'ids': ids,
        'trash': trash,
      });
      if (!mounted) return;
      messenger.showSnackBar(
        SnackBar(content: Text('${ids.length}건 ${trash ? '휴지통 이동' : '복원'} 완료')),
      );
      await _loadFiles();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '드라이브 처리 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _mutating = false);
    }
  }

  Future<void> _openMovePicker() async {
    if (!_canModify) {
      _showModifyPermissionWarning();
      return;
    }
    final ids = _selectedIds.toList();
    if (ids.isEmpty) return;

    final targetFolderId = await showModalBottomSheet<String>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _MoveFolderSheet(
        controller: widget.controller,
        excludedIds: _selectedIds,
      ),
    );
    if (targetFolderId == null || !mounted) return;

    setState(() => _mutating = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({
        'action': 'modify_drive',
        'ids': ids,
        'move_to': targetFolderId,
      });
      if (!mounted) return;
      messenger.showSnackBar(
        SnackBar(content: Text('${ids.length}건 이동 완료')),
      );
      await _loadFiles();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            '이동 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    } finally {
      if (mounted) setState(() => _mutating = false);
    }
  }

  Future<void> _emptyTrash() async {
    if (!_canModify) {
      _showModifyPermissionWarning();
      return;
    }
    final confirmed = await confirmGoogleAction(
      context,
      title: '드라이브 휴지통 비우기',
      message: '휴지통의 모든 파일과 폴더가 영구 삭제됩니다. 계속할까요?',
      confirmLabel: '비우기',
    );
    if (!confirmed || !mounted) return;

    setState(() => _mutating = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.googleAction({'action': 'empty_drive_trash'});
      if (!mounted) return;
      messenger.showSnackBar(
        const SnackBar(content: Text('드라이브 휴지통을 비웠습니다.')),
      );
      await _loadFiles();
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

  void _showModifyPermissionWarning() {
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text(
          '드라이브 정리 권한이 필요합니다.',
          style: TextStyle(color: KameColors.warn),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.account.drive) {
      return const GoogleGuidanceState(
        icon: Icons.folder_off_outlined,
        title: '드라이브 권한이 필요합니다',
        message: '연결된 Google 계정에 드라이브 접근 권한이 없습니다. 데스크톱 설정에서 권한을 다시 연결해 주세요.',
      );
    }

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 6),
          child: TextField(
            key: const Key('google.drive.search'),
            controller: _searchController,
            textInputAction: TextInputAction.search,
            onSubmitted: (_) => _loadFiles(),
            decoration: InputDecoration(
              hintText: '파일 검색...',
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
                        unawaited(_loadFiles());
                      },
                    )
                  : null,
            ),
            onChanged: (_) => setState(() {}),
          ),
        ),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 6),
          child: Row(
            children: [
              _RootChip(
                key: const Key('google.drive.root'),
                label: '내 드라이브',
                selected: _breadcrumbs.first.id == 'root',
                onTap: () => _switchRoot('root', '내 드라이브'),
              ),
              _RootChip(
                key: const Key('google.drive.shared'),
                label: '공유 문서함',
                selected: _breadcrumbs.first.id == 'sharedWithMe',
                onTap: () => _switchRoot('sharedWithMe', '공유 문서함'),
              ),
              _RootChip(
                key: const Key('google.drive.trash'),
                label: '휴지통',
                selected: _breadcrumbs.first.id == 'trash',
                onTap: () => _switchRoot('trash', '휴지통'),
              ),
            ],
          ),
        ),
        if (!_isSearching && _breadcrumbs.length > 1)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.fromLTRB(12, 0, 16, 6),
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  IconButton(
                    tooltip: '상위 폴더',
                    icon: const Icon(Icons.arrow_back, size: 18),
                    visualDensity: VisualDensity.compact,
                    onPressed: () =>
                        _jumpToBreadcrumb(_breadcrumbs.length - 2),
                  ),
                  for (var i = 0; i < _breadcrumbs.length; i++) ...[
                    if (i > 0)
                      const Icon(
                        Icons.chevron_right,
                        size: 16,
                        color: KameColors.muted,
                      ),
                    InkWell(
                      borderRadius: BorderRadius.circular(6),
                      onTap: () => _jumpToBreadcrumb(i),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 6,
                          vertical: 4,
                        ),
                        child: Text(
                          _breadcrumbs[i].name,
                          style: TextStyle(
                            fontSize: 12.5,
                            fontWeight: i == _breadcrumbs.length - 1
                                ? FontWeight.w700
                                : FontWeight.w400,
                            color: i == _breadcrumbs.length - 1
                                ? KameColors.text
                                : KameColors.shell,
                          ),
                        ),
                      ),
                    ),
                  ],
                ],
              ),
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
                    '휴지통 항목은 영구 삭제할 수 있습니다.',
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
                  key: const Key('google.drive.empty_trash'),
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
        if (_selecting) _buildBulkBar(),
        if (_error != null)
          GoogleErrorBanner(message: _error!, onRetry: _loadFiles),
        Expanded(
          child: RefreshIndicator(
            color: KameColors.shell,
            backgroundColor: KameColors.raised,
            onRefresh: _loadFiles,
            child: _loading && _items.isEmpty
                ? const Center(
                    child: CircularProgressIndicator(color: KameColors.shell),
                  )
                : _items.isEmpty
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
                                  Icons.folder_open_outlined,
                                  size: 32,
                                  color: KameColors.muted,
                                ),
                                const SizedBox(height: 10),
                                Text(
                                  _isTrashView
                                      ? '휴지통이 비어 있습니다'
                                      : '파일이 없습니다',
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
                        itemCount:
                            _items.length + (_nextPageToken != null ? 1 : 0),
                        separatorBuilder: (_, _) => const SizedBox(height: 8),
                        itemBuilder: (context, index) {
                          if (index >= _items.length) {
                            return Center(
                              child: OutlinedButton(
                                onPressed: _loadingMore
                                    ? null
                                    : () => _loadFiles(loadMore: true),
                                child: _loadingMore
                                    ? const SizedBox(
                                        width: 16,
                                        height: 16,
                                        child: CircularProgressIndicator(
                                          strokeWidth: 2,
                                          color: KameColors.shell,
                                        ),
                                      )
                                    : const Text('더 보기'),
                              ),
                            );
                          }
                          final item = _items[index];
                          final selected = _selectedIds.contains(item.id);
                          return _DriveRow(
                            item: item,
                            selected: selected,
                            isTrash: _isTrashView,
                            onTap: () {
                              if (_selecting || (item.isFolder && _isTrashView)) {
                                _toggleSelect(item.id);
                              } else if (item.isFolder) {
                                _openFolder(item);
                              } else {
                                _openFile(item);
                              }
                            },
                            onToggleSelect: () => _toggleSelect(item.id),
                          );
                        },
                      ),
          ),
        ),
      ],
    );
  }

  Widget _buildBulkBar() {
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
          if (!_isTrashView)
            TextButton.icon(
              key: const Key('google.drive.bulk.move'),
              onPressed: _mutating ? null : _openMovePicker,
              style: TextButton.styleFrom(
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                minimumSize: Size.zero,
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
              icon: const Icon(Icons.drive_file_move_outlined, size: 17),
              label: const Text('이동', style: TextStyle(fontSize: 12)),
            ),
          TextButton.icon(
            key: const Key('google.drive.bulk.trash'),
            onPressed: _mutating ? null : () => _bulkTrash(!_isTrashView),
            style: TextButton.styleFrom(
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
              minimumSize: Size.zero,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              foregroundColor:
                  _isTrashView ? KameColors.shell : KameColors.danger,
            ),
            icon: Icon(
              _isTrashView
                  ? Icons.restore_from_trash_outlined
                  : Icons.delete_outline,
              size: 17,
            ),
            label: Text(
              _isTrashView ? '복원' : '휴지통',
              style: const TextStyle(fontSize: 12),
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

class _RootChip extends StatelessWidget {
  const _RootChip({
    super.key,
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
        side: BorderSide(color: selected ? KameColors.shell : KameColors.line),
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

class _DriveRow extends StatelessWidget {
  const _DriveRow({
    required this.item,
    required this.selected,
    required this.isTrash,
    required this.onTap,
    required this.onToggleSelect,
  });

  final DriveItem item;
  final bool selected;
  final bool isTrash;
  final VoidCallback onTap;
  final VoidCallback onToggleSelect;

  @override
  Widget build(BuildContext context) {
    final sizeLabel = formatBytes(item.size);
    final meta = <String>[
      if (item.isFolder) (isTrash ? '폴더 (휴지통)' : '폴더'),
      if (sizeLabel.isNotEmpty) sizeLabel,
      if (item.modifiedAt.isNotEmpty) formatShortDateTime(item.modifiedAt),
    ];

    return Material(
      color: selected
          ? KameColors.deep.withValues(alpha: 0.35)
          : KameColors.raised,
      borderRadius: BorderRadius.circular(13),
      child: InkWell(
        key: Key('google.drive.item.${item.id}'),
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
            children: [
              Checkbox(
                key: Key('google.drive.check.${item.id}'),
                value: selected,
                onChanged: (_) => onToggleSelect(),
                activeColor: KameColors.shell,
                checkColor: KameColors.onAccent,
                side: const BorderSide(color: KameColors.muted),
                visualDensity: VisualDensity.compact,
              ),
              Icon(
                item.isFolder
                    ? Icons.folder_outlined
                    : Icons.insert_drive_file_outlined,
                color: item.isFolder ? KameColors.shell : KameColors.muted,
                size: 22,
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      item.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 14,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    if (meta.isNotEmpty) ...[
                      const SizedBox(height: 2),
                      Text(
                        meta.join(' · '),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          color: KameColors.muted,
                          fontSize: 11.5,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              if (item.isFolder && !isTrash)
                const Icon(
                  Icons.chevron_right,
                  size: 18,
                  color: KameColors.muted,
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _MoveFolderSheet extends StatefulWidget {
  const _MoveFolderSheet({
    required this.controller,
    required this.excludedIds,
  });

  final AppController controller;
  final Set<String> excludedIds;

  @override
  State<_MoveFolderSheet> createState() => _MoveFolderSheetState();
}

class _MoveFolderSheetState extends State<_MoveFolderSheet> {
  List<_FolderCrumb> _path = const [
    _FolderCrumb(id: 'root', name: '내 드라이브'),
  ];
  List<DriveItem> _folders = const [];
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_loadFolders());
  }

  Future<void> _loadFolders() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final reply = await widget.controller.googleAction({
        'action': 'drive',
        'folder_id': _path.last.id,
        'limit': 100,
      });
      if (!mounted) return;
      setState(() {
        _folders = reply.files
            .where((f) => f.isFolder && !widget.excludedIds.contains(f.id))
            .toList();
      });
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = e is ApiException ? e.message : e.toString());
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _enter(DriveItem folder) {
    setState(() {
      _path = [..._path, _FolderCrumb(id: folder.id, name: folder.name)];
    });
    unawaited(_loadFolders());
  }

  void _up() {
    if (_path.length <= 1) return;
    setState(() => _path = _path.sublist(0, _path.length - 1));
    unawaited(_loadFolders());
  }

  @override
  Widget build(BuildContext context) {
    final current = _path.last;
    return SafeArea(
      top: false,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.sizeOf(context).height * 0.72,
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 16),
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
              const SizedBox(height: 14),
              Row(
                children: [
                  if (_path.length > 1)
                    IconButton(
                      tooltip: '상위 폴더',
                      icon: const Icon(Icons.arrow_back, size: 19),
                      onPressed: _up,
                    ),
                  Expanded(
                    child: Text(
                      '이동 위치: ${current.name}',
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 16,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              if (_error != null)
                Text(
                  _error!,
                  style: const TextStyle(color: KameColors.danger, fontSize: 12.5),
                ),
              Expanded(
                child: _loading
                    ? const Center(
                        child: CircularProgressIndicator(
                          color: KameColors.shell,
                        ),
                      )
                    : _folders.isEmpty
                        ? const Center(
                            child: Text(
                              '하위 폴더가 없습니다.',
                              style: TextStyle(
                                color: KameColors.muted,
                                fontSize: 13,
                              ),
                            ),
                          )
                        : ListView.separated(
                            keyboardDismissBehavior:
                                ScrollViewKeyboardDismissBehavior.onDrag,
                            itemCount: _folders.length,
                            separatorBuilder: (_, _) =>
                                const SizedBox(height: 6),
                            itemBuilder: (_, index) {
                              final folder = _folders[index];
                              return ListTile(
                                key: Key('google.drive.picker.${folder.id}'),
                                tileColor: KameColors.raised,
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.circular(10),
                                ),
                                leading: const Icon(
                                  Icons.folder_outlined,
                                  color: KameColors.shell,
                                ),
                                title: Text(
                                  folder.name,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                trailing: const Icon(
                                  Icons.chevron_right,
                                  color: KameColors.muted,
                                ),
                                onTap: () => _enter(folder),
                              );
                            },
                          ),
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton(
                      onPressed: () => Navigator.of(context).pop(),
                      child: const Text('취소'),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: FilledButton(
                      key: const Key('google.drive.picker.confirm'),
                      onPressed: () => Navigator.of(context).pop(current.id),
                      child: const Text('여기로 이동'),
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
