import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:webview_flutter/webview_flutter.dart';

import '../../models/models.dart';
import '../../services/kame_api.dart';
import '../../state/app_controller.dart';
import '../../theme/kame_theme.dart';
import 'google_common.dart';
import 'google_files.dart';

const int _maxInlineImages = 10;

Future<MediaPayload> _downloadAttachment(
  AppController controller,
  String mailId,
  MailAttachment attachment,
) async {
  final api = controller.api;
  if (api == null) throw const ApiException('연결된 서버가 없습니다.');
  return api.downloadMailAttachment(
    mailId,
    attachment.id,
    mimeType: attachment.mimeType,
  );
}

String _attachmentName(MailAttachment attachment) =>
    attachment.filename.isEmpty ? '이름 없는 첨부파일' : attachment.filename;

class MailReaderScreen extends StatefulWidget {
  const MailReaderScreen({
    super.key,
    required this.controller,
    required this.summary,
  });

  final AppController controller;
  final MailMessage summary;

  @override
  State<MailReaderScreen> createState() => _MailReaderScreenState();
}

class _MailReaderScreenState extends State<MailReaderScreen> {
  MailMessage? _full;
  String? _html;
  WebViewController? _web;
  bool _showHtml = true;
  bool _loading = true;
  String? _error;
  String? _busyAttachment;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final reply = await widget.controller.googleAction({
        'action': 'read_mail',
        'id': widget.summary.id,
      });
      final mail = reply.mails.isNotEmpty ? reply.mails.first : widget.summary;
      String? html;
      WebViewController? web;
      if (mail.htmlBody?.trim().isNotEmpty ?? false) {
        html = await _withInlineImages(mail, sanitizeMailHtml(mail.htmlBody!));
        if (!mounted) return;
        web = await _createWebView(wrapMailHtml(html));
      }
      if (!mounted) return;
      setState(() {
        _full = mail;
        _html = html;
        _web = web;
      });
    } catch (e) {
      if (mounted) setState(() => _error = googleErrorText(e));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  /// The server puts most images in the page. This fetches those it left out.
  Future<String> _withInlineImages(MailMessage mail, String html) async {
    final wanted = referencedContentIds(html);
    if (wanted.isEmpty) return html;
    final images = mail.attachmentItems
        .where(
          (a) =>
              a.inline &&
              a.contentId != null &&
              isPreviewableImageMime(a.mimeType) &&
              wanted.contains(normalizeContentId(a.contentId!)),
        )
        .take(_maxInlineImages);
    final dataUrls = <String, String>{};
    await Future.wait(
      images.map((image) async {
        try {
          final media = await _downloadAttachment(
            widget.controller,
            mail.id,
            image,
          );
          dataUrls[normalizeContentId(image.contentId!)] =
              'data:${baseMimeType(image.mimeType)};base64,'
              '${base64Encode(media.bytes)}';
        } catch (_) {
          // The rest of the mail can be read without it.
        }
      }),
    );
    return replaceContentIds(html, dataUrls);
  }

  /// `null` where there is no web view, as in widget tests.
  Future<WebViewController?> _createWebView(String page) async {
    if (WebViewPlatform.instance == null) return null;
    final web = WebViewController();
    await web.setJavaScriptMode(JavaScriptMode.disabled);
    await web.setBackgroundColor(Colors.white);
    await web.setNavigationDelegate(
      NavigationDelegate(
        onNavigationRequest: (request) {
          // On iOS the page itself and its anchors are at `about:blank`.
          if (request.url.startsWith('about:blank')) {
            return NavigationDecision.navigate;
          }
          unawaited(openExternally(request.url));
          return NavigationDecision.prevent;
        },
      ),
    );
    await web.loadHtmlString(page);
    return web;
  }

  Future<void> _openAttachment(MailAttachment attachment, Rect? origin) async {
    final mailId = _full!.id;
    if (isPreviewableImageMime(attachment.mimeType)) {
      await Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => _AttachmentImageScreen(
            controller: widget.controller,
            mailId: mailId,
            attachment: attachment,
          ),
        ),
      );
      return;
    }
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _busyAttachment = attachment.id);
    try {
      final media = await _downloadAttachment(
        widget.controller,
        mailId,
        attachment,
      );
      if (!mounted) return;
      await shareGoogleFile(
        media,
        name: _attachmentName(attachment),
        mimeType: attachment.mimeType,
        origin: origin,
      );
    } catch (e) {
      showGoogleError(messenger, '첨부파일 다운로드 실패: ${googleErrorText(e)}');
    } finally {
      if (mounted) setState(() => _busyAttachment = null);
    }
  }

  @override
  Widget build(BuildContext context) {
    final mail = _full ?? widget.summary;
    final hasHtml = _html != null;
    return Scaffold(
      appBar: AppBar(
        title: const Text('메일', style: googleScreenTitleStyle),
        actions: [
          if (hasHtml)
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: SegmentedButton<bool>(
                key: const Key('google.mail.reader.mode'),
                showSelectedIcon: false,
                style: const ButtonStyle(
                  visualDensity: VisualDensity.compact,
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  textStyle: WidgetStatePropertyAll(TextStyle(fontSize: 12)),
                ),
                segments: const [
                  ButtonSegment(value: true, label: Text('HTML')),
                  ButtonSegment(value: false, label: Text('텍스트')),
                ],
                selected: {_showHtml},
                onSelectionChanged: (value) =>
                    setState(() => _showHtml = value.first),
              ),
            ),
        ],
      ),
      body: SafeArea(
        top: false,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _buildHeader(mail),
            const Divider(height: 1, color: KameColors.line),
            Expanded(child: _buildContent(mail)),
            if (_full != null) _buildAttachments(mail),
          ],
        ),
      ),
    );
  }

  Widget _buildHeader(MailMessage mail) {
    const detail = TextStyle(color: KameColors.muted, fontSize: 12);
    return Padding(
      padding: const EdgeInsets.fromLTRB(18, 4, 18, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            mail.subject.isEmpty ? '(제목 없음)' : mail.subject,
            maxLines: 3,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(
              fontSize: 17,
              fontWeight: FontWeight.w700,
              height: 1.3,
            ),
          ),
          const SizedBox(height: 6),
          Text(
            '보낸사람: ${mail.from}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 12.5),
          ),
          if (mail.to?.isNotEmpty ?? false)
            Text(
              '받는사람: ${mail.to}',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: detail,
            ),
          if (mail.date.isNotEmpty)
            Text(formatShortDateTime(mail.date), style: detail),
        ],
      ),
    );
  }

  Widget _buildContent(MailMessage mail) {
    if (_loading) {
      return const Center(
        child: CircularProgressIndicator(color: KameColors.shell),
      );
    }
    if (_error != null) {
      return Align(
        alignment: Alignment.topCenter,
        child: GoogleErrorBanner(
          message: '메일 본문을 불러오지 못했습니다: $_error',
          onRetry: _load,
        ),
      );
    }
    final html = _html;
    if (html != null && _showHtml) {
      final web = _web;
      if (web != null) return WebViewWidget(controller: web);
      return _buildText(
        mailHtmlToText(html),
        key: const Key('google.mail.reader.html_fallback'),
        light: true,
      );
    }
    final body = mail.body?.trim() ?? '';
    return _buildText(
      body.isNotEmpty
          ? body
          : html != null
          ? mailHtmlToText(html)
          : mail.snippet,
    );
  }

  Widget _buildText(String text, {Key? key, bool light = false}) {
    return ColoredBox(
      key: key,
      color: light ? Colors.white : KameColors.ink,
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(18, 14, 18, 24),
        child: SelectableText(
          text.isEmpty ? '(본문 없음)' : text,
          style: TextStyle(
            color: light ? const Color(0xFF1F2328) : KameColors.text,
            fontSize: 14,
            height: 1.5,
          ),
        ),
      ),
    );
  }

  Widget _buildAttachments(MailMessage mail) {
    // Only an image can be seen within the page: some mail apps also mark
    // documents as inline.
    final items = mail.attachmentItems
        .where(
          (a) =>
              !a.inline ||
              _html == null ||
              !isPreviewableImageMime(a.mimeType),
        )
        .toList();
    // Servers before attachments could be downloaded only send the names.
    final names = mail.attachmentItems.isEmpty
        ? mail.attachments
        : const <String>[];
    if (items.isEmpty && names.isEmpty) return const SizedBox.shrink();
    return Container(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * 0.25,
      ),
      decoration: const BoxDecoration(
        color: KameColors.panel,
        border: Border(top: BorderSide(color: KameColors.line)),
      ),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 10, 16, 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '첨부파일 ${items.length + names.length}개',
              style: const TextStyle(
                color: KameColors.muted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 6),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final item in items)
                  Builder(
                    builder: (context) => ActionChip(
                      key: Key('google.mail.attachment.${item.id}'),
                      onPressed: _busyAttachment != null
                          ? null
                          : () => _openAttachment(item, shareOrigin(context)),
                      avatar: _busyAttachment == item.id
                          ? const CircularProgressIndicator(
                              strokeWidth: 2,
                              color: KameColors.shell,
                            )
                          : Icon(
                              isPreviewableImageMime(item.mimeType)
                                  ? Icons.image_outlined
                                  : Icons.download_outlined,
                              size: 16,
                              color: KameColors.shell,
                            ),
                      label: Text(
                        [
                          _attachmentName(item),
                          if (item.size != null) formatBytes(item.size),
                        ].join(' · '),
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 12),
                      ),
                      backgroundColor: KameColors.raised,
                      side: const BorderSide(color: KameColors.line),
                    ),
                  ),
                for (final name in names)
                  Chip(
                    avatar: const Icon(
                      Icons.attach_file,
                      size: 15,
                      color: KameColors.shell,
                    ),
                    label: Text(name, style: const TextStyle(fontSize: 12)),
                    backgroundColor: KameColors.raised,
                    side: const BorderSide(color: KameColors.line),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _AttachmentImageScreen extends StatefulWidget {
  const _AttachmentImageScreen({
    required this.controller,
    required this.mailId,
    required this.attachment,
  });

  final AppController controller;
  final String mailId;
  final MailAttachment attachment;

  @override
  State<_AttachmentImageScreen> createState() => _AttachmentImageScreenState();
}

class _AttachmentImageScreenState extends State<_AttachmentImageScreen> {
  MediaPayload? _media;
  String? _error;
  bool _sharing = false;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    setState(() => _error = null);
    try {
      final media = await _downloadAttachment(
        widget.controller,
        widget.mailId,
        widget.attachment,
      );
      if (mounted) setState(() => _media = media);
    } catch (e) {
      if (mounted) setState(() => _error = googleErrorText(e));
    }
  }

  Future<void> _share(Rect? origin) async {
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _sharing = true);
    try {
      await shareGoogleFile(
        _media!,
        name: _attachmentName(widget.attachment),
        mimeType: widget.attachment.mimeType,
        origin: origin,
      );
    } catch (e) {
      showGoogleError(messenger, '공유 실패: ${googleErrorText(e)}');
    } finally {
      if (mounted) setState(() => _sharing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final media = _media;
    return Scaffold(
      appBar: AppBar(
        title: Text(
          _attachmentName(widget.attachment),
          overflow: TextOverflow.ellipsis,
          style: googleScreenTitleStyle,
        ),
        actions: [
          if (media != null)
            GoogleShareButton(
              key: const Key('google.mail.attachment.share'),
              busy: _sharing,
              onShare: _share,
            ),
        ],
      ),
      body: _error != null
          ? Align(
              alignment: Alignment.topCenter,
              child: GoogleErrorBanner(message: _error!, onRetry: _load),
            )
          : media == null
          ? const Center(
              child: CircularProgressIndicator(color: KameColors.shell),
            )
          : ZoomableImage(payload: media),
    );
  }
}
