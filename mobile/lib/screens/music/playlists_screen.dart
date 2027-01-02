import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../state/music_controller.dart';
import '../../theme/kame_theme.dart';

class PlaylistsButton extends StatelessWidget {
  const PlaylistsButton(this.controller, {super.key});
  final AppController controller;
  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: '음악과 재생목록',
    icon: const Icon(Icons.queue_music),
    onPressed: () => PlaylistsScreen.open(context, controller),
  );
}

String _formatDuration(Duration duration) {
  final total = duration.isNegative ? 0 : duration.inSeconds;
  final m = total ~/ 60;
  final s = total % 60;
  return '$m:${s.toString().padLeft(2, '0')}';
}

class _MusicProgressBar extends StatefulWidget {
  const _MusicProgressBar({
    required this.position,
    required this.duration,
    required this.onSeek,
  });

  final Duration position;
  final Duration duration;
  final ValueChanged<Duration> onSeek;

  @override
  State<_MusicProgressBar> createState() => _MusicProgressBarState();
}

class _MusicProgressBarState extends State<_MusicProgressBar> {
  double? _dragMs;

  @override
  Widget build(BuildContext context) {
    final maxMs = widget.duration.inMilliseconds.toDouble();
    final currentMs = (_dragMs ?? widget.position.inMilliseconds.toDouble())
        .clamp(0.0, maxMs);
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 0, 12, 4),
      child: Row(
        children: [
          Text(
            _formatDuration(Duration(milliseconds: currentMs.round())),
            style: const TextStyle(
              fontSize: 11,
              color: KameColors.muted,
              fontFeatures: [FontFeature.tabularFigures()],
            ),
          ),
          Expanded(
            child: SliderTheme(
              data: SliderTheme.of(context).copyWith(
                trackHeight: 2.5,
                thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 6),
                overlayShape: const RoundSliderOverlayShape(overlayRadius: 12),
                activeTrackColor: KameColors.shell,
                inactiveTrackColor: KameColors.line,
                thumbColor: KameColors.shell,
              ),
              child: Slider(
                min: 0,
                max: maxMs,
                value: currentMs,
                onChanged: (value) => setState(() => _dragMs = value),
                onChangeEnd: (value) {
                  setState(() => _dragMs = null);
                  widget.onSeek(Duration(milliseconds: value.round()));
                },
              ),
            ),
          ),
          Text(
            _formatDuration(widget.duration),
            style: const TextStyle(
              fontSize: 11,
              color: KameColors.muted,
              fontFeatures: [FontFeature.tabularFigures()],
            ),
          ),
        ],
      ),
    );
  }
}

class MiniPlayer extends StatelessWidget {
  const MiniPlayer(this.controller, {super.key, this.expanded = false});
  final AppController controller;
  final bool expanded;

