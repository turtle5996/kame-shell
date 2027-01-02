import 'dart:async';
import 'dart:io';
import 'dart:convert';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import '../models/app_update_models.dart';
import '../models/models.dart';

class MediaPayload {
  const MediaPayload({required this.bytes, required this.contentType});

  final Uint8List bytes;
  final String contentType;
}

class ApiException implements Exception {
  const ApiException(this.message, {this.statusCode});

  final String message;
  final int? statusCode;

  @override
  String toString() => statusCode != null
      ? 'ApiException($statusCode): $message'
      : 'ApiException: $message';
}

/// Normalizes a server URL (trims, adds http:// when omitted, drops trailing slashes).
String normalizeBaseUrl(String raw) {
  var value = raw.trim();
  if (value.isEmpty) return '';
  if (!value.contains('://')) {
    value = 'http://$value';
  }
  while (value.endsWith('/')) {
    value = value.substring(0, value.length - 1);
  }
  return value;
}

abstract class KameApi {
  Future<AndroidUpdateInfo?> getLatestAndroidUpdate();
  Future<void> downloadAndroidApk(
    File dest, {
    void Function(int received, int total)? onProgress,
  });

  Future<List<ServerEndpoint>> discoverServers();
  Future<void> registerPush(
    String token,
    String platform,
    String deviceId,
    NotificationPrefs prefs,
  );
  Future<void> unregisterPush(String deviceId);
  Future<bool> pushConfigured();
  /// With [prepare] the server also downloads the song, to play it later.
  Future<MusicTrack> resolveMusic(String query, {bool prepare = false});
  Future<MusicTrack> recommendMusic(
    MusicTrack track,
    List<String> exclude, {
    bool prepare = false,
  });
  Future<List<MusicPlaylist>> playlists();
  Future<MusicPlaylist> createPlaylist(String name);
  Future<void> deletePlaylist(String id);
  Future<MusicTrack> addTrack(String playlistId, String query);
  Future<void> removeTrack(String playlistId, String trackId);

  Future<HealthInfo> health();
  Future<Node> getOwnNode();
  Future<List<Node>> listNodes();
  Future<void> controlComputer(
    String nodeId, {
    required String action,
    String? approvalId,
    String? instruction,
  });

  Future<NodePingResult> pingNode(String id);
  Future<WolResult> wakeNode(String id);
  Future<List<Worker>> listWorkers();
  Future<Worker> getWorker(String id);
  Future<Worker> cancelWorker(String id);
  Future<List<Project>> listProjects();
  Future<List<AiProfile>> listProfiles();
  Future<List<Session>> listSessions({String? projectId, String? nodeId});
  Future<Session> createSession({
    required String aiProfileId,
    String? projectId,
    String? worktreeId,
  });
  Future<Session> switchSessionModel(
    String sessionId, {
    String? aiProfileId,
    String? model,
    String? effort,
  });
  Future<CompactResult> compactSession(String sessionId);
  Future<void> deleteSession(String sessionId);
  Future<List<ChatMessage>> listMessages(String sessionId);
  Future<Attachment> uploadAttachment({
    required String name,
    required String mimeType,
    required Uint8List bytes,
  });
  Future<ChatMessage> postMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  });
  Future<void> cancelSession(String sessionId);
  Future<List<PermissionRequest>> listPendingPermissions();
  Future<void> decidePermission(String id, String decision);
  Future<QuotaSnapshot> getQuotas({bool refresh = false});
  Future<QuotaSnapshot> getNodeQuotas(String nodeId, {bool refresh = false});
  Future<GoogleAccount> getGoogleAccount();
  Future<GoogleReply> googleAction(Map<String, dynamic> body);
  Future<MediaPayload> downloadDriveMedia(String fileId);
  Future<MediaPayload> downloadMailAttachment(
    String mailId,
    String attachmentId, {
    String? mimeType,
  });
  Future<List<Automation>> listAutomations();
  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  });
  Future<void> deleteAutomation(String id);
  Future<AutomationRun> runAutomation(String id);
  Future<List<AutomationRun>> listAutomationRuns(String id);
  Future<List<LiveCallSummary>> listLiveCalls();
  Future<LiveCallDetail> getLiveCall(String id);
  Future<void> deleteLiveCall(String id);
  Future<List<LiveFileItem>> listLiveFiles();
  Future<LiveFileDetail> getLiveFile(String id);
  Future<LiveFileItem> uploadLiveFile({
    required String name,
    required String mimeType,
    required Uint8List bytes,
    String? title,
  });
  Future<LiveFileDetail> updateLiveFile(String id, String content);
  Future<Uint8List> downloadLiveFileBytes(String id);
  Future<void> deleteLiveFile(String id);
  Future<DispatchLiveFileResponse> dispatchLiveFile(
    String id, {
    String? projectId,
    String? nodeId,
    String mode = 'chat',
    String? instruction,
  });
  void close();
}

