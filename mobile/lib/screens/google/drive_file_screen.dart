import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'google_common.dart';
import 'google_files.dart';

enum _Preview { image, text, none }

bool _isWorkspace(String mime) => mime.startsWith('application/vnd.google-apps.');

/// The same types that the server reads as text.
bool _isText(String mime) =>
    mime.startsWith('text/') ||
    const ['json', 'xml', 'yaml', 'javascript'].any(mime.endsWith);

String _typeLabel(String mime) => switch (mime) {
  'application/vnd.google-apps.document' => 'Google 문서',
  'application/vnd.google-apps.spreadsheet' => 'Google 스프레드시트',
  'application/vnd.google-apps.presentation' => 'Google 프레젠테이션',
  'application/pdf' => 'PDF 문서',
  'application/zip' || 'application/x-zip-compressed' => 'ZIP 압축 파일',
  _ when mime.startsWith('video/') => '동영상 (${mime.split('/').last})',
  _ when mime.startsWith('audio/') => '오디오 (${mime.split('/').last})',
  _ when mime.startsWith('image/') => '이미지 (${mime.split('/').last})',
  _ => mime.isEmpty ? '알 수 없음' : mime,
};

IconData _typeIcon(String mime) => switch (mime) {
  'application/pdf' => Icons.picture_as_pdf_outlined,
  _ when mime.contains('zip') => Icons.folder_zip_outlined,
  _ when mime.startsWith('video/') => Icons.movie_outlined,
  _ when mime.startsWith('audio/') => Icons.audiotrack_outlined,
  _ when mime.startsWith('image/') => Icons.image_outlined,
  _ => Icons.insert_drive_file_outlined,
};

class DriveFileScreen extends StatefulWidget {
  const DriveFileScreen({
    super.key,
    required this.controller,
    required this.item,
  });

  final AppController controller;
  final DriveItem item;

  @override
  State<DriveFileScreen> createState() => _DriveFileScreenState();
}

class _DriveFileScreenState extends State<DriveFileScreen> {
  MediaPayload? _media;
  String? _text;
  String? _error;
  bool _loading = false;
  bool _sharing = false;

  DriveItem get _item => widget.item;
  late final String _mime = baseMimeType(_item.mimeType);
  late final _Preview _preview = isPreviewableImageMime(_mime)
      ? _Preview.image
      : _isWorkspace(_mime) || _isText(_mime)
      ? _Preview.text
      : _Preview.none;

  @override
  void initState() {
    super.initState();
    if (_preview != _Preview.none) unawaited(_load());
  }

  Future<MediaPayload> _download() async {
    final api = widget.controller.api;
    if (api == null) throw const ApiException('연결된 서버가 없습니다.');
    return _media ??= await api.downloadDriveMedia(_item.id);
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      if (_preview == _Preview.image) {
        await _download();
      } else {
        final reply = await widget.controller.googleAction({
          'action': 'read_file',
          'id': _item.id,
        });
        _text = stripAiWarning(reply.text);
      }
    } catch (e) {
      _error = googleErrorText(e);
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _share(Rect? origin) async {
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _sharing = true);
    try {
      final media = await _download();
      if (!mounted) return;
      await shareGoogleFile(
        media,
        name: _item.name,
        mimeType: _item.mimeType,
        origin: origin,
      );
    } catch (e) {
      showGoogleError(messenger, '다운로드 실패: ${googleErrorText(e)}');
    } finally {
      if (mounted) setState(() => _sharing = false);
    }
  }

  Future<void> _openLink() async {
    final messenger = ScaffoldMessenger.of(context);
    if (!await openExternally(_item.link!)) {
      showGoogleError(messenger, '브라우저를 열지 못했습니다.');
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(
          _item.name,
          overflow: TextOverflow.ellipsis,
          style: googleScreenTitleStyle,
        ),
        actions: [
          if (_item.link != null)
            IconButton(
              key: const Key('google.drive.file.open'),
              tooltip: '외부 브라우저로 열기',
              onPressed: _openLink,
              icon: const Icon(Icons.open_in_new, size: 20),
            ),
          if (!_isWorkspace(_mime))
            GoogleShareButton(
              key: const Key('google.drive.file.share'),
              busy: _sharing,
              onShare: _share,
            ),
        ],
      ),
      body: _buildBody(),
    );
  }

  Widget _buildBody() {
    if (_preview == _Preview.none) return _buildInfo();
    if (_loading) {
      return const Center(
        child: CircularProgressIndicator(color: KameColors.shell),
      );
    }
    if (_error != null) {
      return Align(
        alignment: Alignment.topCenter,
        child: GoogleErrorBanner(message: _error!, onRetry: _load),
      );
    }
    if (_preview == _Preview.image) return ZoomableImage(payload: _media!);
    final text = _text ?? '';
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 12, 18, 28),
      child: SafeArea(
        top: false,
        child: SizedBox(
          width: double.infinity,
          child: SelectableText(
            text.isEmpty ? '(내용 없음)' : text,
            style: const TextStyle(
              color: KameColors.text,
              fontSize: 14,
              height: 1.5,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildInfo() {
    final size = formatBytes(_item.size);
    return ListView(
      padding: const EdgeInsets.all(20),
      children: [
        KameSectionCard(
          padding: const EdgeInsets.all(20),
          child: Column(
            children: [
              Icon(_typeIcon(_mime), size: 52, color: KameColors.shell),
              const SizedBox(height: 14),
              Text(
                _item.name,
                textAlign: TextAlign.center,
                style: const TextStyle(
                  fontSize: 16,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 18),
              KameKeyValueRow(label: '형식', value: _typeLabel(_mime)),
              if (size.isNotEmpty) ...[
                const SizedBox(height: 8),
                KameKeyValueRow(label: '크기', value: size),
              ],
              if (_item.modifiedAt.isNotEmpty) ...[
                const SizedBox(height: 8),
                KameKeyValueRow(
                  label: '수정일',
                  value: formatShortDateTime(_item.modifiedAt),
                ),
              ],
              const SizedBox(height: 20),
              SizedBox(
                width: double.infinity,
                child: Builder(
                  builder: (context) => FilledButton.icon(
                    key: const Key('google.drive.file.download'),
                    onPressed: _sharing
                        ? null
                        : () => _share(shareOrigin(context)),
                    icon: const Icon(Icons.download_outlined, size: 19),
                    label: Text(_sharing ? '다운로드 중…' : '다운로드 / 공유'),
                  ),
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}