  void _showQueueSheet(BuildContext context) {
    final music = controller.music;
    showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      builder: (context) => ListenableBuilder(
        listenable: music,
        builder: (context, _) {
          final items = music.queueItems;
          final currentIdx = music.queueIndex;
          return SafeArea(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 0, 8, 8),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          music.playlistName == null
                              ? '재생 대기열 (${items.length}곡)'
                              : '${music.playlistName} · ${items.length}곡',
                          style: const TextStyle(
                            fontSize: 15,
                            fontWeight: FontWeight.w600,
                          ),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      TextButton.icon(
                        onPressed: items.length > currentIdx + 2
                            ? music.shuffleQueue
                            : null,
                        icon: Icon(
                          Icons.shuffle,
                          size: 18,
                          color: music.queueShuffled
                              ? KameColors.shell
                              : null,
                        ),
                        label: const Text('남은 곡 셔플'),
                      ),
                    ],
                  ),
                ),
                const Divider(height: 1),
                Flexible(
                  child: ListView.builder(
                    shrinkWrap: true,
                    itemCount: items.length + (music.autoplay ? 1 : 0),
                    itemBuilder: (context, i) {
                      if (i == items.length) {
                        return const ListTile(
                          dense: true,
                          leading: Icon(
                            Icons.autorenew,
                            size: 18,
                            color: KameColors.muted,
                          ),
                          title: Text(
                            '재생목록이 끝나면 추천곡을 자동 재생합니다.',
                            style: TextStyle(
                              fontSize: 12,
                              color: KameColors.muted,
                            ),
                          ),
                        );
                      }
                      final item = items[i];
                      final isCurrent = i == currentIdx;
                      final isNext = i == currentIdx + 1;
                      final isPast = i < currentIdx;
                      return ListTile(
                        dense: true,
                        leading: Text(
                          '${i + 1}',
                          style: TextStyle(
                            color: isCurrent
                                ? KameColors.shell
                                : KameColors.muted,
                            fontWeight: isCurrent ? FontWeight.bold : null,
                          ),
                        ),
                        title: Text(
                          item.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: isCurrent
                                ? KameColors.shell
                                : isPast
                                ? KameColors.muted
                                : null,
                            fontWeight: isCurrent ? FontWeight.w600 : null,
                          ),
                        ),
                        subtitle: item.channel == null
                            ? null
                            : Text(
                                item.channel!,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                        trailing: isCurrent
                            ? const Text(
                                '재생 중',
                                style: TextStyle(
                                  fontSize: 11,
                                  color: KameColors.shell,
                                ),
                              )
                            : isNext
                            ? const Text(
                                '다음',
                                style: TextStyle(
                                  fontSize: 11,
                                  color: KameColors.muted,
                                ),
                              )
                            : null,
                      );
                    },
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }

  void _showVolumeSheet(BuildContext context, MusicController music) {
    showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (context) => ListenableBuilder(
        listenable: music,
        builder: (context, _) {
          final percent = (music.volume * 100).round();
          return SafeArea(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(20, 4, 20, 20),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text(
                    '음악 음향 조절',
                    style: TextStyle(
                      color: KameColors.text,
                      fontSize: 16,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 12),
                  Row(
                    children: [
                      const SizedBox(
                        width: 58,
                        child: Text(
                          '음악',
                          style: TextStyle(color: KameColors.muted, fontSize: 13),
                        ),
                      ),
                      Expanded(
                        child: Slider(
                          min: 0,
                          max: 1,
                          divisions: 100,
                          activeColor: KameColors.shell,
                          value: music.volume.clamp(0.0, 1.0),
                          onChanged: music.setVolume,
                        ),
                      ),
                      SizedBox(
                        width: 46,
                        child: Text(
                          '$percent%',
                          textAlign: TextAlign.right,
                          style: const TextStyle(
                            color: KameColors.muted,
                            fontSize: 12.5,
                            fontFeatures: [FontFeature.tabularFigures()],
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      const SizedBox(
                        width: 58,
                        child: Text(
                          '덕킹 모드',
                          style: TextStyle(color: KameColors.muted, fontSize: 13),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: SegmentedButton<MusicDuckingMode>(
                          showSelectedIcon: false,
                          segments: const [
                            ButtonSegment(
                              value: MusicDuckingMode.smart,
                              label: Text('스마트'),
                            ),
                            ButtonSegment(
                              value: MusicDuckingMode.aiOnly,
                              label: Text('AI만'),
                            ),
                            ButtonSegment(
                              value: MusicDuckingMode.off,
                              label: Text('끄기'),
                            ),
                          ],
                          selected: {music.duckingMode},
                          onSelectionChanged: (selected) {
                            music.setDuckingMode(selected.first);
                          },
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final music = controller.music;
    return ListenableBuilder(
      listenable: music,
      builder: (context, _) {
        if (!music.visible) return const SizedBox.shrink();
        final ready = music.track != null && !music.loading;
        final totalDuration = music.duration;
        final showSeek =
            ready && totalDuration != null && totalDuration.inSeconds > 0;
        return Material(
          color: KameColors.raised,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                children: [
                  const SizedBox(width: 12),
                  if (music.loading)
                    const SizedBox.square(
                      dimension: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  else
                    Icon(
                      music.error != null
                          ? Icons.error_outline
                          : Icons.graphic_eq,
                      color: music.error != null
                          ? KameColors.danger
                          : KameColors.shell,
                      size: 20,
                    ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: InkWell(
                      onTap: expanded
                          ? null
                          : () => PlaylistsScreen.open(context, controller),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 10),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Text(
                              music.error ?? music.track?.title ?? '곡을 불러오는 중…',
                              maxLines: expanded ? 3 : 1,
                              overflow: TextOverflow.ellipsis,
                              style:
                                  const TextStyle(fontWeight: FontWeight.w600),
                            ),
                            if (music.track?.channel case final channel?)
                              Text(
                                channel,
                                style: const TextStyle(
                                  fontSize: 12,
                                  color: KameColors.muted,
                                ),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            if (expanded && music.hasQueue)
                              Text(
                                music.nextTrackTitle != null
                                    ? '다음: ${music.nextTrackTitle}'
                                    : (music.autoplay
                                          ? '다음: 추천곡 자동재생'
                                          : '마지막 곡'),
                                style: const TextStyle(
                                  fontSize: 11,
                                  color: KameColors.shell,
                                ),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                  if (ready) ...[
                    if (expanded && music.hasQueue) ...[
                      IconButton(
                        tooltip: '남은 곡 셔플',
                        onPressed: music.shuffleQueue,
                        icon: Icon(
                          Icons.shuffle,
                          size: 20,
                          color: music.queueShuffled ? KameColors.shell : null,
                        ),
                      ),
                      IconButton(
                        tooltip: '재생 순서 보기',
                        onPressed: () => _showQueueSheet(context),
                        icon: const Icon(Icons.format_list_numbered, size: 20),
                      ),
                    ],
                    IconButton(
                      tooltip: '이전 곡',
                      onPressed: music.canPrevious ? music.previous : null,
                      icon: const Icon(Icons.skip_previous),
                    ),
                    IconButton(
                      tooltip: music.playing ? '일시 정지' : '재생',
                      onPressed: music.toggle,
                      icon: Icon(
                        music.playing ? Icons.pause : Icons.play_arrow,
                      ),
                    ),
                    IconButton(
                      tooltip: '다음 곡',
                      onPressed: music.next,
                      icon: const Icon(Icons.skip_next),
                    ),
                    IconButton(
                      tooltip: '음악 볼륨',
                      onPressed: () => _showVolumeSheet(context, music),
                      icon: Icon(
                        music.volume <= 0.001
                            ? Icons.volume_off
                            : Icons.volume_up,
                        size: 20,
                      ),
                    ),
                  ],
                  IconButton(
                    tooltip: '닫기',
                    onPressed: music.stop,
                    icon: const Icon(Icons.close, size: 18),
                  ),
                ],
              ),
              if (showSeek)
                _MusicProgressBar(
                  position: music.position,
                  duration: totalDuration,
                  onSeek: music.seek,
                ),
            ],
          ),
        );
      },
    );
  }
}

class PlaylistsScreen extends StatefulWidget {
  const PlaylistsScreen(this.controller, {super.key});
  final AppController controller;

  static void open(BuildContext context, AppController controller) {
    Navigator.of(context).push(
      MaterialPageRoute<void>(builder: (_) => PlaylistsScreen(controller)),
    );
  }

  @override
  State<PlaylistsScreen> createState() => _PlaylistsScreenState();
}

class _PlaylistsScreenState extends State<PlaylistsScreen> {
  final _paneKey = GlobalKey<PlaylistsPaneState>();

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('음악과 재생목록'),
        actions: [
          IconButton(
            tooltip: '새 재생목록',
            onPressed: () => _paneKey.currentState?.createPlaylist(),
            icon: const Icon(Icons.playlist_add),
          ),
        ],
      ),
      bottomNavigationBar: SafeArea(
        top: false,
        child: MiniPlayer(widget.controller, expanded: true),
      ),
      body: PlaylistsPane(widget.controller, key: _paneKey),
    );
  }
}

class PlaylistsPane extends StatefulWidget {
  const PlaylistsPane(
    this.controller, {
    super.key,
    this.showCreateAction = false,
  });

  final AppController controller;
  final bool showCreateAction;

  @override
  State<PlaylistsPane> createState() => PlaylistsPaneState();
}

class PlaylistsPaneState extends State<PlaylistsPane> {
  List<MusicPlaylist> _lists = [];
  bool _busy = false;
  String? _error;
  KameApi? _api;
  final _query = TextEditingController();

  void createPlaylist() {
    if (!_busy) _edit();
  }

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_serverChanged);
    _serverChanged();
  }

  void _serverChanged() {
    if (widget.controller.api == _api) return;
    _api = widget.controller.api;
    _lists = [];
    _refresh();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_serverChanged);
    _query.dispose();
    super.dispose();
  }

  Future<void> _refresh([Future<void> Function(KameApi api)? edit]) async {
    final api = _api;
    if (api == null) {
      setState(() {
        _busy = false;
        _error = '서버를 연결하세요.';
      });
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await edit?.call(api);
      // A YouTube playlist import returns just one item, reload all tracks.
      final lists = await api.playlists();
      if (mounted && api == _api) setState(() => _lists = lists);
    } catch (e) {
      if (mounted && api == _api) {
        setState(
          () => _error = e is ApiException ? e.message : '재생목록을 불러오지 못했습니다.',
        );
      }
    } finally {
      if (mounted && api == _api) setState(() => _busy = false);
    }
  }

  Future<void> _edit([MusicPlaylist? playlist]) async {
    var value = '';
    final result = await showDialog<String>(
      context: context,
      builder: (context) {
        void submit() {
          if (value.trim().isNotEmpty) Navigator.pop(context, value.trim());
        }

        return AlertDialog(
          title: Text(playlist == null ? '새 재생목록' : '${playlist.name}에 추가'),
          content: TextField(
            autofocus: true,
            onChanged: (v) => value = v,
            onSubmitted: (_) => submit(),
            decoration: InputDecoration(
              labelText: playlist == null ? '재생목록 이름' : '곡 제목 또는 YouTube URL',
              helperText: playlist == null
                  ? null
                  : 'YouTube 재생목록 주소도 가져올 수 있습니다.',
              helperMaxLines: 2,
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('취소'),
            ),
            FilledButton(
              onPressed: submit,
              child: Text(playlist == null ? '만들기' : '추가'),
            ),
          ],
        );
      },
    );
    if (!mounted || result == null) return;
    await _refresh((api) async {
      if (playlist == null) {
        await api.createPlaylist(result);
      } else {
        await api.addTrack(playlist.id, result);
      }
    });
  }

  Future<void> _delete(MusicPlaylist playlist, [MusicTrack? track]) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(track == null ? '재생목록 삭제' : '재생목록에서 삭제'),
        content: Text('‘${track?.title ?? playlist.name}’을 삭제할까요?'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('취소'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('삭제'),
          ),
        ],
      ),
    );
    if (!mounted || ok != true) return;
    await _refresh(
      (api) => track == null
          ? api.deletePlaylist(playlist.id)
          : api.removeTrack(playlist.id, track.id),
    );
  }

  @override
  Widget build(BuildContext context) {
    final music = widget.controller.music;
    void play() {
      if (_query.text.trim().isEmpty) return;
      FocusScope.of(context).unfocus();
      music.play(_query.text.trim());
    }

    return RefreshIndicator(
      onRefresh: _refresh,
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.all(14),
        children: [
          TextField(
            controller: _query,
            textInputAction: TextInputAction.search,
            onSubmitted: (_) => play(),
            decoration: InputDecoration(
              labelText: '곡 제목 또는 YouTube URL',
              suffixIcon: IconButton(
                tooltip: '바로 재생',
                onPressed: play,
                icon: const Icon(Icons.play_circle_fill),
              ),
            ),
          ),
          ListenableBuilder(
            listenable: music,
            builder: (context, _) => SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('추천곡 자동 재생'),
              subtitle: const Text('마지막 곡이 끝나면 비슷한 음악을 이어 듣습니다.'),
              value: music.autoplay,
              onChanged: music.setAutoplay,
            ),
          ),
          if (widget.showCreateAction && _lists.isNotEmpty)
            Align(
              alignment: Alignment.centerRight,
              child: TextButton.icon(
                onPressed: _busy ? null : () => _edit(),
                icon: const Icon(Icons.playlist_add, size: 18),
                label: const Text('새 재생목록'),
              ),
            ),
          if (_busy) const LinearProgressIndicator(),
          if (_error != null)
            ListTile(
              title: Text(
                _error!,
                style: const TextStyle(color: KameColors.danger),
              ),
              trailing: IconButton(
                onPressed: _refresh,
                icon: const Icon(Icons.refresh),
              ),
            ),
          if (!_busy && _error == null && _lists.isEmpty)
            OutlinedButton.icon(
              onPressed: () => _edit(),
              icon: const Icon(Icons.add),
              label: const Text('첫 재생목록 만들기'),
            ),
          for (final list in _lists)
            ExpansionTile(
              key: PageStorageKey(list.id),
              tilePadding: EdgeInsets.zero,
              leading: IconButton(
                tooltip: '목록 재생',
                onPressed:
                    list.tracks.isEmpty ? null : () => music.playPlaylist(list),
                icon: const Icon(Icons.play_circle_outline),
              ),
              title: Text(list.name),
              subtitle: Text('${list.tracks.length}곡'),
              children: [
                Row(
                  children: [
                    TextButton.icon(
                      onPressed: list.tracks.isEmpty
                          ? null
                          : () => music.playPlaylist(list, 0, true),
                      icon: const Icon(Icons.shuffle, size: 18),
                      label: const Text('셔플 재생'),
                    ),
                    TextButton.icon(
                      onPressed: _busy ? null : () => _edit(list),
                      icon: const Icon(Icons.add),
                      label: const Text('곡 또는 재생목록 추가'),
                    ),
                    const Spacer(),
                    IconButton(
                      tooltip: '재생목록 삭제',
                      onPressed: _busy ? null : () => _delete(list),
                      icon: const Icon(Icons.delete_outline),
                    ),
                  ],
                ),
                for (final (i, t) in list.tracks.indexed)
                  ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: Text('${i + 1}'),
                    title: Text(
                      t.title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    subtitle: t.channel == null ? null : Text(t.channel!),
                    onTap: () => music.playPlaylist(list, i),
                    trailing: IconButton(
                      tooltip: '곡 삭제',
                      onPressed: _busy ? null : () => _delete(list, t),
                      icon: const Icon(Icons.remove_circle_outline),
                    ),
                  ),
              ],
            ),
        ],
      ),
    );
  }
}
