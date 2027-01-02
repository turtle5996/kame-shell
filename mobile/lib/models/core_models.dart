const Object _unset = Object();

String _asString(dynamic value, [String fallback = '']) =>
    value is String ? value : (value?.toString() ?? fallback);

String? _asNullableString(dynamic value) => value is String ? value : null;

bool _asBool(dynamic value, [bool fallback = false]) =>
    value is bool ? value : fallback;

bool? _asNullableBool(dynamic value) => value is bool ? value : null;

int _asInt(dynamic value, [int fallback = 0]) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  return fallback;
}

double _asDouble(dynamic value, [double fallback = 0]) {
  if (value is double) return value;
  if (value is num) return value.toDouble();
  if (value is String) return double.tryParse(value) ?? fallback;
  return fallback;
}

double? _asNullableDouble(dynamic value) {
  if (value == null) return null;
  if (value is num) return value.toDouble();
  if (value is String) return double.tryParse(value);
  return null;
}

Map<String, dynamic> _asMap(dynamic value) =>
    value is Map<String, dynamic>
        ? value
        : (value is Map ? Map<String, dynamic>.from(value) : <String, dynamic>{});

class HealthInfo {
  const HealthInfo({required this.service, required this.version});

  final String service;
  final String version;

  factory HealthInfo.fromJson(Map<String, dynamic> json) => HealthInfo(
    service: _asString(json['service'], 'kame-core'),
    version: _asString(json['version']),
  );

  Map<String, dynamic> toJson() => {'service': service, 'version': version};
}

class Node {
  const Node({
    required this.id,
    required this.name,
    required this.os,
    required this.isMainHost,
    required this.mode,
    required this.accentColor,
    this.address,
    this.hasGui,
    this.computerUseEnabled,
    this.primaryAiProfileId,
    this.hasApiToken,
    this.wolEnabled,
    this.wolMac,
    this.wolBroadcast,
    this.wolRelayNodeId,
    this.version,
    this.cpuPercent,
    this.memoryPercent,
    this.diskPercent,
    this.lastSeenAt,
  });

  final String id;
  final String name;
  final String os;
  final bool isMainHost;
  final String mode;
  final String accentColor;
  final String? address;
  final bool? hasGui;
  final bool? computerUseEnabled;
  final String? primaryAiProfileId;
  final bool? hasApiToken;
  final bool? wolEnabled;
  final String? wolMac;
  final String? wolBroadcast;
  final String? wolRelayNodeId;

  // Optional telemetry fields if supplied by newer server versions.
  final String? version;
  final double? cpuPercent;
  final double? memoryPercent;
  final double? diskPercent;
  final String? lastSeenAt;

  bool get isOnline => mode != 'offline';

  bool get hasResourceMetrics =>
      cpuPercent != null || memoryPercent != null || diskPercent != null;

  String get osLabel => switch (os) {
    'macos' => 'macOS',
    'windows' => 'Windows',
    'linux' => 'Linux',
    _ => os,
  };