class HttpKameApi implements KameApi {
  HttpKameApi({
    required String baseUrl,
    required this.token,
    http.Client? client,
    this.requestTimeout = const Duration(seconds: 12),
  }) : baseUrl = normalizeBaseUrl(baseUrl),
       _client = client ?? http.Client(),
       _ownsClient = client == null;

  @override
  Future<AndroidUpdateInfo?> getLatestAndroidUpdate() async {
    try {
      return AndroidUpdateInfo.fromJson(
        _asMap(await _send('GET', '/mobile/android/latest')),
      );
    } on ApiException catch (e) {
      if (e.statusCode == 404) return null;
      rethrow;
    }
  }

  @override
  Future<void> downloadAndroidApk(
    File dest, {
    void Function(int received, int total)? onProgress,
  }) async {
    final request = http.Request('GET', _uri('/mobile/android/apk'))
      ..headers.addAll(_headers())
      ..followRedirects = false;
    final response = await _client.send(request).timeout(requestTimeout);
    if (response.statusCode != 200) {
      await response.stream.listen(null).cancel();
      throw ApiException('APK 다운로드 실패', statusCode: response.statusCode);
    }
    var received = 0;
    await response.stream
        .timeout(requestTimeout)
        .map((chunk) {
          received += chunk.length;
          onProgress?.call(received, response.contentLength ?? 0);
          return chunk;
        })
        .pipe(dest.openWrite());
  }

  final String baseUrl;
  final String token;
  final Duration requestTimeout;
  void Function()? onUnreachable;
  final http.Client _client;

  Future<http.Response> _request(
    Future<http.Response> request, {
    bool slow = false,
  }) async {
    try {
      return await request.timeout(
        slow ? const Duration(seconds: 90) : requestTimeout,
      );
    } on TimeoutException {
      onUnreachable?.call();
      throw const ApiException('서버 응답 시간이 초과되었습니다.');
    } on SocketException {
      onUnreachable?.call();
      throw const ApiException('서버에 연결할 수 없습니다.');
    } on http.ClientException {
      onUnreachable?.call();
      throw const ApiException('서버에 연결할 수 없습니다.');
    } catch (_) {
      throw const ApiException('서버에 연결할 수 없습니다.');
    }
  }

  final bool _ownsClient;

  Map<String, String> _headers({bool hasBody = false}) => {
    if (token.isNotEmpty) 'Authorization': 'Bearer $token',
    if (hasBody) 'Content-Type': 'application/json',
  };

  Uri _uri(String path, [Map<String, String>? query]) {
    final full = '$baseUrl/api/v1$path';
    final uri = Uri.parse(full);
    if (query == null || query.isEmpty) return uri;
    return uri.replace(queryParameters: query);
  }

