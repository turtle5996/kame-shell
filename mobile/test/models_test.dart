import 'package:flutter_test/flutter_test.dart';
import 'package:kame_mobile/models/models.dart';

void main() {
  test('computer.status preserves the approval and task identifiers', () {
    final status = WsEvent.fromJson({
      'type': 'computer.status',
      'data': {
        'node_id': 'n',
        'state': 'confirming',
        'status_text': 'Waiting',
        'confirm_prompt': 'Click?',
        'task_id': 't',
        'epoch': 42,
        'approval_id': 'a',
      },
    }).asComputerStatus!;
    expect(status.nodeId, 'n');
    expect(status.state, 'confirming');
    expect(status.statusText, 'Waiting');
    expect(status.confirmPrompt, 'Click?');
    expect(status.taskId, 't');
    expect(status.epoch, 42);
    expect(status.approvalId, 'a');
  });


  group('Core models', () {
    test('Node parses full JSON and optional metrics defensively', () {
      final node = Node.fromJson({
        'id': 'n1',
        'name': 'turtleserver',
        'os': 'linux',
        'is_main_host': true,
        'mode': 'hub',
        'accent_color': '#4db08c',
        'address': '100.64.0.10:7878',
        'wol_enabled': true,
        'cpu_percent': 31,
        'memory_percent': 58.5,
      });

      expect(node.id, 'n1');
      expect(node.name, 'turtleserver');
      expect(node.isOnline, isTrue);
      expect(node.isMainHost, isTrue);
      expect(node.osLabel, 'Linux');
      expect(node.hasResourceMetrics, isTrue);
      expect(node.cpuPercent, 31.0);
      expect(node.memoryPercent, 58.5);
      expect(node.diskPercent, isNull);
      expect(node.toJson()['is_main_host'], isTrue);
    });

    test('Node defaults gracefully on minimal JSON', () {
      final node = Node.fromJson({'id': 'n2', 'name': 'game_pc'});
      expect(node.mode, 'offline');
      expect(node.isOnline, isFalse);
      expect(node.hasResourceMetrics, isFalse);
    });

    test('NodePingResult and WolResult parse correctly', () {
      final ping = NodePingResult.fromJson({
        'ok': true,
        'status': 'ok',
        'latency_ms': 24,
        'message': 'pong',
      });
      expect(ping.ok, isTrue);
      expect(ping.latencyMs, 24);

      final wol = WolResult.fromJson({
        'ok': true,
        'sent_from': ['n1'],
        'failed': <String>[],
        'message': 'WOL 전송 완료',
      });
      expect(wol.ok, isTrue);
      expect(wol.sentFrom, ['n1']);
      expect(wol.failed, isEmpty);
    });

    test('Worker, Project, AiProfile, Session, ChatMessage, PermissionRequest', () {
      final worker = Worker.fromJson({
        'id': 'w1',
        'title': '메일 UI 검토',
        'status': 'running',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'started_at': '2026-12-30T13:00:00Z',
      });
      expect(worker.isRunning, isTrue);

      final project = Project.fromJson({
        'id': 'p1',
        'node_id': 'n1',
        'name': 'kame-shell',
        'root_path': '/repo',
        'kind': 'git',
        'default_branch': 'main',
      });
      expect(project.kind, 'git');

      final profile = AiProfile.fromJson({
        'id': 'claude',
        'name': 'Claude',
        'color': '#4db08c',
        'backend_type': 'cli',
        'provider': 'anthropic',
        'model': 'sonnet',
        'default_node_id': 'n1',
      });
      expect(profile.name, 'Claude');

      final session = Session.fromJson({
        'id': 's1',
        'ai_profile_id': 'claude',
        'node_id': 'n1',
        'project_id': 'p1',
        'busy': true,
      });
      expect(session.busy, isTrue);

      final message = ChatMessage.fromJson({
        'id': 'm1',
        'session_id': 's1',
        'role': 'assistant',
        'content': '완료했습니다.',
        'attachments': [
          {
            'id': 'a1',
            'name': 'log.txt',
            'mime_type': 'text/plain',
            'size_bytes': 120,
            'path': '/tmp/log.txt',
          },
        ],
      });
      expect(message.attachments.single.name, 'log.txt');

      final perm = PermissionRequest.fromJson({
        'id': 'pm1',
        'session_id': 's1',
        'node_id': 'n1',
        'ai_profile_id': 'claude',
        'tool_name': 'bash',
        'prompt': 'python -m pytest tests',
        'status': 'pending',
        'created_at': '2026-12-30T13:00:00Z',
        'project_id': 'p1',
      });
      expect(perm.isPending, isTrue);
      expect(perm.projectId, 'p1');
    });

    test('QuotaSnapshot parses buckets and windows', () {
      final snapshot = QuotaSnapshot.fromJson({
        'node_id': 'n1',
        'fetched_at': '2026-12-30T12:00:00Z',
        'providers': [
          {
            'provider': 'anthropic',
            'name': 'Claude',
            'plan': 'Max',
            'status': 'live',
            'buckets': [
              {
                'id': 'b1',
                'label': '5시간',
                'window': '5h',
                'used_percent': 36,
                'remaining_percent': 64,
                'reset_at': '2026-12-30T13:20:00Z',
              },
              {
                'id': 'b2',
                'label': '주간',
                'window': 'weekly',
                'used_percent': 29,
                'remaining_percent': 71,
                'reset_at': '2027-01-04T09:00:00Z',
              },
            ],
          },
        ],
      });

      expect(snapshot.providers, hasLength(1));
      final buckets = snapshot.providers.first.buckets;
      expect(buckets.first.isFiveHour, isTrue);
      expect(buckets.first.remainingPercent, 64.0);
      expect(buckets.last.isWeekly, isTrue);
      expect(buckets.last.remainingPercent, 71.0);
    });
  });

  group('Google models & WsEvent', () {
    test('GoogleAccount and GoogleReply parse events, mails, and files', () {
      final account = GoogleAccount.fromJson({
        'has_client_secret': true,
        'connected': true,
        'email': 'user@example.com',
        'calendar': true,
        'mail': true,
        'drive': true,
      });
      expect(account.connected, isTrue);
      expect(account.email, 'user@example.com');

      final reply = GoogleReply.fromJson({
        'text': 'ok',
        'events': [
          {
            'id': 'e1',
            'calendar': 'primary',
            'calendar_name': '기본',
            'writable': true,
            'title': '주간 회의',
            'all_day': false,
            'start': '2026-12-30T10:00:00+09:00',
            'end': '2026-12-30T11:00:00+09:00',
          },
        ],
        'mails': [
          {
            'id': 'ml1',
            'from': 'GitHub <noreply@github.com>',
            'subject': 'Release v0.5.3 published',
            'date': '2026-12-30T09:00:00Z',
            'snippet': 'Released',
            'unread': true,
          },
        ],
        'files': [
          {
            'id': 'f1',
            'name': '프로젝트',
            'mime_type': DriveItem.folderMime,
            'modified_at': '2026-12-30T08:00:00Z',
          },
        ],
      });

      expect(reply.events.single.title, '주간 회의');
      expect(reply.mails.single.unread, isTrue);
      expect(reply.files.single.isFolder, isTrue);
    });

    test('WsEvent decodes typed payloads', () {
      final nodeEvent = WsEvent.fromJson({
        'type': 'node.status',
        'data': {
          'id': 'n1',
          'name': 'turtleserver',
          'os': 'linux',
          'is_main_host': true,
          'mode': 'hub',
          'accent_color': '#4db08c',
        },
      });
      expect(nodeEvent.asNode?.name, 'turtleserver');

      final permEvent = WsEvent.fromJson({
        'type': 'permission.requested',
        'data': {
          'id': 'p1',
          'session_id': 's1',
          'node_id': 'n1',
          'ai_profile_id': 'claude',
          'tool_name': 'shell',
          'prompt': 'pytest',
          'status': 'pending',
          'created_at': '2026-12-30T09:00:00Z',
        },
      });
      expect(permEvent.asPermissionRequest?.prompt, 'pytest');

      final decidedEvent = WsEvent.fromJson({
        'type': 'permission.decided',
        'data': {'id': 'p1', 'decision': 'allow'},
      });
      expect(decidedEvent.decidedPermissionId, 'p1');
    });
  });
}