  factory Node.fromJson(Map<String, dynamic> json) => Node(
    id: _asString(json['id']),
    name: _asString(json['name']),
    os: _asString(json['os'], 'linux'),
    isMainHost: _asBool(json['is_main_host']),
    mode: _asString(json['mode'], 'offline'),
    accentColor: _asString(json['accent_color'], '#4db08c'),
    address: _asNullableString(json['address']),
    hasGui: _asNullableBool(json['has_gui']),
    computerUseEnabled: _asNullableBool(json['computer_use_enabled']),
    primaryAiProfileId: _asNullableString(json['primary_ai_profile_id']),
    hasApiToken: _asNullableBool(json['has_api_token']),
    wolEnabled: _asNullableBool(json['wol_enabled']),
    wolMac: _asNullableString(json['wol_mac']),
    wolBroadcast: _asNullableString(json['wol_broadcast']),
    wolRelayNodeId: _asNullableString(json['wol_relay_node_id']),
    version: _asNullableString(json['version']),
    cpuPercent: _asNullableDouble(json['cpu_percent']),
    memoryPercent: _asNullableDouble(json['memory_percent']),
    diskPercent: _asNullableDouble(json['disk_percent']),
    lastSeenAt: _asNullableString(json['last_seen_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'os': os,
    'is_main_host': isMainHost,
    'mode': mode,
    'accent_color': accentColor,
    if (address != null) 'address': address,
    if (hasGui != null) 'has_gui': hasGui,
    if (computerUseEnabled != null) 'computer_use_enabled': computerUseEnabled,
    if (primaryAiProfileId != null) 'primary_ai_profile_id': primaryAiProfileId,
    if (hasApiToken != null) 'has_api_token': hasApiToken,
    if (wolEnabled != null) 'wol_enabled': wolEnabled,
    if (wolMac != null) 'wol_mac': wolMac,
    if (wolBroadcast != null) 'wol_broadcast': wolBroadcast,
    if (wolRelayNodeId != null) 'wol_relay_node_id': wolRelayNodeId,
    if (version != null) 'version': version,
    if (cpuPercent != null) 'cpu_percent': cpuPercent,
    if (memoryPercent != null) 'memory_percent': memoryPercent,
    if (diskPercent != null) 'disk_percent': diskPercent,
    if (lastSeenAt != null) 'last_seen_at': lastSeenAt,
  };
}

class NodePingResult {
  const NodePingResult({
    required this.ok,
    required this.status,
    required this.latencyMs,
    required this.message,
  });

  final bool ok;
  final String status;
  final int latencyMs;
  final String message;

  factory NodePingResult.fromJson(Map<String, dynamic> json) => NodePingResult(
    ok: _asBool(json['ok']),
    status: _asString(json['status']),
    latencyMs: _asInt(json['latency_ms']),
    message: _asString(json['message']),
  );

  Map<String, dynamic> toJson() => {
    'ok': ok,
    'status': status,
    'latency_ms': latencyMs,
    'message': message,
  };
}

class WolResult {
  const WolResult({
    required this.ok,
    required this.sentFrom,
    required this.failed,
    required this.message,
  });

  final bool ok;
  final List<String> sentFrom;
  final List<String> failed;
  final String message;

  factory WolResult.fromJson(Map<String, dynamic> json) => WolResult(
    ok: _asBool(json['ok']),
    sentFrom: (json['sent_from'] as List<dynamic>? ?? const [])
        .map((e) => e.toString())
        .toList(),
    failed: (json['failed'] as List<dynamic>? ?? const [])
        .map((e) => e.toString())
        .toList(),
    message: _asString(json['message']),
  );

  Map<String, dynamic> toJson() => {
    'ok': ok,
    'sent_from': sentFrom,
    'failed': failed,
    'message': message,
  };
}

class Worker {
  const Worker({
    required this.id,
    required this.title,
    required this.status,
    required this.nodeId,
    required this.aiProfileId,
    this.projectId,
    this.worktreePath,
    this.notifySessionId,
    this.output,
    this.error,
    required this.startedAt,
    this.finishedAt,
  });

  final String id;
  final String title;
  final String status;
  final String nodeId;
  final String aiProfileId;
  final String? projectId;
  final String? worktreePath;

  /// The chat of the AI that started it, which is told of its end.
  final String? notifySessionId;
  final String? output;
  final String? error;
  final String startedAt;
  final String? finishedAt;

  bool get isRunning => status == 'running';

  factory Worker.fromJson(Map<String, dynamic> json) => Worker(
    id: _asString(json['id']),
    title: _asString(json['title']),
    status: _asString(json['status']),
    nodeId: _asString(json['node_id']),
    aiProfileId: _asString(json['ai_profile_id']),
    projectId: _asNullableString(json['project_id']),
    worktreePath: _asNullableString(json['worktree_path']),
    notifySessionId: _asNullableString(json['notify_session_id']),
    output: _asNullableString(json['output']),
    error: _asNullableString(json['error']),
    startedAt: _asString(json['started_at']),
    finishedAt: _asNullableString(json['finished_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'title': title,
    'status': status,
    'node_id': nodeId,
    'ai_profile_id': aiProfileId,
    if (projectId != null) 'project_id': projectId,
    if (worktreePath != null) 'worktree_path': worktreePath,
    if (output != null) 'output': output,
    if (error != null) 'error': error,
    'started_at': startedAt,
    if (finishedAt != null) 'finished_at': finishedAt,
  };
}

class Project {
  const Project({
    required this.id,
    required this.nodeId,
    required this.name,
    required this.rootPath,
    required this.kind,
    this.defaultBranch,
    this.defaultAiProfileId,
    this.repoId,
  });

  final String id;
  final String nodeId;
  final String name;
  final String rootPath;
  final String kind;
  final String? defaultBranch;
  final String? defaultAiProfileId;
  final String? repoId;

  factory Project.fromJson(Map<String, dynamic> json) => Project(
    id: _asString(json['id']),
    nodeId: _asString(json['node_id']),
    name: _asString(json['name']),
    rootPath: _asString(json['root_path']),
    kind: _asString(json['kind'], 'folder'),
    defaultBranch: _asNullableString(json['default_branch']),
    defaultAiProfileId: _asNullableString(json['default_ai_profile_id']),
    repoId: _asNullableString(json['repo_id']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'node_id': nodeId,
    'name': name,
    'root_path': rootPath,
    'kind': kind,
    'default_branch': defaultBranch,
    if (defaultAiProfileId != null) 'default_ai_profile_id': defaultAiProfileId,
    if (repoId != null) 'repo_id': repoId,
  };
}

class AiProfile {
  const AiProfile({
    required this.id,
    required this.name,
    required this.color,
    required this.backendType,
    required this.provider,
    required this.model,
    this.defaultNodeId,
    this.roleTitle,
  });

  final String id;
  final String name;
  final String color;
  final String backendType;
  final String provider;
  final String model;
  final String? defaultNodeId;
  final String? roleTitle;

  factory AiProfile.fromJson(Map<String, dynamic> json) => AiProfile(
    id: _asString(json['id']),
    name: _asString(json['name']),
    color: _asString(json['color'], '#4db08c'),
    backendType: _asString(json['backend_type']),
    provider: _asString(json['provider']),
    model: _asString(json['model']),
    defaultNodeId: _asNullableString(json['default_node_id']),
    roleTitle: _asNullableString(json['role_title']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'color': color,
    'backend_type': backendType,
    'provider': provider,
    'model': model,
    'default_node_id': defaultNodeId,
    if (roleTitle != null) 'role_title': roleTitle,
  };
}

class Session {
  const Session({
    required this.id,
    required this.aiProfileId,
    required this.nodeId,
    this.projectId,
    this.worktreeId,
    this.model,
    this.effort,
    this.busy,
    this.busySince,
    this.source,
    this.createdAt,
    this.updatedAt,
  });

  final String id;
  final String aiProfileId;
  final String nodeId;
  final String? projectId;
  final String? worktreeId;
  final String? model;
  final String? effort;
  final bool? busy;
  final String? busySince;
  final String? source;
  final String? createdAt;
  final String? updatedAt;

  bool get isRunning => busy == true;

  Session copyWith({
    String? id,
    String? aiProfileId,
    String? nodeId,
    String? projectId,
    String? worktreeId,
    Object? model = _unset,
    Object? effort = _unset,
    bool? busy,
    Object? busySince = _unset,
    String? source,
    String? createdAt,
    String? updatedAt,
  }) => Session(
    id: id ?? this.id,
    aiProfileId: aiProfileId ?? this.aiProfileId,
    nodeId: nodeId ?? this.nodeId,
    projectId: projectId ?? this.projectId,
    worktreeId: worktreeId ?? this.worktreeId,
    model: model == _unset ? this.model : model as String?,
    effort: effort == _unset ? this.effort : effort as String?,
    busy: busy ?? this.busy,
    busySince: busySince == _unset ? this.busySince : busySince as String?,
    source: source ?? this.source,
    createdAt: createdAt ?? this.createdAt,
    updatedAt: updatedAt ?? this.updatedAt,
  );

  factory Session.fromJson(Map<String, dynamic> json) => Session(
    id: _asString(json['id']),
    aiProfileId: _asString(json['ai_profile_id']),
    nodeId: _asString(json['node_id']),
    projectId: _asNullableString(json['project_id']),
    worktreeId: _asNullableString(json['worktree_id']),
    model: _asNullableString(json['model']),
    effort: _asNullableString(json['effort']),
    busy: _asNullableBool(json['busy']),
    busySince: _asNullableString(json['busy_since']),
    source: _asNullableString(json['source']),
    createdAt: _asNullableString(json['created_at']),
    updatedAt: _asNullableString(json['updated_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'ai_profile_id': aiProfileId,
    'node_id': nodeId,
    'project_id': projectId,
    if (worktreeId != null) 'worktree_id': worktreeId,
    'model': model,
    if (effort != null) 'effort': effort,
    if (busy != null) 'busy': busy,
    if (busySince != null) 'busy_since': busySince,
    if (source != null) 'source': source,
    if (createdAt != null) 'created_at': createdAt,
    if (updatedAt != null) 'updated_at': updatedAt,
  };
}

class Attachment {
  const Attachment({
    required this.id,
    required this.name,
    required this.mimeType,
    required this.sizeBytes,
    required this.path,
  });

  final String id;
  final String name;
  final String mimeType;
  final int sizeBytes;
  final String path;

  factory Attachment.fromJson(Map<String, dynamic> json) => Attachment(
    id: _asString(json['id']),
    name: _asString(json['name']),
    mimeType: _asString(json['mime_type']),
    sizeBytes: _asInt(json['size_bytes']),
    path: _asString(json['path']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'mime_type': mimeType,
    'size_bytes': sizeBytes,
    'path': path,
  };
}

class ChatMessage {
  const ChatMessage({
    required this.id,
    required this.sessionId,
    required this.role,
    required this.content,
    this.attachments = const [],
    this.createdAt,
  });

  final String id;
  final String sessionId;
  final String role;
  final String content;
  final List<Attachment> attachments;
  final String? createdAt;

  ChatMessage copyWith({
    String? id,
    String? sessionId,
    String? role,
    String? content,
    List<Attachment>? attachments,
    String? createdAt,
  }) => ChatMessage(
    id: id ?? this.id,
    sessionId: sessionId ?? this.sessionId,
    role: role ?? this.role,
    content: content ?? this.content,
    attachments: attachments ?? this.attachments,
    createdAt: createdAt ?? this.createdAt,
  );

  factory ChatMessage.fromJson(Map<String, dynamic> json) => ChatMessage(
    id: _asString(json['id']),
    sessionId: _asString(json['session_id']),
    role: _asString(json['role']),
    content: _asString(json['content']),
    attachments: (json['attachments'] as List<dynamic>? ?? const [])
        .map((e) => Attachment.fromJson(_asMap(e)))
        .toList(),
    createdAt: _asNullableString(json['created_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'session_id': sessionId,
    'role': role,
    'content': content,
    if (attachments.isNotEmpty)
      'attachments': attachments.map((e) => e.toJson()).toList(),
    if (createdAt != null) 'created_at': createdAt,
  };
}

class PermissionRequest {
  const PermissionRequest({
    required this.id,
    required this.sessionId,
    required this.nodeId,
    required this.aiProfileId,
    required this.toolName,
    required this.prompt,
    required this.status,
    required this.createdAt,
    this.decidedAt,
    this.projectId,
    this.worktreeId,
  });

  final String id;
  final String sessionId;
  final String nodeId;
  final String aiProfileId;
  final String toolName;
  final String prompt;
  final String status;
  final String createdAt;
  final String? decidedAt;
  final String? projectId;
  final String? worktreeId;

  bool get isPending => status == 'pending';

  factory PermissionRequest.fromJson(Map<String, dynamic> json) =>
      PermissionRequest(
        id: _asString(json['id']),
        sessionId: _asString(json['session_id']),
        nodeId: _asString(json['node_id']),
        aiProfileId: _asString(json['ai_profile_id']),
        toolName: _asString(json['tool_name']),
        prompt: _asString(json['prompt']),
        status: _asString(json['status'], 'pending'),
        createdAt: _asString(json['created_at']),
        decidedAt: _asNullableString(json['decided_at']),
        projectId: _asNullableString(json['project_id']),
        worktreeId: _asNullableString(json['worktree_id']),
      );

  Map<String, dynamic> toJson() => {
    'id': id,
    'session_id': sessionId,
    'node_id': nodeId,
    'ai_profile_id': aiProfileId,
    'tool_name': toolName,
    'prompt': prompt,
    'status': status,
    'created_at': createdAt,
    if (decidedAt != null) 'decided_at': decidedAt,
    if (projectId != null) 'project_id': projectId,
    if (worktreeId != null) 'worktree_id': worktreeId,
  };
}

/// Mirrors `QuotaBucket` from kame-protocol.
class QuotaWindow {
  const QuotaWindow({
    required this.id,
    required this.label,
    required this.window,
    required this.usedPercent,
    required this.remainingPercent,
    this.resetAt,
  });

  final String id;
  final String label;
  final String window;
  final double usedPercent;
  final double remainingPercent;
  final String? resetAt;

  bool get isFiveHour => window == '5h';
  bool get isWeekly => window == 'weekly';

  factory QuotaWindow.fromJson(Map<String, dynamic> json) => QuotaWindow(
    id: _asString(json['id']),
    label: _asString(json['label']),
    window: _asString(json['window']),
    usedPercent: _asDouble(json['used_percent']),
    remainingPercent: _asDouble(json['remaining_percent']),
    resetAt: _asNullableString(json['reset_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'label': label,
    'window': window,
    'used_percent': usedPercent,
    'remaining_percent': remainingPercent,
    if (resetAt != null) 'reset_at': resetAt,
  };
}

/// Mirrors `ProviderQuota` from kame-protocol.
class ProviderQuota {
  const ProviderQuota({
    required this.provider,
    required this.name,
    this.plan,
    this.resetAt,
    this.buckets = const [],
    this.todayCostUsd,
    required this.status,
    this.error,
  });

  final String provider;
  final String name;
  final String? plan;
  final String? resetAt;
  final List<QuotaWindow> buckets;
  final double? todayCostUsd;
  final String status;
  final String? error;

  factory ProviderQuota.fromJson(Map<String, dynamic> json) => ProviderQuota(
    provider: _asString(json['provider']),
    name: _asString(json['name']),
    plan: _asNullableString(json['plan']),
    resetAt: _asNullableString(json['reset_at']),
    buckets: (json['buckets'] as List<dynamic>? ?? const [])
        .map((e) => QuotaWindow.fromJson(_asMap(e)))
        .toList(),
    todayCostUsd: _asNullableDouble(json['today_cost_usd']),
    status: _asString(json['status'], 'unavailable'),
    error: _asNullableString(json['error']),
  );

  Map<String, dynamic> toJson() => {
    'provider': provider,
    'name': name,
    if (plan != null) 'plan': plan,
    if (resetAt != null) 'reset_at': resetAt,
    'buckets': buckets.map((e) => e.toJson()).toList(),
    if (todayCostUsd != null) 'today_cost_usd': todayCostUsd,
    'status': status,
    if (error != null) 'error': error,
  };
}

/// Mirrors `NodeQuotasResponse` from kame-protocol.
class QuotaSnapshot {
  const QuotaSnapshot({
    required this.nodeId,
    required this.fetchedAt,
    this.providers = const [],
  });

  final String nodeId;
  final String fetchedAt;
  final List<ProviderQuota> providers;

  factory QuotaSnapshot.fromJson(Map<String, dynamic> json) => QuotaSnapshot(
    nodeId: _asString(json['node_id']),
    fetchedAt: _asString(json['fetched_at']),
    providers: (json['providers'] as List<dynamic>? ?? const [])
        .map((e) => ProviderQuota.fromJson(_asMap(e)))
        .toList(),
  );

  Map<String, dynamic> toJson() => {
    'node_id': nodeId,
    'fetched_at': fetchedAt,
    'providers': providers.map((e) => e.toJson()).toList(),
  };
}

/// Mirrors `CompactResponse` from kame-protocol.
class CompactResult {
  const CompactResult({
    required this.compacted,
    this.message,
    this.removedMessages = 0,
    this.summary,
  });

  final bool compacted;
  final String? message;
  final int removedMessages;
  final String? summary;

  factory CompactResult.fromJson(Map<String, dynamic> json) => CompactResult(
    compacted: _asBool(json['compacted']),
    message: _asNullableString(json['message']),
    removedMessages: _asInt(json['removed_messages']),
    summary: _asNullableString(json['summary']),
  );

  Map<String, dynamic> toJson() => {
    'compacted': compacted,
    if (message != null) 'message': message,
    'removed_messages': removedMessages,
    if (summary != null) 'summary': summary,
  };
}

/// Mirrors `Automation` from kame-protocol.
class Automation {
  const Automation({
    required this.id,
    required this.name,
    required this.nodeId,
    required this.aiProfileId,
    required this.enabled,
    required this.triggerType,
    this.schedule,
    required this.prompt,
    required this.notifyDiscord,
    this.timezone,
    this.lastRunAt,
    this.nextRunAt,
    required this.createdAt,
  });

  final String id;
  final String name;
  final String nodeId;
  final String aiProfileId;
  final bool enabled;
  final String triggerType;
  final String? schedule;
  final String prompt;
  final bool notifyDiscord;
  final String? timezone;
  final String? lastRunAt;
  final String? nextRunAt;
  final String createdAt;

  Automation copyWith({
    String? id,
    String? name,
    String? nodeId,
    String? aiProfileId,
    bool? enabled,
    String? triggerType,
    Object? schedule = _unset,
    String? prompt,
    bool? notifyDiscord,
    Object? timezone = _unset,
    Object? lastRunAt = _unset,
    Object? nextRunAt = _unset,
    String? createdAt,
  }) => Automation(
    id: id ?? this.id,
    name: name ?? this.name,
    nodeId: nodeId ?? this.nodeId,
    aiProfileId: aiProfileId ?? this.aiProfileId,
    enabled: enabled ?? this.enabled,
    triggerType: triggerType ?? this.triggerType,
    schedule: schedule == _unset ? this.schedule : schedule as String?,
    prompt: prompt ?? this.prompt,
    notifyDiscord: notifyDiscord ?? this.notifyDiscord,
    timezone: timezone == _unset ? this.timezone : timezone as String?,
    lastRunAt: lastRunAt == _unset ? this.lastRunAt : lastRunAt as String?,
    nextRunAt: nextRunAt == _unset ? this.nextRunAt : nextRunAt as String?,
    createdAt: createdAt ?? this.createdAt,
  );

  factory Automation.fromJson(Map<String, dynamic> json) => Automation(
    id: _asString(json['id']),
    name: _asString(json['name']),
    nodeId: _asString(json['node_id']),
    aiProfileId: _asString(json['ai_profile_id']),
    enabled: _asBool(json['enabled']),
    triggerType: _asString(json['trigger_type'], 'cron'),
    schedule: _asNullableString(json['schedule']),
    prompt: _asString(json['prompt']),
    notifyDiscord: _asBool(json['notify_discord']),
    timezone: _asNullableString(json['timezone']),
    lastRunAt: _asNullableString(json['last_run_at']),
    nextRunAt: _asNullableString(json['next_run_at']),
    createdAt: _asString(json['created_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'node_id': nodeId,
    'ai_profile_id': aiProfileId,
    'enabled': enabled,
    'trigger_type': triggerType,
    if (schedule != null) 'schedule': schedule,
    'prompt': prompt,
    'notify_discord': notifyDiscord,
    if (timezone != null) 'timezone': timezone,
    if (lastRunAt != null) 'last_run_at': lastRunAt,
    if (nextRunAt != null) 'next_run_at': nextRunAt,
    'created_at': createdAt,
  };
}

/// Mirrors `AutomationRun` from kame-protocol.
class AutomationRun {
  const AutomationRun({
    required this.id,
    required this.automationId,
    required this.status,
    this.outputSummary,
    required this.startedAt,
    this.finishedAt,
  });

  final String id;
  final String automationId;
  final String status;
  final String? outputSummary;
  final String startedAt;
  final String? finishedAt;

  factory AutomationRun.fromJson(Map<String, dynamic> json) => AutomationRun(
    id: _asString(json['id']),
    automationId: _asString(json['automation_id']),
    status: _asString(json['status']),
    outputSummary: _asNullableString(json['output_summary']),
    startedAt: _asString(json['started_at']),
    finishedAt: _asNullableString(json['finished_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'automation_id': automationId,
    'status': status,
    if (outputSummary != null) 'output_summary': outputSummary,
    'started_at': startedAt,
    if (finishedAt != null) 'finished_at': finishedAt,
  };
}

/// Mirrors `LiveCallSummary` from kame-protocol.
class LiveCallSummary {
  const LiveCallSummary({
    required this.id,
    required this.backend,
    required this.model,
    required this.startedAt,
    this.endedAt,
    this.endReason,
    required this.entryCount,
    this.preview,
  });

  final String id;
  final String backend;
  final String model;
  final String startedAt;
  final String? endedAt;
  final String? endReason;
  final int entryCount;
  final String? preview;

  String get backendLabel => switch (backend) {
    'gemini_live' => 'Gemini Live',
    'openai_realtime' => 'OpenAI Realtime',
    _ => backend,
  };

  factory LiveCallSummary.fromJson(Map<String, dynamic> json) =>
      LiveCallSummary(
        id: _asString(json['id']),
        backend: _asString(json['backend']),
        model: _asString(json['model']),
        startedAt: _asString(json['started_at']),
        endedAt: _asNullableString(json['ended_at']),
        endReason: _asNullableString(json['end_reason']),
        entryCount: _asInt(json['entry_count']),
        preview: _asNullableString(json['preview']),
      );

  Map<String, dynamic> toJson() => {
    'id': id,
    'backend': backend,
    'model': model,
    'started_at': startedAt,
    if (endedAt != null) 'ended_at': endedAt,
    if (endReason != null) 'end_reason': endReason,
    'entry_count': entryCount,
    if (preview != null) 'preview': preview,
  };
}

/// Mirrors `LiveCallEntry` from kame-protocol.
class LiveCallEntry {
  const LiveCallEntry({
    required this.id,
    required this.kind,
    this.role,
    this.toolName,
    required this.text,
    required this.createdAt,
  });

  final int id;
  final String kind;
  final String? role;
  final String? toolName;
  final String text;
  final String createdAt;

  bool get isTool => kind == 'tool';
  bool get isUser => kind == 'transcript' && role == 'user';
  bool get isAssistant => kind == 'transcript' && role == 'assistant';

  factory LiveCallEntry.fromJson(Map<String, dynamic> json) => LiveCallEntry(
    id: _asInt(json['id']),
    kind: _asString(json['kind'], 'transcript'),
    role: _asNullableString(json['role']),
    toolName: _asNullableString(json['tool_name']),
    text: _asString(json['text']),
    createdAt: _asString(json['created_at']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'kind': kind,
    if (role != null) 'role': role,
    if (toolName != null) 'tool_name': toolName,
    'text': text,
    'created_at': createdAt,
  };
}

/// Mirrors `LiveCallDetail` from kame-protocol.
class LiveCallDetail {
  const LiveCallDetail({
    required this.call,
    required this.entries,
  });

  final LiveCallSummary call;
  final List<LiveCallEntry> entries;

  factory LiveCallDetail.fromJson(Map<String, dynamic> json) => LiveCallDetail(
    call: LiveCallSummary.fromJson(_asMap(json['call'])),
    entries: (json['entries'] as List<dynamic>? ?? const [])
        .map((e) => LiveCallEntry.fromJson(_asMap(e)))
        .toList(),
  );

  Map<String, dynamic> toJson() => {
    'call': call.toJson(),
    'entries': entries.map((e) => e.toJson()).toList(),
  };
}

class ComputerStatusEvent {
  const ComputerStatusEvent({
    required this.nodeId,
    required this.state,
    this.statusText,
    this.confirmPrompt,
    this.taskId,
    this.epoch,
    this.approvalId,
  });
  final String nodeId;
  final String state;
  final String? statusText, confirmPrompt, taskId, approvalId;
  final int? epoch;

  factory ComputerStatusEvent.fromJson(Map<String, dynamic> json) {
    String? field(String key) =>
        json[key] is String ? json[key] as String : null;
    return ComputerStatusEvent(
      nodeId: field('node_id') ?? '',
      state: field('state') ?? '',
      statusText: field('status_text'),
      confirmPrompt: field('confirm_prompt'),
      taskId: field('task_id'),
      epoch: int.tryParse('${json['epoch']}'),
      approvalId: field('approval_id'),
    );
  }
}
