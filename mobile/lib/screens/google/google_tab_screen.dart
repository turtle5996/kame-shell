import 'package:flutter/material.dart';

import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import '../music/playlists_screen.dart';
import 'calendar_pane.dart';
import 'drive_pane.dart';
import 'google_common.dart';
import 'mail_pane.dart';

class GoogleTabScreen extends StatefulWidget {
  const GoogleTabScreen({
    super.key,
    required this.controller,
    this.onOpenSettings,
  });

  final AppController controller;
  final VoidCallback? onOpenSettings;

  @override
  State<GoogleTabScreen> createState() => _GoogleTabScreenState();
}

class _GoogleTabScreenState extends State<GoogleTabScreen> {
  int _selectedSegment = 0;
  final Set<int> _visitedSegments = {0};

  Future<void> _refreshAccount() async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      await widget.controller.refreshGoogleAccount();
    } catch (e) {
      final msg = e is ApiException ? e.message : e.toString();
      messenger.showSnackBar(
        SnackBar(
          content: Text(
            'Google 계정 확인 실패: $msg',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final connectedServer = widget.controller.isConfigured;
        final account = widget.controller.googleAccount;
        final connectedGoogle = account?.connected == true;

        return Scaffold(
          appBar: AppBar(
            title: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text('라이프'),
                if (connectedGoogle &&
                    account?.email != null &&
                    account!.email!.isNotEmpty)
                  Text(
                    account.email!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.muted,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w400,
                    ),
                  ),
              ],
            ),
            actions: [
              if (connectedServer && _selectedSegment != 3)
                IconButton(
                  tooltip: '계정 새로고침',
                  icon: const Icon(Icons.refresh, color: KameColors.muted),
                  onPressed: _refreshAccount,
                ),
            ],
          ),
          body: !connectedServer
              ? GoogleGuidanceState(
                  icon: Icons.dns_outlined,
                  title: '연결된 서버가 없습니다',
                  message: '설정 탭에서 서버를 연결하면 Google 캘린더, 메일, 드라이브를 사용할 수 있습니다.',
                  actionLabel:
                      widget.onOpenSettings != null ? '서버 연결하기' : null,
                  onAction: widget.onOpenSettings,
                )
              : Column(
                  children: [
                    Padding(
                      padding: const EdgeInsets.fromLTRB(16, 4, 16, 4),
                      child: SizedBox(
                        width: double.infinity,
                        child: SegmentedButton<int>(
                          key: const Key('google.segments'),
                          showSelectedIcon: false,
                          style: ButtonStyle(
                            visualDensity: VisualDensity.compact,
                            padding: WidgetStateProperty.all(
                              const EdgeInsets.symmetric(
                                horizontal: 4,
                                vertical: 8,
                              ),
                            ),
                            backgroundColor:
                                WidgetStateProperty.resolveWith((states) {
                              if (states.contains(WidgetState.selected)) {
                                return KameColors.deep;
                              }
                              return KameColors.raised;
                            }),
                            foregroundColor:
                                WidgetStateProperty.resolveWith((states) {
                              if (states.contains(WidgetState.selected)) {
                                return Colors.white;
                              }
                              return KameColors.muted;
                            }),
                            side: WidgetStateProperty.all(
                              const BorderSide(color: KameColors.line),
                            ),
                            textStyle: WidgetStateProperty.all(
                              const TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          segments: const [
                            ButtonSegment<int>(
                              value: 0,
                              icon: Icon(Icons.calendar_today_outlined,
                                  size: 14),
                              label: Text(
                                '캘린더',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            ButtonSegment<int>(
                              value: 1,
                              icon: Icon(Icons.mail_outline, size: 14),
                              label: Text(
                                '메일',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            ButtonSegment<int>(
                              value: 2,
                              icon: Icon(Icons.folder_outlined, size: 14),
                              label: Text(
                                '드라이브',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            ButtonSegment<int>(
                              value: 3,
                              icon: Icon(Icons.queue_music, size: 14),
                              label: Text(
                                '재생목록',
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          ],
                          selected: {_selectedSegment},
                          onSelectionChanged: (next) {
                            if (next.isNotEmpty) {
                              setState(() {
                                _selectedSegment = next.first;
                                _visitedSegments.add(next.first);
                              });
                            }
                          },
                        ),
                      ),
                    ),
                    Expanded(
                      child: IndexedStack(
                        index: _selectedSegment,
                        children: [
                          if (!connectedGoogle) ...[
                            _googleNotConnected(),
                            _googleNotConnected(),
                            _googleNotConnected(),
                          ] else ...[
                            _visitedSegments.contains(0)
                                ? CalendarPane(
                                    controller: widget.controller,
                                    account: account!,
                                  )
                                : const SizedBox.shrink(),
                            _visitedSegments.contains(1)
                                ? MailPane(
                                    controller: widget.controller,
                                    account: account!,
                                  )
                                : const SizedBox.shrink(),
                            _visitedSegments.contains(2)
                                ? DrivePane(
                                    controller: widget.controller,
                                    account: account!,
                                  )
                                : const SizedBox.shrink(),
                          ],
                          _visitedSegments.contains(3)
                              ? PlaylistsPane(
                                  widget.controller,
                                  showCreateAction: true,
                                )
                              : const SizedBox.shrink(),
                        ],
                      ),
                    ),
                  ],
                ),
        );
      },
    );
  }

  Widget _googleNotConnected() {
    return GoogleGuidanceState(
      icon: Icons.account_circle_outlined,
      title: 'Google 계정이 연결되지 않았습니다',
      message: '데스크톱 kame-shell 설정에서 Google 계정을 연결한 뒤 새로고침해 주세요.',
      actionLabel: '다시 확인',
      onAction: _refreshAccount,
    );
  }
}
