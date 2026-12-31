/// Mirrors `LiveFileItem` from kame-protocol: a voice note or shared file.
class LiveFileItem {
  const LiveFileItem({
    required this.id,
    required this.name,
    this.title,
    required this.kind,
    required this.source,
    required this.mimeType,
    required this.sizeBytes,
    required this.createdAt,
    required this.updatedAt,
    this.project,
    this.node,
    this.preview,
  });

  final String id;
  final String name;
  final String? title;

  /// `note` or `file`.
  final String kind;

  /// `dictation`, `ai` or `user`.
  final String source;
  final String mimeType;
  final int sizeBytes;
  final String createdAt;
  final String updatedAt;
  final String? project;
  final String? node;
  final String? preview;

  bool get isNote => kind == 'note';

  String get displayName {
    final value = title?.trim() ?? '';
    return value.isEmpty ? name : value;
  }

  String get sourceLabel => switch (source) {
    'dictation' => '받아쓰기',
    'ai' => 'AI',
    'user' => '내 파일',
    _ => source,
  };

  factory LiveFileItem.fromJson(Map<String, dynamic> json) => LiveFileItem(
    id: _string(json['id']) ?? '',
    name: _string(json['name']) ?? '',
    title: _string(json['title']),
    kind: _string(json['kind']) ?? 'file',
    source: _string(json['source']) ?? 'user',
    mimeType: _string(json['mime_type']) ?? 'application/octet-stream',
    sizeBytes: json['size_bytes'] is num
        ? (json['size_bytes'] as num).toInt()
        : 0,
    createdAt: _string(json['created_at']) ?? '',
    updatedAt: _string(json['updated_at']) ?? '',
    project: _string(json['project']),
    node: _string(json['node']),
    preview: _string(json['preview']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'title': title,
    'kind': kind,
    'source': source,
    'mime_type': mimeType,
    'size_bytes': sizeBytes,
    'created_at': createdAt,
    'updated_at': updatedAt,
    'project': project,
    'node': node,
    'preview': preview,
  };
}

/// Mirrors `LiveFileDetail`; [text] is null for binary files.
class LiveFileDetail {
  const LiveFileDetail({required this.item, this.text});

  final LiveFileItem item;
  final String? text;

  factory LiveFileDetail.fromJson(Map<String, dynamic> json) => LiveFileDetail(
    item: LiveFileItem.fromJson(_map(json['item'])),
    text: _string(json['text']),
  );

  Map<String, dynamic> toJson() => {'item': item.toJson(), 'text': text};
}

/// Where a file sent to a project ended up.
class DispatchLiveFileResponse {
  const DispatchLiveFileResponse({
    required this.mode,
    this.sessionId,
    this.workerId,
    required this.message,
  });

  /// `chat` or `worker`.
  final String mode;
  final String? sessionId;
  final String? workerId;
  final String message;

  factory DispatchLiveFileResponse.fromJson(Map<String, dynamic> json) =>
      DispatchLiveFileResponse(
        mode: _string(json['mode']) ?? 'chat',
        sessionId: _string(json['session_id']),
        workerId: _string(json['worker_id']),
        message: _string(json['message']) ?? '',
      );
}

String? _string(dynamic value) => value is String ? value : null;

Map<String, dynamic> _map(dynamic value) =>
    value is Map ? Map<String, dynamic>.from(value) : <String, dynamic>{};
