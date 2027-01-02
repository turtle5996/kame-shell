import 'dart:io';
import 'dart:typed_data';

import 'package:kame_mobile/models/app_update_models.dart';
import 'package:kame_mobile/models/models.dart';
import 'package:kame_mobile/services/kame_api.dart';

/// The live box in memory, for the API fakes of the tests.
mixin FakeLiveFiles implements KameApi {
  @override
  Future<void> controlComputer(
    String nodeId, {
    required String action,
    String? approvalId,
    String? instruction,
  }) async {}

  @override
  Future<AndroidUpdateInfo?> getLatestAndroidUpdate() async => null;

  @override
  Future<void> downloadAndroidApk(
    File dest, {
    void Function(int received, int total)? onProgress,
  }) async => throw UnsupportedError('APK');

  @override
  Future<List<ServerEndpoint>> discoverServers() async => [];
  @override
  Future<void> registerPush(
    String token,
    String platform,
    String deviceId,
    NotificationPrefs prefs,
  ) => throw UnimplementedError();
  @override
  Future<void> unregisterPush(String deviceId) => throw UnimplementedError();
  @override
  Future<bool> pushConfigured() => throw UnimplementedError();
  @override
  Future<MusicTrack> resolveMusic(String query, {bool prepare = false}) =>
      throw UnimplementedError();
  @override
  Future<MusicTrack> recommendMusic(
    MusicTrack track,
    List<String> exclude, {
    bool prepare = false,
  }) => throw UnimplementedError();
  @override
  Future<List<MusicPlaylist>> playlists() async => [];
  @override
  Future<MusicPlaylist> createPlaylist(String name) =>
      throw UnimplementedError();
  @override
  Future<void> deletePlaylist(String id) => throw UnimplementedError();
  @override
  Future<MusicTrack> addTrack(String playlistId, String query) =>
      throw UnimplementedError();
  @override
  Future<void> removeTrack(String playlistId, String trackId) =>
      throw UnimplementedError();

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

  final List<Attachment> uploadedAttachments = [];

  @override
  Future<Attachment> uploadAttachment({
    required String name,
    required String mimeType,
    required Uint8List bytes,
  }) async {
    final item = Attachment(
      id: 'att-${uploadedAttachments.length + 1}',
      name: name,
      mimeType: mimeType,
      sizeBytes: bytes.length,
      path: '/tmp/$name',
    );
    uploadedAttachments.add(item);
    return item;
  }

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
