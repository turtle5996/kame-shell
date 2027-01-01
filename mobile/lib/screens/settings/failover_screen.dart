import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';

class FailoverScreen extends StatelessWidget {
  const FailoverScreen({super.key, required this.controller});
  final AppController controller;

  Future<void> _add(BuildContext context) async {
    var name = '', url = '';
    final form = GlobalKey<FormState>();
    final server = await showDialog<ServerEndpoint>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('대체 서버 추가'),
        content: Form(
          key: form,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text('현재 접속 토큰을 공유하는 신뢰할 수 있는 서버만 추가하세요.'),
                TextFormField(
                  autofocus: true,
                  decoration: const InputDecoration(labelText: '서버 주소'),
                  keyboardType: TextInputType.url,
                  onChanged: (value) => url = normalizeBaseUrl(value),
                  validator: (_) {
                    final parsed = parseEndpoint({'url': url});
                    if (parsed == null) return '올바른 서버 주소를 입력하세요.';
                    if (controller.connection?.servers.any(
                          (s) => s.url == parsed.url,
                        ) ==
                        true) {
                      return '이미 등록된 주소입니다.';
                    }
                    return null;
                  },
                ),
                TextFormField(
                  decoration: const InputDecoration(labelText: '이름 (선택)'),
                  onChanged: (value) => name = value,
                ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('취소'),
          ),
          FilledButton(
            onPressed: () {
              if (form.currentState!.validate()) {
                Navigator.pop(
                  context,
                  parseEndpoint({'url': url, 'name': name}),
                );
              }
            },
            child: const Text('추가'),
          ),
        ],
      ),
    );
    if (server != null) await controller.addServer(server);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final conn = controller.connection;
      final servers = conn?.servers ?? const <ServerEndpoint>[];
      return Scaffold(
        appBar: AppBar(
          title: const Text('자동 서버 전환'),
          actions: [
            IconButton(
              tooltip: '서버 검색',
              onPressed: controller.discoverServers,
              icon: const Icon(Icons.refresh),
            ),
            IconButton(
              tooltip: '대체 서버 추가',
              onPressed: conn == null ? null : () => _add(context),
              icon: const Icon(Icons.add),
            ),
          ],
        ),
        body: ReorderableListView.builder(
          header: const Padding(
            padding: EdgeInsets.all(16),
            child: Text('연결이 끊기면 위에서부터 차례로 확인합니다. 오른쪽 손잡이를 끌어 순서를 바꿀 수 있습니다.'),
          ),
          buildDefaultDragHandles: false,
          onReorderItem: controller.moveServer,
          itemCount: servers.length,
          itemBuilder: (context, i) {
            final server = servers[i];
            final active = server.url == conn?.url;
            return ListTile(
              key: ValueKey(server.url),
              selected: active,
              leading: Icon(
                server.isHub ? Icons.hub_outlined : Icons.dns_outlined,
              ),
              title: Text(
                active
                    ? '${server.name} · ${controller.linkLabel}'
                    : server.name,
              ),
              subtitle: Text(server.url),
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (!active)
                    IconButton(
                      tooltip: '서버 삭제',
                      onPressed: () => controller.removeServer(server.url),
                      icon: const Icon(Icons.remove_circle_outline),
                    ),
                  ReorderableDragStartListener(
                    index: i,
                    child: const Padding(
                      padding: EdgeInsets.all(10),
                      child: Icon(Icons.drag_handle),
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      );
    },
  );
}
