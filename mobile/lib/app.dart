import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import 'screens/chat/chat_tab_screen.dart';
import 'screens/chat/session_chat_screen.dart';
import 'screens/google/google_tab_screen.dart';
import 'screens/music/playlists_screen.dart';
import 'screens/quotas/quotas_screen.dart';
import 'screens/servers/server_list_screen.dart';
import 'screens/settings/settings_screen.dart';
import 'screens/voice/live_call_screen.dart';
import 'services/notification_service.dart';
import 'state/app_controller.dart';
import 'theme/kame_theme.dart';
import 'widgets/computer_approval_banner.dart';

class KameApp extends StatelessWidget {
  const KameApp({super.key, required this.controller});

  final AppController controller;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'kame-shell',
      debugShowCheckedModeBanner: false,
      theme: buildKameTheme(),
      builder: (context, child) => GestureDetector(
        behavior: HitTestBehavior.translucent,
        onTap: () => FocusManager.instance.primaryFocus?.unfocus(),
        child: ComputerApprovalHost(
          controller: controller,
          child: child ?? const SizedBox.shrink(),
        ),
      ),
      home: KameShellHome(controller: controller),
    );
  }
}

class KameShellHome extends StatefulWidget {
  const KameShellHome({super.key, required this.controller});

  final AppController controller;

  @override
  State<KameShellHome> createState() => _KameShellHomeState();
}