  Future<dynamic> _send(
    String method,
    String path, {
    Map<String, String>? query,
    Object? body,
    bool skipAuth = false,
  }) async {
    if (baseUrl.isEmpty) {
      throw const ApiException('서버 주소가 설정되지 않았습니다.');
    }
    final uri = _uri(path, query);
    final headers = skipAuth
        ? (body != null
              ? {'Content-Type': 'application/json'}
              : <String, String>{})
        : _headers(hasBody: body != null);
    final encodedBody = body != null ? jsonEncode(body) : null;

    final response = await _request(
      switch (method) {
        'GET' => _client.get(uri, headers: headers),
        'POST' => _client.post(uri, headers: headers, body: encodedBody),
        'PUT' => _client.put(uri, headers: headers, body: encodedBody),
        'PATCH' => _client.patch(uri, headers: headers, body: encodedBody),
        'DELETE' => _client.delete(uri, headers: headers, body: encodedBody),
        _ => throw ApiException('지원하지 않는 HTTP 메서드입니다: $method'),
      },
      slow:
          (method != 'GET' && !path.startsWith('/push/')) ||
          (path.startsWith('/quotas') && query != null),
    );

    if (response.statusCode < 200 || response.statusCode >= 300) {
      String message = '요청 실패 (HTTP ${response.statusCode})';
      final raw = utf8.decode(response.bodyBytes, allowMalformed: true).trim();
      if (raw.isNotEmpty) {
        try {
          final decoded = jsonDecode(raw);
          if (decoded is Map && decoded['error'] is String) {
            message = decoded['error'] as String;
          } else {
            message = raw;
          }
        } catch (_) {
          message = raw;
        }
      }
      throw ApiException(message, statusCode: response.statusCode);
    }

    if (response.bodyBytes.isEmpty) return null;
    final text = utf8.decode(response.bodyBytes, allowMalformed: true).trim();
    if (text.isEmpty) return null;
    return jsonDecode(text);
  }

  Map<String, dynamic> _asMap(dynamic data) => data is Map<String, dynamic>
      ? data
      : (data is Map ? Map<String, dynamic>.from(data) : <String, dynamic>{});

  List<Map<String, dynamic>> _asList(dynamic data) {
    if (data is! List) return const [];
    return data.map(_asMap).toList();
  }

  @override
  Future<List<ServerEndpoint>> discoverServers() async {
    final data = _asMap(await _send('GET', '/failover/servers'));
    return _asList(data['servers']).map(parseEndpoint).nonNulls.toList();
  }

  @override
  Future<void> registerPush(
    String token,
    String platform,
    String deviceId,
    NotificationPrefs prefs,
  ) async {
    await _send(
      'POST',
      '/push/register',
      body: {
        'token': token,
        'platform': platform,
        'device_id': deviceId,
        'prefs': {
          'permissions': prefs.toolApproval,
          'reply_done': prefs.replyDone,
          'worker_done': prefs.workerResult,
          'node_offline': prefs.nodeOffline,
          'muted_nodes': prefs.mutedNodes,
          'google': prefs.newMail || prefs.calendarReminder,
        },
      },
    );
  }

  @override
  Future<void> unregisterPush(String deviceId) async {
    await _send('DELETE', '/push/register', body: {'device_id': deviceId});
  }

  @override
  Future<bool> pushConfigured() async =>
      _asMap(await _send('GET', '/push/status'))['configured'] == true;

  @override
  Future<MusicTrack> resolveMusic(
    String query, {
    bool prepare = false,
  }) async => MusicTrack.fromJson(
    _asMap(
      await _send(
        'POST',
        '/voice/live/music/resolve',
        body: {'query': query, if (prepare) 'prepare': true},
      ),
    ),
  );

  @override
  Future<MusicTrack> recommendMusic(
    MusicTrack track,
    List<String> exclude, {
    bool prepare = false,
  }) async => MusicTrack.fromJson(
    _asMap(
      await _send(
        'POST',
        '/voice/live/music/next-recommended',
        body: {
          if (track.query.startsWith('http')) 'url': track.query,
          'title': track.title,
          if (track.channel != null) 'channel': track.channel,
          'exclude_urls': exclude,
          if (prepare) 'prepare': true,
        },
      ),
    ),
  );

  static const _lists = '/voice/live/playlists';
  String _playlist(String id) => '$_lists/${Uri.encodeComponent(id)}';

  @override
  Future<List<MusicPlaylist>> playlists() async =>
      _asList(await _send('GET', _lists)).map(MusicPlaylist.fromJson).toList();

  @override
  Future<MusicPlaylist> createPlaylist(String name) async =>
      MusicPlaylist.fromJson(
        _asMap(await _send('POST', _lists, body: {'name': name})),
      );

  @override
  Future<void> deletePlaylist(String id) async {
    await _send('DELETE', _playlist(id));
  }

  @override
  Future<MusicTrack> addTrack(String playlistId, String query) async =>
      MusicTrack.fromJson(
        _asMap(
          await _send(
            'POST',
            '${_playlist(playlistId)}/tracks',
            body: {'query': query},
          ),
        ),
      );

  @override
  Future<void> removeTrack(String playlistId, String trackId) async {
    await _send(
      'DELETE',
      '${_playlist(playlistId)}/tracks/${Uri.encodeComponent(trackId)}',
    );
  }

