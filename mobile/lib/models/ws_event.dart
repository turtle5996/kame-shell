import 'core_models.dart';

Map<String, dynamic> _asEventMap(dynamic value) =>
    value is Map<String, dynamic>
        ? value
        : (value is Map ? Map<String, dynamic>.from(value) : <String, dynamic>{});

/// Mirrors `ClientEvent` from `ui/src/types.ts` and `crates/kame-protocol`.
class WsEvent {
  const WsEvent({required this.type, required this.data});

  final String type;
  final Map<String, dynamic> data;

  factory WsEvent.fromJson(Map<String, dynamic> json) => WsEvent(
    type: json['type'] is String ? json['type'] as String : '',
    data: _asEventMap(json['data']),
  );

  Map<String, dynamic> toJson() => {'type': type, 'data': data};

  ComputerStatusEvent? get asComputerStatus =>
      type == 'computer.status' ? ComputerStatusEvent.fromJson(data) : null;

  Node? get asNode => type == 'node.status' ? Node.fromJson(data) : null;

  String? get deletedNodeId =>
      type == 'node.deleted' ? data['node_id'] as String? : null;

  Worker? get asWorker =>
      type == 'worker.updated' ? Worker.fromJson(data) : null;

  PermissionRequest? get asPermissionRequest =>
      type == 'permission.requested' ? PermissionRequest.fromJson(data) : null;

  String? get decidedPermissionId =>
      type == 'permission.decided' ? data['id'] as String? : null;

  String? get decidedPermissionDecision =>
      type == 'permission.decided' ? data['decision'] as String? : null;

  ChatMessage? get asDoneMessage =>
      type == 'message.done' ? ChatMessage.fromJson(data) : null;

  String? get messageDeltaText =>
      type == 'message.delta' ? data['text'] as String? : null;

  String? get messageId =>
      type == 'message.delta' || type == 'message.failed'
          ? data['message_id'] as String?
          : null;

  String? get failedMessageError =>
      type == 'message.failed' ? data['error'] as String? : null;

  String? get sessionId => data['session_id'] as String?;

  String? get turnStatus =>
      type == 'turn.state' ? data['status'] as String? : null;

  String? get turnStartedAt =>
      type == 'turn.state' ? data['started_at'] as String? : null;

  String? get turnError =>
      type == 'turn.state' ? data['error'] as String? : null;
}