class _KameShellHomeState extends State<KameShellHome>
    with WidgetsBindingObserver {
  int _selectedIndex = 0;
  StreamSubscription<AppNotification>? _bannerSub;
  StreamSubscription<AppNotification>? _tapSub;
  StreamSubscription<void>? _openCallSub;
  Timer? _bannerTimer;
  AppNotification? _activeBanner;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bannerSub = widget.controller.notificationService.banners.listen(
      _showBanner,
    );
    _tapSub = widget.controller.notificationService.taps.listen(
      _handleNotificationTap,
    );
    _openCallSub = widget.controller.liveCall.openCallUiRequests.listen(
      (_) => _openLiveCall(),
    );
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _bannerSub?.cancel();
    _tapSub?.cancel();
    _openCallSub?.cancel();
    _bannerTimer?.cancel();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // Android shows a running call by its foreground service instead.
    if (defaultTargetPlatform == TargetPlatform.iOS) {
      final liveCall = widget.controller.liveCall;
      switch (state) {
        case AppLifecycleState.inactive ||
            AppLifecycleState.hidden ||
            AppLifecycleState.paused:
          unawaited(liveCall.showCallNotification());
        case AppLifecycleState.resumed || AppLifecycleState.detached:
          unawaited(liveCall.cancelCallNotification());
      }
    }
    if (state == AppLifecycleState.resumed) {
      // Refreshes data and the event link only; a running call has its own connection.
      unawaited(widget.controller.handleAppResumed());
    }
  }

  void _showBanner(AppNotification notification) {
    if (!mounted) return;
    _bannerTimer?.cancel();
    setState(() => _activeBanner = notification);
    _bannerTimer = Timer(const Duration(seconds: 4), () {
      if (mounted && _activeBanner?.id == notification.id) {
        setState(() => _activeBanner = null);
      }
    });
  }

  void _dismissBanner() {
    _bannerTimer?.cancel();
    if (mounted && _activeBanner != null) {
      setState(() => _activeBanner = null);
    }
  }

  void _handleNotificationTap(AppNotification notification) {
    if (!mounted) return;
    _dismissBanner();
    final target = notification.targetTab.clamp(0, 4);
    final navigator = Navigator.of(context);
    navigator.popUntil((route) => route.isFirst);
    _selectTab(target);
    final sessionId = notification.sessionId;
    if (sessionId != null && sessionId.isNotEmpty) {
      _selectTab(1);
      navigator.push(
        MaterialPageRoute<void>(
          builder: (_) => SessionChatScreen(
            controller: widget.controller,
            sessionId: sessionId,
          ),
        ),
      );
    }
  }

  void _selectTab(int index) {
    if (_selectedIndex == index) return;
    setState(() => _selectedIndex = index);
  }

  void _openLiveCall() {
    if (!mounted) return;
    final navigator = Navigator.of(context);
    final open = LiveCallScreen.openRoute;
    if (open != null && open.isActive) {
      navigator.popUntil((route) => identical(route, open));
      return;
    }
    navigator.push(
      MaterialPageRoute<void>(
        builder: (_) => LiveCallScreen(
          liveCall: widget.controller.liveCall,
          appController: widget.controller,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final pages = [
      ServerListScreen(
        controller: widget.controller,
        onOpenSettings: () => _selectTab(4),
      ),
      ChatTabScreen(
        controller: widget.controller,
        onOpenSettings: () => _selectTab(4),
      ),
      GoogleTabScreen(
        controller: widget.controller,
        onOpenSettings: () => _selectTab(4),
      ),
      QuotasScreen(
        controller: widget.controller,
        onOpenSettings: () => _selectTab(4),
      ),
      SettingsScreen(controller: widget.controller),
    ];

    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final pending = widget.controller.pendingPermissionCount;
        final liveCall = widget.controller.liveCall;
        final banner = _activeBanner;
        final wide = MediaQuery.sizeOf(context).width >= 600;
        final content = Stack(
          children: [
            Column(
              children: [
                if (wide && liveCall.isActive)
                  SafeArea(
                    bottom: false,
                    child: ActiveLiveCallMiniBar(
                      liveCall: liveCall,
                      onTap: _openLiveCall,
                    ),
                  ),
                Expanded(
                  child: IndexedStack(index: _selectedIndex, children: pages),
                ),
                MiniPlayer(widget.controller),
                if (!wide && liveCall.isActive)
                  ActiveLiveCallMiniBar(
                    liveCall: liveCall,
                    onTap: _openLiveCall,
                  ),
              ],
            ),
            if (banner != null)
              Positioned(
                top: 0,
                left: 12,
                right: 12,
                child: SafeArea(
                  bottom: false,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: _NotificationBanner(
                      notification: banner,
                      onTap: () =>
                          widget.controller.notificationService.emitTap(banner),
                      onDismiss: _dismissBanner,
                    ),
                  ),
                ),
              ),
          ],
        );

        if (wide) {
          return Scaffold(
            body: Row(
              children: [
                NavigationRail(
                  selectedIndex: _selectedIndex,
                  onDestinationSelected: _selectTab,
                  labelType: NavigationRailLabelType.all,
                  destinations: [
                    const NavigationRailDestination(
                      icon: Icon(Icons.dns_outlined),
                      selectedIcon: Icon(Icons.dns),
                      label: Text('서버'),
                    ),
                    NavigationRailDestination(
                      icon: _ChatBadgeIcon(count: pending, selected: false),
                      selectedIcon: _ChatBadgeIcon(
                        count: pending,
                        selected: true,
                      ),
                      label: const Text('채팅'),
                    ),
                    const NavigationRailDestination(
                      icon: Icon(Icons.calendar_today_outlined),
                      selectedIcon: Icon(Icons.calendar_today),
                      label: Text('라이프'),
                    ),
                    const NavigationRailDestination(
                      icon: Icon(Icons.speed_outlined),
                      selectedIcon: Icon(Icons.speed),
                      label: Text('사용량'),
                    ),
                    const NavigationRailDestination(
                      icon: Icon(Icons.tune_outlined),
                      selectedIcon: Icon(Icons.tune),
                      label: Text('설정'),
                    ),
                  ],
                ),
                const VerticalDivider(
                  width: 1,
                  thickness: 1,
                  color: KameColors.line,
                ),
                Expanded(child: content),
              ],
            ),
          );
        }

        return Scaffold(
          body: content,
          bottomNavigationBar: Container(
            decoration: const BoxDecoration(
              border: Border(top: BorderSide(color: KameColors.line)),
            ),
            child: NavigationBar(
              selectedIndex: _selectedIndex,
              onDestinationSelected: _selectTab,
              destinations: [
                const NavigationDestination(
                  icon: Icon(Icons.dns_outlined),
                  selectedIcon: Icon(Icons.dns),
                  label: '서버',
                ),
                NavigationDestination(
                  icon: _ChatBadgeIcon(
                    count: pending,
                    selected: false,
                  ),
                  selectedIcon: _ChatBadgeIcon(
                    count: pending,
                    selected: true,
                  ),
                  label: '채팅',
                ),
                const NavigationDestination(
                  icon: Icon(Icons.calendar_today_outlined),
                  selectedIcon: Icon(Icons.calendar_today),
                  label: '라이프',
                ),
                const NavigationDestination(
                  icon: Icon(Icons.speed_outlined),
                  selectedIcon: Icon(Icons.speed),
                  label: '사용량',
                ),
                const NavigationDestination(
                  icon: Icon(Icons.tune_outlined),
                  selectedIcon: Icon(Icons.tune),
                  label: '설정',
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _NotificationBanner extends StatelessWidget {
  const _NotificationBanner({
    required this.notification,
    required this.onTap,
    required this.onDismiss,
  });

  final AppNotification notification;
  final VoidCallback onTap;
  final VoidCallback onDismiss;

  IconData _iconForKind(KameNotificationKind kind) => switch (kind) {
    KameNotificationKind.toolApproval => Icons.notifications_active_outlined,
    KameNotificationKind.replyDone => Icons.chat_bubble_outline,
    KameNotificationKind.workerResult => Icons.task_alt_outlined,
    KameNotificationKind.nodeOffline => Icons.cloud_off_outlined,
    KameNotificationKind.lowQuota => Icons.warning_amber_rounded,
    KameNotificationKind.newMail => Icons.mail_outline,
    KameNotificationKind.calendarReminder => Icons.event_outlined,
  };

  Color _accentForKind(KameNotificationKind kind) => switch (kind) {
    KameNotificationKind.toolApproval => KameColors.warn,
    KameNotificationKind.nodeOffline ||
    KameNotificationKind.lowQuota => KameColors.danger,
    _ => KameColors.shell,
  };

  @override
  Widget build(BuildContext context) {
    final accent = _accentForKind(notification.kind);
    return Material(
      key: const Key('app.notification_banner'),
      color: KameColors.raised,
      elevation: 6,
      borderRadius: BorderRadius.circular(13),
      child: InkWell(
        borderRadius: BorderRadius.circular(13),
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(13),
            border: Border.all(color: accent.withValues(alpha: 0.55)),
          ),
          child: Row(
            children: [
              Icon(_iconForKind(notification.kind), color: accent, size: 19),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      notification.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        color: KameColors.text,
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 1),
                    Text(
                      notification.body,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        color: KameColors.subtleText,
                        fontSize: 12,
                      ),
                    ),
                  ],
                ),
              ),
              IconButton(
                visualDensity: VisualDensity.compact,
                tooltip: '닫기',
                icon: const Icon(
                  Icons.close,
                  size: 16,
                  color: KameColors.muted,
                ),
                onPressed: onDismiss,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ChatBadgeIcon extends StatelessWidget {
  const _ChatBadgeIcon({required this.count, required this.selected});

  final int count;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final icon = Icon(
      selected ? Icons.chat_bubble : Icons.chat_bubble_outline,
    );
    if (count <= 0) return icon;
    return Badge(
      backgroundColor: KameColors.warn,
      textColor: KameColors.onAccent,
      label: Text(count > 99 ? '99+' : '$count'),
      child: icon,
    );
  }
}