  @override
  Future<HealthInfo> health() async {
    final data = await _send('GET', '/health', skipAuth: true);
    return HealthInfo.fromJson(_asMap(data));
  }

  @override
  Future<Node> getOwnNode() async {
    final data = await _send('GET', '/node');
    return Node.fromJson(_asMap(data));
  }

  @override
  Future<List<Node>> listNodes() async {
    final data = await _send('GET', '/nodes');
    return _asList(data).map(Node.fromJson).toList();
  }

  @override
  Future<void> controlComputer(
    String nodeId, {
    required String action,
    String? approvalId,
    String? instruction,
  }) async {
    await _send(
      'POST',
      '/nodes/${Uri.encodeComponent(nodeId)}/computer/control',
      body: {
        'action': action,
        'approval_id': ?approvalId,
        'instruction': ?instruction,
      },
    );
  }

  @override
  Future<NodePingResult> pingNode(String id) async {
    final data = await _send('POST', '/nodes/${Uri.encodeComponent(id)}/ping');
    return NodePingResult.fromJson(_asMap(data));
  }

  @override
  Future<WolResult> wakeNode(String id) async {
    final data = await _send('POST', '/nodes/${Uri.encodeComponent(id)}/wake');
    return WolResult.fromJson(_asMap(data));
  }

  @override
  Future<List<Worker>> listWorkers() async {
    final data = await _send('GET', '/workers');
    return _asList(data).map(Worker.fromJson).toList();
  }

  @override
  Future<Worker> getWorker(String id) async {
    final data = await _send('GET', '/workers/${Uri.encodeComponent(id)}');
    return Worker.fromJson(_asMap(data));
  }

  @override
  Future<Worker> cancelWorker(String id) async {
    final data = await _send(
      'POST',
      '/workers/${Uri.encodeComponent(id)}/cancel',
    );
    return Worker.fromJson(_asMap(data));
  }

  @override
  Future<List<Project>> listProjects() async {
    final data = await _send('GET', '/projects');
    return _asList(data).map(Project.fromJson).toList();
  }

  @override
  Future<List<AiProfile>> listProfiles() async {
    final data = await _send('GET', '/profiles');
    return _asList(data).map(AiProfile.fromJson).toList();
  }

  @override
  Future<List<Session>> listSessions({
    String? projectId,
    String? nodeId,
  }) async {
    final query = <String, String>{
      if (projectId != null && projectId.isNotEmpty) 'project_id': projectId,
    };
    final data = await _send('GET', '/sessions', query: query);
    var sessions = _asList(data).map(Session.fromJson).toList();
    if (nodeId != null && nodeId.isNotEmpty) {
      sessions = sessions.where((s) => s.nodeId == nodeId).toList();
    }
    return sessions;
  }

  @override
  Future<Session> createSession({
    required String aiProfileId,
    String? projectId,
    String? worktreeId,
  }) async {
    final data = await _send(
      'POST',
      '/sessions',
      body: {
        'ai_profile_id': aiProfileId,
        'project_id': projectId,
        if (worktreeId != null && worktreeId.isNotEmpty)
          'worktree_id': worktreeId,
      },
    );
    return Session.fromJson(_asMap(data));
  }

  @override
  Future<Session> switchSessionModel(
    String sessionId, {
    String? aiProfileId,
    String? model,
    String? effort,
  }) async {
    final body = <String, dynamic>{
      'ai_profile_id': ?aiProfileId,
      'model': ?model,
      'effort': ?effort,
    };
    final data = await _send(
      'PATCH',
      '/sessions/${Uri.encodeComponent(sessionId)}/model',
      body: body,
    );
    return Session.fromJson(_asMap(data));
  }

  @override
  Future<CompactResult> compactSession(String sessionId) async {
    final data = await _send(
      'POST',
      '/sessions/${Uri.encodeComponent(sessionId)}/compact',
    );
    return CompactResult.fromJson(_asMap(data));
  }

  @override
  Future<void> deleteSession(String sessionId) async {
    await _send('DELETE', '/sessions/${Uri.encodeComponent(sessionId)}');
  }

