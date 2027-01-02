import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';
import 'package:share_plus/share_plus.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../services/kame_api.dart';
import '../../theme/kame_theme.dart';
import 'google_common.dart';

String googleErrorText(Object error) =>
    error is ApiException ? error.message : error.toString();

void showGoogleError(ScaffoldMessengerState messenger, String message) {
  messenger.showSnackBar(
    SnackBar(
      content: Text(message, style: const TextStyle(color: KameColors.danger)),
    ),
  );
}

/// A name that is safe as a single path segment, with its extension kept.
String safeFileName(String name) {
  var safe = name
      .replaceAll(RegExp(r'[\u0000-\u001f\u007f/\\:*?"<>|]'), '_')
      .trim()
      .replaceFirst(RegExp(r'^\.+'), '');
  if (safe.isEmpty) safe = 'file';
  // File systems allow 255 bytes, and a character can take 4.
  const max = 60;
  if (safe.runes.length <= max) return safe;
  final dot = safe.lastIndexOf('.');
  final extension = dot > 0 && safe.length - dot <= 10
      ? safe.substring(dot)
      : '';
  final stem = safe.substring(0, safe.length - extension.length).runes;
  return String.fromCharCodes(stem.take(max - extension.runes.length)) +
      extension;
}

/// Where the share sheet of an iPad points to. Read it before any `await`.
Rect? shareOrigin(BuildContext context) {
  final box = context.findRenderObject();
  if (box is! RenderBox || !box.hasSize || box.size.isEmpty) return null;
  return box.localToGlobal(Offset.zero) & box.size;
}

const _fileSaveChannel = MethodChannel('com.kameshell.kame_mobile/files');

bool get canSaveToDownloads => !kIsWeb && Platform.isAndroid;

/// Saves a file directly to the device Downloads folder on Android.
/// Returns the saved display name.
Future<String> saveFileToDownloads(
  MediaPayload payload, {
  required String name,
  required String mimeType,
}) async {
  final root = Directory(
    '${(await getTemporaryDirectory()).path}/kame_download',
  );
  await root.create(recursive: true);
  final directory = await root.createTemp('d');
  final safeName = safeFileName(name);
  final path = '${directory.path}/$safeName';
  final file = File(path);
  try {
    await file.writeAsBytes(payload.bytes, flush: true);
    final mime = baseMimeType(mimeType.isEmpty ? payload.contentType : mimeType);
    final response = await _fileSaveChannel.invokeMapMethod<String, dynamic>(
      'saveToDownloads',
      {
        'path': path,
        'name': safeName,
        'mimeType': mime.isEmpty ? 'application/octet-stream' : mime,
      },
    );
    final savedName = response?['name'];
    return savedName is String && savedName.isNotEmpty ? savedName : safeName;
  } finally {
    try {
      if (await directory.exists()) await directory.delete(recursive: true);
    } on FileSystemException {
      // Only a temporary copy.
    }
  }
}

/// Offers a file to save or to send to another app.
Future<void> shareGoogleFile(
  MediaPayload payload, {
  required String name,
  required String mimeType,
  Rect? origin,
}) async {
  final root = Directory('${(await getTemporaryDirectory()).path}/kame_share');
  // Of the files shared before, none is needed any more.
  try {
    if (await root.exists()) await root.delete(recursive: true);
  } on FileSystemException {
    // It is only a clean-up.
  }
  await root.create(recursive: true);
  final directory = await root.createTemp('f');
  final path = '${directory.path}/${safeFileName(name)}';
  await File(path).writeAsBytes(payload.bytes, flush: true);
  final mime = baseMimeType(mimeType.isEmpty ? payload.contentType : mimeType);
  await SharePlus.instance.share(
    ShareParams(
      files: [
        XFile(
          path,
          name: name,
          mimeType: mime.isEmpty ? 'application/octet-stream' : mime,
        ),
      ],
      sharePositionOrigin: origin,
    ),
  );
}

