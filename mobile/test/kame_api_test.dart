import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:kame_mobile/services/kame_api.dart';

void main() {
  test('HttpKameApi sends auth headers and parses endpoints', () async {
    final requests = <http.Request>[];
    final mockClient = MockClient((request) async {
      requests.add(request);
      final path = request.url.path;

      if (path == '/api/v1/health') {
        return http.Response(
          jsonEncode({'service': 'kame-core', 'version': '0.5.3'}),
          200,
        );
      }
      if (path == '/api/v1/nodes') {
        return http.Response(
          jsonEncode([
            {
              'id': 'n1',
              'name': 'turtleserver',
              'os': 'linux',
              'is_main_host': true,
              'mode': 'hub',
              'accent_color': '#4db08c',
            },
          ]),
          200,
        );
      }
      if (path == '/api/v1/nodes/n1/ping') {
        return http.Response(
          jsonEncode({
            'ok': true,
            'status': 'ok',
            'latency_ms': 24,
            'message': 'ok',
          }),
          200,
        );
      }
      if (path == '/api/v1/nodes/n2/wake') {
        return http.Response(
          jsonEncode({
            'ok': true,
            'sent_from': ['n1'],
            'failed': <String>[],
            'message': 'WOL sent',
          }),
          200,
        );
      }
      if (path == '/api/v1/sessions') {
        return http.Response(
          jsonEncode([
            {
              'id': 's1',
              'ai_profile_id': 'claude',
              'node_id': 'n1',
              'project_id': 'p1',
            },
            {
              'id': 's2',
              'ai_profile_id': 'claude',
              'node_id': 'n2',
              'project_id': 'p1',
            },
          ]),
          200,
        );
      }
      if (path == '/api/v1/permissions/perm1/decide') {
        return http.Response(jsonEncode({'id': 'perm1', 'status': 'allowed'}), 200);
      }
      if (path == '/api/v1/quotas') {
        return http.Response(
          jsonEncode({
            'node_id': 'n1',
            'fetched_at': '2026-12-30T12:00:00Z',
            'providers': <Object>[],
          }),
          200,
        );
      }
      if (path == '/api/v1/google') {
        return http.Response(
          jsonEncode({'text': 'ok', 'events': <Object>[]}),
          200,
        );
      }
      return http.Response(jsonEncode({'error': 'not found'}), 404);
    });

    final api = HttpKameApi(
      baseUrl: '100.64.0.10:7878/',
      token: 'secret-token',
      client: mockClient,
    );

    final health = await api.health();
    expect(health.version, '0.5.3');
    expect(requests.last.headers['Authorization'], isNull);

    final nodes = await api.listNodes();
    expect(nodes.single.name, 'turtleserver');
    expect(requests.last.headers['Authorization'], 'Bearer secret-token');
    expect(requests.last.url.toString(), 'http://100.64.0.10:7878/api/v1/nodes');

    final ping = await api.pingNode('n1');
    expect(ping.latencyMs, 24);
    expect(requests.last.method, 'POST');

    final wake = await api.wakeNode('n2');
    expect(wake.ok, isTrue);

    final filteredSessions = await api.listSessions(projectId: 'p1', nodeId: 'n1');
    expect(filteredSessions, hasLength(1));
    expect(filteredSessions.single.id, 's1');
    expect(requests.last.url.queryParameters['project_id'], 'p1');

    await api.decidePermission('perm1', 'allow');
    expect(jsonDecode(requests.last.body), {'decision': 'allow'});

    final quotas = await api.getQuotas(refresh: true);
    expect(quotas.nodeId, 'n1');
    expect(requests.last.url.queryParameters['refresh'], '1');

    final reply = await api.googleAction({'action': 'events'});
    expect(reply.text, 'ok');
    expect(jsonDecode(requests.last.body), {'action': 'events'});
  });

  test('HttpKameApi throws ApiException with server error message', () async {
    final mockClient = MockClient((_) async {
      return http.Response(jsonEncode({'error': 'unauthorized'}), 401);
    });

    final api = HttpKameApi(
      baseUrl: 'http://100.64.0.10:7878',
      token: 'bad',
      client: mockClient,
    );

    await expectLater(
      api.listNodes(),
      throwsA(
        isA<ApiException>()
            .having((e) => e.statusCode, 'statusCode', 401)
            .having((e) => e.message, 'message', 'unauthorized'),
      ),
    );
  });

  test('HttpKameApi downloads Drive files and mail attachments', () async {
    final requests = <http.Request>[];
    final api = HttpKameApi(
      baseUrl: 'http://100.64.0.10:7878',
      token: 'tok',
      client: MockClient((request) async {
        requests.add(request);
        if (request.url.path.contains('missing')) {
          return http.Response(jsonEncode({'error': 'not found'}), 404);
        }
        return http.Response.bytes(
          [0, 255, 1],
          200,
          headers: {'content-type': 'image/png'},
        );
      }),
    );

    final file = await api.downloadDriveMedia('f/1');
    expect(file.bytes, [0, 255, 1]);
    expect(file.contentType, 'image/png');
    expect(requests.last.method, 'GET');
    expect(requests.last.url.path, '/api/v1/google/drive/f%2F1/media');
    expect(requests.last.headers['Authorization'], 'Bearer tok');

    final attachment = await api.downloadMailAttachment(
      'm1',
      'a1',
      mimeType: 'image/png',
    );
    expect(attachment.bytes, [0, 255, 1]);
    expect(requests.last.url.path, '/api/v1/google/mail/m1/attachments/a1');
    expect(requests.last.url.queryParameters, {'mime': 'image/png'});

    await expectLater(
      api.downloadDriveMedia('missing'),
      throwsA(
        isA<ApiException>()
            .having((e) => e.statusCode, 'statusCode', 404)
            .having((e) => e.message, 'message', 'not found'),
      ),
    );
  });
}