  @override
  Future<List<ChatMessage>> listMessages(String sessionId) async {
    final data = await _send(
      'GET',
      '/sessions/${Uri.encodeComponent(sessionId)}/messages',
    );
    return _asList(data).map(ChatMessage.fromJson).toList();
  }

  @override
  Future<Attachment> uploadAttachment({
    required String name,
    required String mimeType,
    required Uint8List bytes,
  }) async {
    final data = await _send(
      'POST',
      '/attachments',
      body: {
        'name': name,
        'mime_type': mimeType,
        'data_base64': base64Encode(bytes),
      },
    );
    return Attachment.fromJson(_asMap(data));
  }

  @override
  Future<ChatMessage> postMessage(
    String sessionId,
    String content, {
    List<Attachment> attachments = const [],
  }) async {
    final data = await _send(
      'POST',
      '/sessions/${Uri.encodeComponent(sessionId)}/messages',
      body: {
        'content': content,
        if (attachments.isNotEmpty)
          'attachments': attachments.map((e) => e.toJson()).toList(),
      },
    );
    final map = _asMap(data);
    if (map['assistant_message'] is Map) {
      return ChatMessage.fromJson(_asMap(map['assistant_message']));
    }
    return ChatMessage.fromJson(map);
  }

  @override
  Future<void> cancelSession(String sessionId) async {
    await _send('POST', '/sessions/${Uri.encodeComponent(sessionId)}/cancel');
  }

  @override
  Future<List<PermissionRequest>> listPendingPermissions() async {
    final data = await _send('GET', '/permissions/pending');
    return _asList(data).map(PermissionRequest.fromJson).toList();
  }

  @override
  Future<void> decidePermission(String id, String decision) async {
    await _send(
      'POST',
      '/permissions/${Uri.encodeComponent(id)}/decide',
      body: {'decision': decision},
    );
  }

  @override
  Future<QuotaSnapshot> getQuotas({bool refresh = false}) async {
    final data = await _send(
      'GET',
      '/quotas',
      query: refresh ? {'refresh': '1'} : null,
    );
    return QuotaSnapshot.fromJson(_asMap(data));
  }

  @override
  Future<QuotaSnapshot> getNodeQuotas(
    String nodeId, {
    bool refresh = false,
  }) async {
    final data = await _send(
      'GET',
      '/nodes/${Uri.encodeComponent(nodeId)}/quotas',
      query: refresh ? {'refresh': '1'} : null,
    );
    return QuotaSnapshot.fromJson(_asMap(data));
  }

  @override
  Future<GoogleAccount> getGoogleAccount() async {
    final data = await _send('GET', '/integrations/google');
    return GoogleAccount.fromJson(_asMap(data));
  }

  @override
  Future<GoogleReply> googleAction(Map<String, dynamic> body) async {
    final data = await _send('POST', '/google', body: body);
    return GoogleReply.fromJson(_asMap(data));
  }

  Future<MediaPayload> _downloadBytes(
    String path, {
    Map<String, String>? query,
  }) async {
    if (baseUrl.isEmpty) {
      throw const ApiException('서버 주소가 설정되지 않았습니다.');
    }
    final uri = _uri(path, query);
    final response = await _request(
      _client.get(uri, headers: _headers()),
      slow: true,
    );
    if (response.statusCode < 200 || response.statusCode >= 300) {
      String message = '다운로드 실패 (HTTP ${response.statusCode})';
      final raw = utf8.decode(response.bodyBytes, allowMalformed: true).trim();
      if (raw.isNotEmpty) {
        try {
          final decoded = jsonDecode(raw);
          if (decoded is Map && decoded['error'] is String) {
            message = decoded['error'] as String;
          } else {
            message = raw;
          }
        } catch (_) {
          message = raw;
        }
      }
      throw ApiException(message, statusCode: response.statusCode);
    }
    final ct = response.headers['content-type'] ?? 'application/octet-stream';
    return MediaPayload(bytes: response.bodyBytes, contentType: ct);
  }

  @override
  Future<MediaPayload> downloadDriveMedia(String fileId) =>
      _downloadBytes('/google/drive/${Uri.encodeComponent(fileId)}/media');

  @override
  Future<MediaPayload> downloadMailAttachment(
    String mailId,
    String attachmentId, {
    String? mimeType,
  }) => _downloadBytes(
    '/google/mail/${Uri.encodeComponent(mailId)}/attachments/${Uri.encodeComponent(attachmentId)}',
    query: (mimeType != null && mimeType.isNotEmpty)
        ? {'mime': mimeType}
        : null,
  );

