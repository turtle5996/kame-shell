import 'dart:typed_data';

import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/services/kame_api.dart';

/// The live box in memory, for the API fakes of the tests.
mixin FakeLiveFiles implements KameApi {
  final List<LiveFileItem> liveFiles = [];
  final Map<String, String> liveTexts = {};
  final Map<String, Uint8List> liveBytes = {};
  final List<Map<String, Object?>> dispatched = [];

  @override
  Future<List<LiveFileItem>> listLiveFiles() async => List.of(liveFiles);

  @override
  Future<LiveFileDetail> getLiveFile(String id) async => LiveFileDetail(
    item: liveFiles.firstWhere((f) => f.id == id),
    text: liveTexts[id],
  );

  @override
  Future<LiveFileItem> uploadLiveFile({
    required String name,
    required String mimeType,
    required Uint8List bytes,
    String? title,
  }) async {
    final item = LiveFileItem(
      id: 'up-${liveFiles.length + 1}',
      name: name,
      title: title,
      kind: 'file',
      source: 'user',
      mimeType: mimeType,
      sizeBytes: bytes.length,
      createdAt: '2026-12-31T02:00:00Z',
      updatedAt: '2026-12-31T02:00:00Z',
    );
    liveFiles.insert(0, item);
    liveBytes[item.id] = bytes;
    return item;
  }

  @override
  Future<LiveFileDetail> updateLiveFile(String id, String content) async {
    liveTexts[id] = content;
    return getLiveFile(id);
  }

  @override
  Future<Uint8List> downloadLiveFileBytes(String id) async =>
      liveBytes[id] ?? Uint8List(0);

  @override
  Future<void> deleteLiveFile(String id) async =>
      liveFiles.removeWhere((f) => f.id == id);

  @override
  Future<DispatchLiveFileResponse> dispatchLiveFile(
    String id, {
    String? projectId,
    String? nodeId,
    String mode = 'chat',
    String? instruction,
  }) async {
    dispatched.add({
      'id': id,
      'project_id': projectId,
      'node_id': nodeId,
      'mode': mode,
      'instruction': instruction,
    });
    return DispatchLiveFileResponse(mode: mode, message: '전달했습니다');
  }
}
