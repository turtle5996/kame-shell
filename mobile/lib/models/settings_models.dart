import 'package:flutter/foundation.dart';

typedef ServerEndpoint = ({
  String url,
  String name,
  String? nodeId,
  bool isHub,
});

ServerEndpoint? parseEndpoint(Map<String, dynamic> data) {
  final raw = data['url'];
  if (raw is! String) return null;
  final text = raw.trim().replaceFirst(RegExp(r'/+$'), '');
  final uri = Uri.tryParse(text);
  if (uri == null ||
      !['http', 'https'].contains(uri.scheme) ||
      uri.host.isEmpty ||
      uri.userInfo.isNotEmpty ||
      uri.hasQuery ||
      uri.hasFragment) {
    return null;
  }
  final name = data['name']?.toString().trim() ?? '';
  return (
    url: uri.toString(),
    name: name.isEmpty ? uri.host : name,
    nodeId: data['node_id']?.toString(),
    isHub: data['is_hub'] == true,
  );
}

class ServerConnection {
  const ServerConnection({
    required this.url,
    required this.token,
    this.name,
    this.os,
    this.servers = const [],
    this.removedUrls = const [],
  });

  final String url;
  final String token;
  final String? name;
  final String? os;
  final List<ServerEndpoint> servers;
  final List<String> removedUrls;

  bool get isConfigured => url.trim().isNotEmpty && token.trim().isNotEmpty;

  ServerConnection copyWith({
    String? url,
    String? token,
    String? name,
    String? os,
    List<ServerEndpoint>? servers,
    List<String>? removedUrls,
  }) => ServerConnection(
    url: url ?? this.url,
    token: token ?? this.token,
    name: name ?? this.name,
    os: os ?? this.os,
    servers: servers ?? this.servers,
    removedUrls: removedUrls ?? this.removedUrls,
  );

  factory ServerConnection.fromJson(Map<String, dynamic> json) =>
      ServerConnection(
        url: json['url'] is String ? json['url'] as String : '',
        token: json['token'] is String ? json['token'] as String : '',
        name: json['name'] is String ? json['name'] as String : null,
        servers: (json['servers'] as List? ?? [])
            .whereType<Map<String, dynamic>>()
            .map(parseEndpoint)
            .nonNulls
            .toList(),
        removedUrls: (json['removed_urls'] as List? ?? [])
            .whereType<String>()
            .toList(),
        os: json['os'] is String ? json['os'] as String : null,
      );

  Map<String, dynamic> toJson() => {
    'url': url,
    'token': token,
    if (name != null) 'name': name,
    if (servers.isNotEmpty)
      'servers': [
        for (final s in servers)
          {
            'url': s.url,
            'name': s.name,
            'node_id': s.nodeId,
            'is_hub': s.isHub,
          },
      ],
    if (removedUrls.isNotEmpty) 'removed_urls': removedUrls,
    if (os != null) 'os': os,
  };

  @override
  bool operator ==(Object other) =>
      other is ServerConnection &&
      other.url == url &&
      other.token == token &&
      other.name == name &&
      other.os == os &&
      listEquals(other.servers, servers) &&
      listEquals(other.removedUrls, removedUrls);

  @override
  int get hashCode => Object.hash(
    url,
    token,
    name,
    os,
    Object.hashAll(servers),
    Object.hashAll(removedUrls),
  );
}

/// Notification preferences matching all 7 toggles from the mobile mockup.
class NotificationPrefs {
  const NotificationPrefs({
    this.toolApproval = true,
    this.replyDone = true,
    this.workerResult = true,
    this.nodeOffline = true,
    this.lowQuota = true,
    this.newMail = false,
    this.calendarReminder = false,
    this.mutedNodes = const [],
  });

  /// 도구 실행 승인 (AI가 허락을 기다릴 때)
  final bool toolApproval;

  /// 답변 완료 (AI가 답변을 마쳤을 때)
  final bool replyDone;

  /// 작업 완료와 실패 (워커 작업이 끝났을 때)
  final bool workerResult;

  /// 서버 연결 끊김 (서버가 1분 넘게 응답하지 않을 때)
  final bool nodeOffline;

  /// 토큰 부족 (남은 양이 20% 아래일 때)
  final bool lowQuota;

  /// 새 메일 (읽지 않은 기본 메일)
  final bool newMail;

  /// 일정 미리 알림 (시작 10분 전)
  final bool calendarReminder;

  /// 연결이 끊겨도 알리지 않을 서버의 이름. ID는 서버마다 서로 다르게 부릅니다.
  final List<String> mutedNodes;

  bool mutesNode(String name) =>
      mutedNodes.any((muted) => muted.toLowerCase() == name.toLowerCase());

  NotificationPrefs withNodeMuted(String name, bool muted) => copyWith(
    mutedNodes: [
      ...mutedNodes.where((n) => n.toLowerCase() != name.toLowerCase()),
      if (muted) name,
    ],
  );

  NotificationPrefs copyWith({
    bool? toolApproval,
    bool? replyDone,
    bool? workerResult,
    bool? nodeOffline,
    bool? lowQuota,
    bool? newMail,
    bool? calendarReminder,
    List<String>? mutedNodes,
  }) => NotificationPrefs(
    toolApproval: toolApproval ?? this.toolApproval,
    replyDone: replyDone ?? this.replyDone,
    workerResult: workerResult ?? this.workerResult,
    nodeOffline: nodeOffline ?? this.nodeOffline,
    lowQuota: lowQuota ?? this.lowQuota,
    newMail: newMail ?? this.newMail,
    calendarReminder: calendarReminder ?? this.calendarReminder,
    mutedNodes: mutedNodes ?? this.mutedNodes,
  );

  factory NotificationPrefs.fromJson(Map<String, dynamic> json) =>
      NotificationPrefs(
        toolApproval: json['tool_approval'] is bool
            ? json['tool_approval'] as bool
            : true,
        replyDone: json['reply_done'] is bool
            ? json['reply_done'] as bool
            : true,
        workerResult: json['worker_result'] is bool
            ? json['worker_result'] as bool
            : true,
        nodeOffline: json['node_offline'] is bool
            ? json['node_offline'] as bool
            : true,
        lowQuota: json['low_quota'] is bool ? json['low_quota'] as bool : true,
        newMail: json['new_mail'] is bool ? json['new_mail'] as bool : false,
        calendarReminder: json['calendar_reminder'] is bool
            ? json['calendar_reminder'] as bool
            : false,
        mutedNodes: json['muted_nodes'] is List
            ? (json['muted_nodes'] as List).whereType<String>().toList()
            : const [],
      );

  Map<String, dynamic> toJson() => {
    'tool_approval': toolApproval,
    'reply_done': replyDone,
    'worker_result': workerResult,
    'node_offline': nodeOffline,
    'low_quota': lowQuota,
    'new_mail': newMail,
    'calendar_reminder': calendarReminder,
    'muted_nodes': mutedNodes,
  };

  @override
  bool operator ==(Object other) =>
      other is NotificationPrefs &&
      other.toolApproval == toolApproval &&
      other.replyDone == replyDone &&
      other.workerResult == workerResult &&
      other.nodeOffline == nodeOffline &&
      other.lowQuota == lowQuota &&
      other.newMail == newMail &&
      other.calendarReminder == calendarReminder &&
      other.mutedNodes.join('\n') == mutedNodes.join('\n');

  @override
  int get hashCode => Object.hash(
    toolApproval,
    replyDone,
    workerResult,
    nodeOffline,
    lowQuota,
    newMail,
    calendarReminder,
    mutedNodes.join('\n'),
  );
}