  @override
  Future<List<Automation>> listAutomations() async {
    final data = await _send('GET', '/automations');
    return _asList(data).map(Automation.fromJson).toList();
  }

  @override
  Future<Automation> updateAutomation(
    String id, {
    bool? enabled,
    String? name,
    String? schedule,
    String? prompt,
    bool? notifyDiscord,
  }) async {
    final body = <String, dynamic>{
      'enabled': ?enabled,
      'name': ?name,
      'schedule': ?schedule,
      'prompt': ?prompt,
      'notify_discord': ?notifyDiscord,
    };
    final data = await _send(
      'PATCH',
      '/automations/${Uri.encodeComponent(id)}',
      body: body,
    );
    return Automation.fromJson(_asMap(data));
  }

  @override
  Future<void> deleteAutomation(String id) async {
    await _send('DELETE', '/automations/${Uri.encodeComponent(id)}');
  }

  @override
  Future<AutomationRun> runAutomation(String id) async {
    final data = await _send(
      'POST',
      '/automations/${Uri.encodeComponent(id)}/run',
    );
    return AutomationRun.fromJson(_asMap(data));
  }

  @override
  Future<List<AutomationRun>> listAutomationRuns(String id) async {
    final data = await _send(
      'GET',
      '/automations/${Uri.encodeComponent(id)}/runs',
    );
    return _asList(data).map(AutomationRun.fromJson).toList();
  }

  @override
  Future<List<LiveCallSummary>> listLiveCalls() async {
    final data = await _send('GET', '/voice/live/calls');
    return _asList(data).map(LiveCallSummary.fromJson).toList();
  }

  @override
  Future<LiveCallDetail> getLiveCall(String id) async {
    final data = await _send(
      'GET',
      '/voice/live/calls/${Uri.encodeComponent(id)}',
    );
    return LiveCallDetail.fromJson(_asMap(data));
  }

  @override
  Future<void> deleteLiveCall(String id) async {
    await _send('DELETE', '/voice/live/calls/${Uri.encodeComponent(id)}');
  }

  String _liveFilePath(String id) =>
      '/voice/live/files/${Uri.encodeComponent(id)}';

  @override
  Future<List<LiveFileItem>> listLiveFiles() async {
    final data = await _send('GET', '/voice/live/files');
    return _asList(data).map(LiveFileItem.fromJson).toList();
  }

  @override
  Future<LiveFileDetail> getLiveFile(String id) async {
    final data = await _send('GET', _liveFilePath(id));
    return LiveFileDetail.fromJson(_asMap(data));
  }

  @override
  Future<LiveFileItem> uploadLiveFile({
    required String name,
    required String mimeType,
    required Uint8List bytes,
    String? title,
  }) async {
    final data = await _send(
      'POST',
      '/voice/live/files',
      body: {
        'name': name,
        'mime_type': mimeType,
        'data_base64': base64Encode(bytes),
        'title': ?title,
      },
    );
    return LiveFileItem.fromJson(_asMap(data));
  }

  @override
  Future<LiveFileDetail> updateLiveFile(String id, String content) async {
    final data = await _send(
      'PUT',
      _liveFilePath(id),
      body: {'content': content},
    );
    return LiveFileDetail.fromJson(_asMap(data));
  }

  @override
  Future<Uint8List> downloadLiveFileBytes(String id) async =>
      (await _downloadBytes('${_liveFilePath(id)}/download')).bytes;

  @override
  Future<void> deleteLiveFile(String id) async {
    await _send('DELETE', _liveFilePath(id));
  }

  @override
  Future<DispatchLiveFileResponse> dispatchLiveFile(
    String id, {
    String? projectId,
    String? nodeId,
    String mode = 'chat',
    String? instruction,
  }) async {
    final data = await _send(
      'POST',
      '${_liveFilePath(id)}/dispatch',
      body: {
        'project_id': ?projectId,
        'node_id': ?nodeId,
        'mode': mode,
        'instruction': ?instruction,
      },
    );
    return DispatchLiveFileResponse.fromJson(_asMap(data));
  }

  @override
  void close() {
    if (_ownsClient) {
      _client.close();
    }
  }
}
