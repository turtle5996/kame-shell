import 'package:flutter/material.dart';

import '../../models/models.dart';
import '../../services/live_file_picker.dart';
import '../../state/app_controller.dart';
import '../../state/live_call_controller.dart';
import '../../state/music_controller.dart';
import '../../theme/kame_theme.dart';
import '../music/playlists_screen.dart';
import 'live_files_screen.dart';

class LiveCallScreen extends StatefulWidget {
  const LiveCallScreen({
    super.key,
    required this.liveCall,
    this.nodeId,
    this.projectId,
    this.appController,
    this.pickFile = pickLocalFile,
  });

  final LiveCallController liveCall;
  final String? nodeId;
  final String? projectId;

  /// Knows the projects that a file of the live box can be sent to.
  final AppController? appController;
  final LiveFilePicker pickFile;

  /// Route of the call screen that is open now, whoever pushed it.
  static Route<dynamic>? get openRoute => _LiveCallScreenState._openRoute;

  @override
  State<LiveCallScreen> createState() => _LiveCallScreenState();
}

class _LiveCallScreenState extends State<LiveCallScreen> {
  static Route<dynamic>? _openRoute;

  Route<dynamic>? _route;
  final TextEditingController _textController = TextEditingController();
  final ScrollController _scrollController = ScrollController();
  int _lastEntryCount = 0;
  bool _uploading = false;

  @override
  void initState() {
    super.initState();
    _lastEntryCount = widget.liveCall.entries.length;
    widget.liveCall.addListener(_onCallChanged);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final route = ModalRoute.of(context);
    if (route != _route) {
      _route = route;
      _openRoute = route;
    }
  }

