import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:mime/mime.dart';

/// The most the server takes for one file.
const int maxLiveFileBytes = 100 * 1024 * 1024;

const String liveFileTooLargeMessage = '100MB 이하의 파일만 올릴 수 있습니다.';

class PickedLocalFile {
  const PickedLocalFile({
    required this.name,
    required this.mimeType,
    required this.bytes,
  });

  final String name;
  final String mimeType;
  final Uint8List bytes;
}

class LiveFileTooLargeException implements Exception {
  const LiveFileTooLargeException();

  @override
  String toString() => liveFileTooLargeMessage;
}

/// Lets the user choose a file; null if they changed their mind.
typedef LiveFilePicker = Future<PickedLocalFile?> Function();

Future<PickedLocalFile?> pickLocalFile() async {
  final file = await FilePicker.pickFile();
  if (file == null) return null;
  // Before it is read, as a video could fill up the memory.
  if ((await file.length() ?? 0) > maxLiveFileBytes) {
    throw const LiveFileTooLargeException();
  }
  return PickedLocalFile(
    name: file.name,
    mimeType: lookupMimeType(file.name) ?? 'application/octet-stream',
    bytes: await file.readAsBytes(),
  );
}