/// Opens web and mail addresses in their own app, and nothing else.
Future<bool> openExternally(String url) async {
  final uri = Uri.tryParse(url);
  if (uri == null || !const {'http', 'https', 'mailto'}.contains(uri.scheme)) {
    return false;
  }
  try {
    return await launchUrl(uri, mode: LaunchMode.externalApplication);
  } catch (_) {
    return false;
  }
}

/// An image on a dark ground, to pinch or double-tap to zoom.
class ZoomableImage extends StatefulWidget {
  const ZoomableImage({super.key, required this.payload});

  final MediaPayload payload;

  @override
  State<ZoomableImage> createState() => _ZoomableImageState();
}

class _ZoomableImageState extends State<ZoomableImage> {
  static const double _doubleTapScale = 2.5;

  final TransformationController _transform = TransformationController();
  late final MemoryImage _image = MemoryImage(widget.payload.bytes);
  late final ImageStreamListener _listener = ImageStreamListener(
    (info, _) {
      final size = '${info.image.width} × ${info.image.height}';
      info.dispose();
      if (mounted && size != _dimensions) setState(() => _dimensions = size);
    },
    // The image itself shows the error.
    onError: (_, _) {},
  );
  ImageStream? _stream;
  String? _dimensions;
  Offset _tapAt = Offset.zero;

  @override
  void initState() {
    super.initState();
    _stream = _image.resolve(ImageConfiguration.empty)..addListener(_listener);
  }

  @override
  void dispose() {
    _stream?.removeListener(_listener);
    _transform.dispose();
    super.dispose();
  }

  void _toggleZoom() {
    if (_transform.value.getMaxScaleOnAxis() > 1.01) {
      _transform.value = Matrix4.identity();
      return;
    }
    final shift = -_tapAt * (_doubleTapScale - 1);
    _transform.value = Matrix4.identity()
      ..translateByDouble(shift.dx, shift.dy, 0, 1)
      ..scaleByDouble(_doubleTapScale, _doubleTapScale, 1, 1);
  }

  @override
  Widget build(BuildContext context) {
    final info = [
      ?_dimensions,
      formatBytes(widget.payload.bytes.length),
    ].join(' · ');
    return ColoredBox(
      color: Colors.black,
      child: Column(
        children: [
          Expanded(
            child: GestureDetector(
              onDoubleTapDown: (details) => _tapAt = details.localPosition,
              onDoubleTap: _toggleZoom,
              child: InteractiveViewer(
                transformationController: _transform,
                minScale: 1.0,
                maxScale: 5.0,
                child: SizedBox.expand(
                  child: Image(
                    image: _image,
                    fit: BoxFit.contain,
                    gaplessPlayback: true,
                    errorBuilder: (_, _, _) => const Center(
                      child: Text(
                        '이 이미지는 미리 볼 수 없습니다.',
                        style: TextStyle(color: KameColors.muted),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
          SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 10),
              child: Text(
                info,
                key: const Key('google.image.info'),
                style: const TextStyle(color: KameColors.muted, fontSize: 12),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// The share button of an app bar, which turns while a file is loaded.
class GoogleShareButton extends StatelessWidget {
  const GoogleShareButton({
    super.key,
    required this.busy,
    required this.onShare,
  });

  final bool busy;
  final void Function(Rect? origin) onShare;

  @override
  Widget build(BuildContext context) {
    return IconButton(
      tooltip: '다운로드 / 공유',
      onPressed: busy ? null : () => onShare(shareOrigin(context)),
      icon: busy
          ? const SizedBox(
              width: 18,
              height: 18,
              child: CircularProgressIndicator(
                strokeWidth: 2,
                color: KameColors.shell,
              ),
            )
          : const Icon(Icons.download_outlined, size: 21),
    );
  }
}

const TextStyle googleScreenTitleStyle = TextStyle(
  color: KameColors.text,
  fontSize: 16,
  fontWeight: FontWeight.w700,
);