  @override
  void dispose() {
    if (identical(_openRoute, _route)) _openRoute = null;
    widget.liveCall.removeListener(_onCallChanged);
    _textController.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  void _onCallChanged() {
    final count = widget.liveCall.entries.length;
    if (count > _lastEntryCount) {
      _lastEntryCount = count;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_scrollController.hasClients) return;
        _scrollController.animateTo(
          _scrollController.position.maxScrollExtent,
          duration: const Duration(milliseconds: 180),
          curve: Curves.easeOut,
        );
      });
    } else {
      _lastEntryCount = count;
    }
  }

  void _toggleCall() {
    if (widget.liveCall.isActive) {
      widget.liveCall.endCall();
    } else {
      widget.liveCall.startCall(
        nodeId: widget.nodeId,
        projectId: widget.projectId,
      );
    }
  }

  void _sendText() {
    final sent = widget.liveCall.sendText(_textController.text);
    if (sent) {
      _textController.clear();
    }
  }

  Future<void> _attachFile() async {
    setState(() => _uploading = true);
    await pickAndUploadLiveFile(
      liveCall: widget.liveCall,
      messenger: ScaffoldMessenger.of(context),
      pickFile: widget.pickFile,
    );
    if (mounted) setState(() => _uploading = false);
  }

  void _openLiveFiles() {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => LiveFilesScreen(
          liveCall: widget.liveCall,
          projects: widget.appController?.projects ?? const [],
          nodes: widget.appController?.nodes ?? const [],
          pickFile: widget.pickFile,
        ),
      ),
    );
  }

  void _openHistorySheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _CallHistorySheet(liveCall: widget.liveCall),
    );
  }

  void _openAudioSheet() {
    showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      backgroundColor: KameColors.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (_) => _AudioMixerSheet(
        liveCall: widget.liveCall,
        music: widget.liveCall.music ?? widget.appController?.music,
      ),
    );
  }

  Future<void> _chooseOutput() async {
    final call = widget.liveCall;
    if (!call.hasOutputSelector) return call.toggleSpeakerphone();
    try {
      final outputs = await call.listOutputs();
      if (!mounted) return;
      final choice = await showModalBottomSheet<int>(
        context: context,
        showDragHandle: true,
        builder: (context) => SafeArea(
          child: ListView(
            shrinkWrap: true,
            children: [
              const ListTile(title: Text('통화 음성 출력 기기')),
              for (final item in outputs)
                ListTile(
                  selected: item.id == call.outputId,
                  leading: Icon(
                    item.id == call.outputId
                        ? Icons.check_circle
                        : Icons.radio_button_unchecked,
                  ),
                  title: Text(item.label),
                  onTap: () => Navigator.pop(context, item.id),
                ),
            ],
          ),
        ),
      );
      if (choice == null || await call.selectOutput(choice)) return;
    } catch (_) {
      // A device can disappear between opening the picker and selecting it.
    }
    if (mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('출력 기기를 선택할 수 없습니다. 연결을 확인하세요.')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.liveCall,
      builder: (context, _) {
        final call = widget.liveCall;
        final statusColor = switch (call.status) {
          LiveCallStatus.live => KameColors.shell,
          LiveCallStatus.connecting => KameColors.warn,
          LiveCallStatus.error => KameColors.danger,
          LiveCallStatus.idle => KameColors.offlineStroke,
        };

        final statusText = switch (call.status) {
          LiveCallStatus.idle => '통화를 시작하려면 아래 버튼을 누르세요',
          LiveCallStatus.connecting => call.reconnecting ? '재연결 중…' : '연결 중…',
          LiveCallStatus.live =>
            call.muted
                ? '마이크 음소거됨'
                : call.aiLevel > 0.05
                ? 'AI가 말하는 중…'
                : call.micReceiving
                ? '듣고 있습니다…'
                : '마이크 연결 중…',
          LiveCallStatus.error => call.error ?? '통화 중 오류가 발생했습니다.',
        };

        return Scaffold(
          appBar: AppBar(
            title: const Text('라이브 통화'),
            actions: [
              IconButton(
                key: const Key('live_call.audio_button'),
                tooltip: '음향 조절',
                icon: const Icon(Icons.tune),
                onPressed: _openAudioSheet,
              ),
              if (widget.appController case final controller?)
                PlaylistsButton(controller),
              IconButton(
                key: const Key('live_call.files_button'),
                tooltip: '라이브 보관함',
                icon: Badge(
                  key: const Key('live_call.files_badge'),
                  isLabelVisible: call.unreadFileCount > 0,
                  smallSize: 8,
                  backgroundColor: KameColors.shell,
                  child: const Icon(Icons.folder_outlined),
                ),
                onPressed: _openLiveFiles,
              ),
              IconButton(
                key: const Key('live_call.history_button'),
                tooltip: '통화 기록',
                icon: const Icon(Icons.history),
                onPressed: _openHistorySheet,
              ),
            ],
          ),
          bottomNavigationBar: widget.appController == null
              ? null
              : SafeArea(top: false, child: MiniPlayer(widget.appController!)),
          body: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 560),
              child: Column(
                children: [
                  // Header pill & timer
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 4, 16, 10),
                    child: KameSectionCard(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 10,
                      ),
                      child: Row(
                        children: [
                          KameStatusDot(
                            online: call.status != LiveCallStatus.idle,
                            size: 9,
                            color: statusColor,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Text(
                                  call.backend != null
                                      ? call.backendLabel
                                      : '라이브 음성',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    color: KameColors.text,
                                    fontSize: 13.5,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                if (call.model != null &&
                                    call.model!.isNotEmpty)
                                  Text(
                                    call.model!,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                      color: KameColors.muted,
                                      fontSize: 11.5,
                                    ),
                                  ),
                              ],
                            ),
                          ),
                          const SizedBox(width: 10),
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 9,
                              vertical: 4,
                            ),
                            decoration: BoxDecoration(
                              color: KameColors.panel,
                              borderRadius: BorderRadius.circular(10),
                              border: Border.all(color: KameColors.line),
                            ),
                            child: Text(
                              formatCallDuration(call.elapsed),
                              key: const Key('live_call.timer'),
                              style: const TextStyle(
                                color: KameColors.text,
                                fontSize: 12.5,
                                fontWeight: FontWeight.w600,
                                fontFeatures: [FontFeature.tabularFigures()],
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),

                  // Level meter & status & tool chips
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 16),
                    child: Column(
                      children: [
                        _VoiceLevelMeter(
                          micLevel: call.micLevel,
                          aiLevel: call.aiLevel,
                          active: call.isLive,
                        ),
                        const SizedBox(height: 10),
                        Semantics(
                          liveRegion: true,
                          child: Text(
                            statusText,
                            key: const Key('live_call.status'),
                            textAlign: TextAlign.center,
                            // An error has to be readable in full to be acted on.
                            maxLines: call.status == LiveCallStatus.error
                                ? 5
                                : 2,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: call.status == LiveCallStatus.error
                                  ? KameColors.danger
                                  : KameColors.subtleText,
                              fontSize: 13,
                            ),
                          ),
                        ),
                        if (call.noteRecording) ...[
                          const SizedBox(height: 8),
                          _NoteRecordingBadge(target: call.noteTarget),
                        ],
                        if (call.runningTools.isNotEmpty) ...[
                          const SizedBox(height: 8),
                          Wrap(
                            spacing: 6,
                            runSpacing: 6,
                            alignment: WrapAlignment.center,
                            children: [
                              for (final tool in call.runningTools)
                                Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 5,
                                  ),
                                  decoration: BoxDecoration(
                                    color: KameColors.deep.withValues(
                                      alpha: 0.45,
                                    ),
                                    borderRadius: BorderRadius.circular(14),
                                    border: Border.all(
                                      color: KameColors.shell.withValues(
                                        alpha: 0.5,
                                      ),
                                    ),
                                  ),
                                  child: Text(
                                    liveToolChipLabel(tool),
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                      color: KameColors.shell,
                                      fontSize: 12,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                            ],
                          ),
                        ],
                      ],
                    ),
                  ),

                  const SizedBox(height: 12),
                  const Divider(height: 1, color: KameColors.line),

                  // Transcript & tool log
                  Expanded(
                    child: call.entries.isEmpty
                        ? Center(
                            child: Padding(
                              padding: const EdgeInsets.all(24),
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Icon(
                                    Icons.graphic_eq,
                                    size: 36,
                                    color: KameColors.muted.withValues(
                                      alpha: 0.6,
                                    ),
                                  ),
                                  const SizedBox(height: 8),
                                  const Text(
                                    '대화 기록이 여기에 표시됩니다',
                                    textAlign: TextAlign.center,
                                    style: TextStyle(
                                      color: KameColors.muted,
                                      fontSize: 13,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          )
                        : ListView.builder(
                            controller: _scrollController,
                            padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
                            itemCount: call.entries.length,
                            itemBuilder: (context, index) =>
                                _TranscriptRow(entry: call.entries[index]),
                          ),
                  ),

                  // Bottom composer & call controls
                  Container(
                    decoration: const BoxDecoration(
                      color: KameColors.panel,
                      border: Border(top: BorderSide(color: KameColors.line)),
                    ),
                    child: SafeArea(
                      top: false,
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(16, 10, 16, 14),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (call.isLive) ...[
                              Row(
                                children: [
                                  IconButton(
                                    key: const Key('live_call.attach_button'),
                                    tooltip: '파일 보내기',
                                    onPressed: _uploading ? null : _attachFile,
                                    icon: _uploading
                                        ? const SizedBox(
                                            width: 18,
                                            height: 18,
                                            child: CircularProgressIndicator(
                                              strokeWidth: 2,
                                              color: KameColors.shell,
                                            ),
                                          )
                                        : const Icon(Icons.attach_file),
                                  ),
                                  const SizedBox(width: 4),
                                  Expanded(
                                    child: TextField(
                                      key: const Key('live_call.text_input'),
                                      controller: _textController,
                                      textInputAction: TextInputAction.send,
                                      onSubmitted: (_) => _sendText(),
                                      decoration: const InputDecoration(
                                        hintText: '통화 중 메시지 입력…',
                                        isDense: true,
                                        contentPadding: EdgeInsets.symmetric(
                                          horizontal: 12,
                                          vertical: 10,
                                        ),
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 8),
                                  IconButton.filled(
                                    key: const Key(
                                      'live_call.send_text_button',
                                    ),
                                    tooltip: '전송',
                                    style: IconButton.styleFrom(
                                      backgroundColor: KameColors.deep,
                                      foregroundColor: Colors.white,
                                    ),
                                    icon: const Icon(Icons.send, size: 18),
                                    onPressed: _sendText,
                                  ),
                                ],
                              ),
                              const SizedBox(height: 14),
                            ],
                            Row(
                              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                              children: [
                                _ControlCircleButton(
                                  key: const Key('live_call.mute_button'),
                                  icon: call.muted ? Icons.mic_off : Icons.mic,
                                  label: call.muted ? '음소거 해제' : '음소거',
                                  active: call.muted,
                                  activeColor: KameColors.warn,
                                  onPressed: call.isActive
                                      ? () => call.toggleMute()
                                      : null,
                                ),
                                Semantics(
                                  button: true,
                                  label: call.isActive ? '통화 종료' : '통화 시작',
                                  child: Material(
                                    color: call.isActive
                                        ? KameColors.danger
                                        : KameColors.shell,
                                    shape: const CircleBorder(),
                                    child: InkWell(
                                      key: const Key('live_call.call_button'),
                                      customBorder: const CircleBorder(),
                                      onTap: _toggleCall,
                                      child: SizedBox(
                                        width: 66,
                                        height: 66,
                                        child: Icon(
                                          call.isActive
                                              ? Icons.call_end
                                              : Icons.call,
                                          color: call.isActive
                                              ? Colors.white
                                              : KameColors.onAccent,
                                          size: 30,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                _ControlCircleButton(
                                  key: const Key('live_call.speaker_button'),
                                  icon: call.hasOutputSelector
                                      ? Icons.speaker_group_outlined
                                      : call.speakerphone
                                      ? Icons.volume_up
                                      : Icons.phone_in_talk,
                                  label: call.hasOutputSelector
                                      ? '출력 기기'
                                      : call.speakerphone
                                      ? '스피커'
                                      : '수화기',
                                  active: call.hasOutputSelector
                                      ? call.outputId != 0
                                      : call.speakerphone,
                                  activeColor: KameColors.shell,
                                  onPressed:
                                      call.hasOutputSelector &&
                                          call.status != LiveCallStatus.live
                                      ? null
                                      : _chooseOutput,
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

class _AudioMixerSheet extends StatelessWidget {
  const _AudioMixerSheet({required this.liveCall, this.music});

  final LiveCallController liveCall;
  final MusicController? music;

  @override
  Widget build(BuildContext context) {
    final listenables = <Listenable>[liveCall, ?music];
    return ListenableBuilder(
      listenable: Listenable.merge(listenables),
      builder: (context, _) {
        final targetMusic = music;
        return SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 4, 20, 20),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text(
                  '음향 조절',
                  style: TextStyle(
                    color: KameColors.text,
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 14),
                _VolumeSliderRow(
                  label: '마이크',
                  value: liveCall.micVolume,
                  max: LiveCallController.maxAudioGain,
                  divisions: 40,
                  onChanged: liveCall.setMicVolume,
                ),
                _VolumeSliderRow(
                  label: 'AI 음성',
                  value: liveCall.voiceVolume,
                  max: LiveCallController.maxAudioGain,
                  divisions: 40,
                  onChanged: (v) => liveCall.setVoiceVolume(v),
                ),
                if (targetMusic != null) ...[
                  _VolumeSliderRow(
                    label: '음악',
                    value: targetMusic.volume,
                    max: 1.0,
                    divisions: 100,
                    onChanged: targetMusic.setVolume,
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      const SizedBox(
                        width: 58,
                        child: Text(
                          '덕킹 모드',
                          style: TextStyle(
                            color: KameColors.muted,
                            fontSize: 13,
                          ),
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
                          selected: {targetMusic.duckingMode},
                          onSelectionChanged: (selected) {
                            targetMusic.setDuckingMode(selected.first);
                          },
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 6),
                  const Text(
                    '스마트: AI 또는 내 목소리가 들릴 때 음악을 자동으로 줄입니다.',
                    style: TextStyle(color: KameColors.muted, fontSize: 11.5),
                  ),
                ],
              ],
            ),
          ),
        );
      },
    );
  }
}

class _VolumeSliderRow extends StatelessWidget {
  const _VolumeSliderRow({
    required this.label,
    required this.value,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  final String label;
  final double value;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final percent = (value * 100).round();
    return Row(
      children: [
        SizedBox(
          width: 58,
          child: Text(
            label,
            style: const TextStyle(color: KameColors.muted, fontSize: 13),
          ),
        ),
        Expanded(
          child: SliderTheme(
            data: SliderTheme.of(context).copyWith(
              activeTrackColor: KameColors.shell,
              inactiveTrackColor: KameColors.line,
              thumbColor: KameColors.shell,
            ),
            child: Slider(
              min: 0,
              max: max,
              divisions: divisions,
              value: value.clamp(0.0, max),
              onChanged: onChanged,
            ),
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
    );
  }
}

class _NoteRecordingBadge extends StatelessWidget {
  const _NoteRecordingBadge({this.target});

  final String? target;

  @override
  Widget build(BuildContext context) {
    return Container(
      key: const Key('live_call.note_recording'),
      padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 5),
      decoration: BoxDecoration(
        color: KameColors.danger.withValues(alpha: 0.16),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: KameColors.danger.withValues(alpha: 0.6)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const Icon(
            Icons.fiber_manual_record,
            size: 11,
            color: KameColors.danger,
          ),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              target == null ? 'MD 기록 중' : 'MD 기록 중 · $target',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                color: KameColors.danger,
                fontSize: 12,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _VoiceLevelMeter extends StatelessWidget {
  const _VoiceLevelMeter({
    required this.micLevel,
    required this.aiLevel,
    required this.active,
  });

  final double micLevel;
  final double aiLevel;
  final bool active;

  static const _weights = [0.55, 0.85, 1.0, 0.85, 0.55];

  @override
  Widget build(BuildContext context) {
    final aiSpeaking = aiLevel >= micLevel && aiLevel > 0.02;
    final level = active
        ? (aiSpeaking ? aiLevel : micLevel).clamp(0.0, 1.0)
        : 0.0;
    final barColor = !active
        ? KameColors.line
        : (aiSpeaking
              ? KameColors.shell
              : (level > 0.02 ? Colors.white : KameColors.offlineStroke));

    return SizedBox(
      height: 52,
      child: Row(
        mainAxisAlignment: MainAxisAlignment.center,
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          for (final weight in _weights)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 5),
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 90),
                curve: Curves.easeOut,
                width: 8,
                height: 10 + (38 * level * weight),
                decoration: BoxDecoration(
                  color: barColor,
                  borderRadius: BorderRadius.circular(5),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _ControlCircleButton extends StatelessWidget {
  const _ControlCircleButton({
    super.key,
    required this.icon,
    required this.label,
    required this.active,
    required this.activeColor,
    required this.onPressed,
  });

  final IconData icon;
  final String label;
  final bool active;
  final Color activeColor;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    final enabled = onPressed != null;
    final bg = active && enabled
        ? activeColor.withValues(alpha: 0.2)
        : KameColors.raised;
    final fg = !enabled
        ? KameColors.muted.withValues(alpha: 0.5)
        : (active ? activeColor : KameColors.text);

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Material(
          color: bg,
          shape: CircleBorder(
            side: BorderSide(
              color: active && enabled
                  ? activeColor.withValues(alpha: 0.6)
                  : KameColors.line,
            ),
          ),
          child: InkWell(
            customBorder: const CircleBorder(),
            onTap: onPressed,
            child: SizedBox(
              width: 50,
              height: 50,
              child: Icon(icon, color: fg, size: 22),
            ),
          ),
        ),
        const SizedBox(height: 5),
        SizedBox(
          width: 72,
          child: Text(
            label,
            textAlign: TextAlign.center,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: enabled
                  ? KameColors.muted
                  : KameColors.muted.withValues(alpha: 0.5),
              fontSize: 11,
            ),
          ),
        ),
      ],
    );
  }
}

class _TranscriptRow extends StatelessWidget {
  const _TranscriptRow({required this.entry});

  final LiveCallLogEntry entry;

  @override
  Widget build(BuildContext context) {
    if (entry.isTool) {
      final toolName = entry.toolName ?? '도구';
      final label = entry.role == 'call'
          ? '$toolName · ${entry.text}'
          : '$toolName: ${entry.text}';
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Center(
          child: Container(
            constraints: const BoxConstraints(maxWidth: 440),
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: BoxDecoration(
              color: KameColors.raised,
              borderRadius: BorderRadius.circular(12),
              border: Border.all(color: KameColors.line),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.bolt, size: 14, color: KameColors.shell),
                const SizedBox(width: 4),
                Flexible(
                  child: Text(
                    label,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.subtleText,
                      fontSize: 11.5,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      );
    }

    final isUser = entry.isUser;
    return Align(
      alignment: isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: Container(
        margin: const EdgeInsets.symmetric(vertical: 4),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
        constraints: const BoxConstraints(maxWidth: 420),
        decoration: BoxDecoration(
          color: isUser ? KameColors.deep : KameColors.raised,
          borderRadius: BorderRadius.circular(13),
          border: isUser ? null : Border.all(color: KameColors.line),
        ),
        child: Text(
          entry.text,
          style: TextStyle(
            color: isUser ? Colors.white : KameColors.text,
            fontSize: 13.5,
            height: 1.4,
          ),
        ),
      ),
    );
  }
}

/// Persistent compact banner shown inside `KameShellHome` while a live call is active.
class ActiveLiveCallMiniBar extends StatelessWidget {
  const ActiveLiveCallMiniBar({
    super.key,
    required this.liveCall,
    required this.onTap,
  });

  final LiveCallController liveCall;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final isLive = liveCall.isLive;
    final statusLabel = isLive
        ? '라이브 통화 · ${formatCallDuration(liveCall.elapsed)}'
        : '라이브 통화 연결 중…';

    return Material(
      key: const Key('app.live_call_minibar'),
      color: KameColors.raised,
      child: InkWell(
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          decoration: BoxDecoration(
            border: Border(
              top: BorderSide(color: KameColors.shell.withValues(alpha: 0.45)),
              bottom: const BorderSide(color: KameColors.line),
            ),
          ),
          child: Row(
            children: [
              KameStatusDot(
                online: true,
                size: 8,
                color: isLive ? KameColors.shell : KameColors.warn,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  statusLabel,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    color: KameColors.text,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                    fontFeatures: [FontFeature.tabularFigures()],
                  ),
                ),
              ),
              IconButton(
                key: const Key('app.live_call_minibar.mute'),
                visualDensity: VisualDensity.compact,
                tooltip: liveCall.muted ? '음소거 해제' : '음소거',
                icon: Icon(
                  liveCall.muted ? Icons.mic_off : Icons.mic,
                  size: 18,
                  color: liveCall.muted ? KameColors.warn : KameColors.text,
                ),
                onPressed: () => liveCall.toggleMute(),
              ),
              IconButton(
                key: const Key('app.live_call_minibar.end'),
                visualDensity: VisualDensity.compact,
                tooltip: '통화 종료',
                icon: const Icon(
                  Icons.call_end,
                  size: 18,
                  color: KameColors.danger,
                ),
                onPressed: () => liveCall.endCall(),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _CallHistorySheet extends StatefulWidget {
  const _CallHistorySheet({required this.liveCall});

  final LiveCallController liveCall;

  @override
  State<_CallHistorySheet> createState() => _CallHistorySheetState();
}

class _CallHistorySheetState extends State<_CallHistorySheet> {
  LiveCallDetail? _selectedDetail;
  bool _loadingDetail = false;
  String? _detailError;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.liveCall.loadCallHistory();
    });
  }

  Future<void> _openDetail(LiveCallSummary summary) async {
    setState(() {
      _loadingDetail = true;
      _detailError = null;
    });
    try {
      final detail = await widget.liveCall.loadCallDetail(summary.id);
      if (!mounted) return;
      setState(() => _selectedDetail = detail);
    } catch (e) {
      if (!mounted) return;
      setState(() => _detailError = e.toString());
    } finally {
      if (mounted) {
        setState(() => _loadingDetail = false);
      }
    }
  }

  Future<void> _confirmDelete(LiveCallSummary summary) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: KameColors.raised,
        title: const Text('통화 기록 삭제'),
        content: const Text('이 통화 기록을 삭제하시겠습니까?'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('취소'),
          ),
          TextButton(
            style: TextButton.styleFrom(foregroundColor: KameColors.danger),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('삭제'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      await widget.liveCall.deleteCall(summary.id);
      if (!mounted) return;
      if (_selectedDetail?.call.id == summary.id) {
        setState(() => _selectedDetail = null);
      }
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            '삭제 실패: $e',
            style: const TextStyle(color: KameColors.danger),
          ),
        ),
      );
    }
  }

  String _formatDate(String iso) {
    final dt = DateTime.tryParse(iso)?.toLocal();
    if (dt == null) return iso;
    final m = dt.month.toString().padLeft(2, '0');
    final d = dt.day.toString().padLeft(2, '0');
    final hh = dt.hour.toString().padLeft(2, '0');
    final mm = dt.minute.toString().padLeft(2, '0');
    return '$m/$d $hh:$mm';
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      child: SizedBox(
        height: MediaQuery.sizeOf(context).height * 0.72,
        child: ListenableBuilder(
          listenable: widget.liveCall,
          builder: (context, _) {
            final detail = _selectedDetail;
            return Column(
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 10, 8, 8),
                  child: Row(
                    children: [
                      if (detail != null)
                        IconButton(
                          tooltip: '목록으로',
                          icon: const Icon(Icons.arrow_back, size: 20),
                          onPressed: () =>
                              setState(() => _selectedDetail = null),
                        )
                      else
                        const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          detail != null ? detail.call.backendLabel : '통화 기록',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                            color: KameColors.text,
                            fontSize: 16,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      ),
                      if (detail != null)
                        IconButton(
                          tooltip: '삭제',
                          icon: const Icon(
                            Icons.delete_outline,
                            size: 20,
                            color: KameColors.danger,
                          ),
                          onPressed: () => _confirmDelete(detail.call),
                        ),
                      IconButton(
                        tooltip: '닫기',
                        icon: const Icon(Icons.close, size: 20),
                        onPressed: () => Navigator.of(context).pop(),
                      ),
                    ],
                  ),
                ),
                const Divider(height: 1, color: KameColors.line),
                Expanded(
                  child: _loadingDetail
                      ? const Center(
                          child: CircularProgressIndicator(
                            color: KameColors.shell,
                          ),
                        )
                      : detail != null
                      ? _buildDetailView(detail)
                      : _buildListView(),
                ),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _buildListView() {
    final call = widget.liveCall;
    if (call.loadingHistory && call.calls.isEmpty) {
      return const Center(
        child: CircularProgressIndicator(color: KameColors.shell),
      );
    }
    if (call.historyError != null && call.calls.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                call.historyError!,
                textAlign: TextAlign.center,
                style: const TextStyle(color: KameColors.danger, fontSize: 13),
              ),
              const SizedBox(height: 12),
              OutlinedButton(
                onPressed: call.loadCallHistory,
                child: const Text('다시 시도'),
              ),
            ],
          ),
        ),
      );
    }
    if (call.calls.isEmpty) {
      return const Center(
        child: Text(
          '저장된 통화 기록이 없습니다',
          style: TextStyle(color: KameColors.muted, fontSize: 13),
        ),
      );
    }

    return Column(
      children: [
        if (_detailError != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
            child: Text(
              _detailError!,
              style: const TextStyle(color: KameColors.danger, fontSize: 12),
            ),
          ),
        Expanded(
          child: ListView.builder(
            padding: const EdgeInsets.symmetric(vertical: 6),
            itemCount: call.calls.length,
            itemBuilder: (context, index) {
              final item = call.calls[index];
              final preview = (item.preview ?? '').trim();
              return ListTile(
                key: Key('live_call.history_item.${item.id}'),
                onTap: () => _openDetail(item),
                title: Row(
                  children: [
                    Expanded(
                      child: Text(
                        item.backendLabel,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          color: KameColors.text,
                          fontSize: 14,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    Text(
                      _formatDate(item.startedAt),
                      style: const TextStyle(
                        color: KameColors.muted,
                        fontSize: 11.5,
                      ),
                    ),
                  ],
                ),
                subtitle: Text(
                  preview.isNotEmpty
                      ? preview
                      : '항목 ${item.entryCount}개 · ${item.model}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(color: KameColors.muted, fontSize: 12),
                ),
                trailing: IconButton(
                  key: Key('live_call.history_delete.${item.id}'),
                  tooltip: '삭제',
                  icon: const Icon(
                    Icons.delete_outline,
                    size: 19,
                    color: KameColors.muted,
                  ),
                  onPressed: () => _confirmDelete(item),
                ),
              );
            },
          ),
        ),
      ],
    );
  }

  Widget _buildDetailView(LiveCallDetail detail) {
    if (detail.entries.isEmpty) {
      return const Center(
        child: Text(
          '기록된 내용이 없습니다',
          style: TextStyle(color: KameColors.muted, fontSize: 13),
        ),
      );
    }
    return ListView.builder(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 16),
      itemCount: detail.entries.length,
      itemBuilder: (context, index) {
        final e = detail.entries[index];
        return _TranscriptRow(
          entry: LiveCallLogEntry(
            kind: e.kind,
            role: e.role ?? 'assistant',
            toolName: e.toolName,
            text: e.text,
            createdAt: DateTime.tryParse(e.createdAt) ?? DateTime.now(),
          ),
        );
      },
    );
  }
}
