import 'package:flutter/material.dart';

import '../../theme/kame_theme.dart';

/// Shared empty / guidance card for disconnected server, Google account, or
/// missing OAuth scope states.
class GoogleGuidanceState extends StatelessWidget {
  const GoogleGuidanceState({
    super.key,
    required this.icon,
    required this.title,
    required this.message,
    this.actionLabel,
    this.onAction,
  });

  final IconData icon;
  final String title;
  final String message;
  final String? actionLabel;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: KameSectionCard(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 36, color: KameColors.shell),
              const SizedBox(height: 12),
              Text(
                title,
                textAlign: TextAlign.center,
                style: const TextStyle(
                  fontSize: 16,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 6),
              Text(
                message,
                textAlign: TextAlign.center,
                style: const TextStyle(
                  color: KameColors.muted,
                  fontSize: 13,
                ),
              ),
              if (actionLabel != null && onAction != null) ...[
                const SizedBox(height: 16),
                FilledButton(
                  onPressed: onAction,
                  child: Text(actionLabel!),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// Shared inline error banner with optional retry.
class GoogleErrorBanner extends StatelessWidget {
  const GoogleErrorBanner({
    super.key,
    required this.message,
    this.onRetry,
  });

  final String message;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      margin: const EdgeInsets.fromLTRB(16, 8, 16, 4),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
      decoration: BoxDecoration(
        color: KameColors.danger.withValues(alpha: 0.14),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(
          color: KameColors.danger.withValues(alpha: 0.45),
        ),
      ),
      child: Row(
        children: [
          const Icon(Icons.error_outline, size: 16, color: KameColors.danger),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              message,
              style: const TextStyle(color: KameColors.danger, fontSize: 12.5),
            ),
          ),
          if (onRetry != null)
            TextButton(
              style: TextButton.styleFrom(
                foregroundColor: KameColors.danger,
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                minimumSize: Size.zero,
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
              onPressed: onRetry,
              child: const Text('다시 시도', style: TextStyle(fontSize: 12)),
            ),
        ],
      ),
    );
  }
}

/// Formats `DateTime` as `YYYY-MM-DD`.
String formatIsoDate(DateTime dt) {
  final y = dt.year.toString().padLeft(4, '0');
  final m = dt.month.toString().padLeft(2, '0');
  final d = dt.day.toString().padLeft(2, '0');
  return '$y-$m-$d';
}

/// Formats an ISO date/time string concisely for mobile display.
String formatShortDateTime(String raw, {bool allDay = false}) {
  if (raw.isEmpty) return '';
  if (allDay) {
    return raw.length >= 10 ? raw.substring(0, 10) : raw;
  }
  final parsed = DateTime.tryParse(raw);
  if (parsed == null) return raw;
  final local = parsed.toLocal();
  final mo = local.month.toString().padLeft(2, '0');
  final da = local.day.toString().padLeft(2, '0');
  final hh = local.hour.toString().padLeft(2, '0');
  final mm = local.minute.toString().padLeft(2, '0');
  return '${local.year}-$mo-$da $hh:$mm';
}

/// Formats a byte count into a short readable label.
String formatBytes(int? bytes) {
  if (bytes == null || bytes < 0) return '';
  if (bytes < 1024) return '${bytes}B';
  if (bytes < 1024 * 1024) {
    return '${(bytes / 1024).toStringAsFixed(1)}KB';
  }
  if (bytes < 1024 * 1024 * 1024) {
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)}MB';
  }
  return '${(bytes / (1024 * 1024 * 1024)).toStringAsFixed(1)}GB';
}

/// Reusable confirmation dialog for destructive Google actions.
Future<bool> confirmGoogleAction(
  BuildContext context, {
  required String title,
  required String message,
  String confirmLabel = '확인',
}) async {
  final result = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      backgroundColor: KameColors.raised,
      title: Text(
        title,
        style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
      ),
      content: Text(
        message,
        style: const TextStyle(color: KameColors.subtleText, fontSize: 13.5),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: const Text('취소'),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: KameColors.danger,
            foregroundColor: KameColors.ink,
          ),
          onPressed: () => Navigator.of(ctx).pop(true),
          child: Text(confirmLabel),
        ),
      ],
    ),
  );
  return result == true;
}

final RegExp _aiDataWarning = RegExp(
  r'^\s*\(아래는 Google에서 가져온 데이터입니다[^\n]*\)[ \t]*(?:\r?\n|$)',
);

/// Removes the note for AIs that the server puts before Google data.
String stripAiWarning(String text) =>
    text.replaceFirst(_aiDataWarning, '').trim();

/// `Image/PNG; name=x` as `image/png`.
String baseMimeType(String mime) => mime.split(';').first.trim().toLowerCase();

const Set<String> _previewableImages = {
  'image/png',
  'image/jpeg',
  'image/gif',
  'image/webp',
  'image/bmp',
  'image/avif',
};

bool isPreviewableImageMime(String mime) =>
    _previewableImages.contains(baseMimeType(mime));

// ---- HTML mail ----

/// Removed with all they contain.
const Set<String> _droppedWithContent = {
  'script',
  'noscript',
  'iframe',
  'object',
  'applet',
  'frameset',
};

/// Only the tags are removed: these have no content, or it is to be kept.
const Set<String> _droppedTags = {'embed', 'frame', 'base', 'meta', 'form'};

const Set<String> _urlAttributes = {
  'href',
  'src',
  'action',
  'formaction',
  'xlink:href',
  'poster',
  'background',
};

String _codePoint(int? code) =>
    code != null && code > 0 && code <= 0x10ffff && (code & 0x1ff800) != 0xd800
    ? String.fromCharCode(code)
    : '';

String _decodeEntities(String value) => value
    .replaceAllMapped(
      RegExp(r'&#x([0-9a-f]+);?', caseSensitive: false),
      (m) => _codePoint(int.tryParse(m[1]!, radix: 16)),
    )
    .replaceAllMapped(
      RegExp(r'&#(\d+);?'),
      (m) => _codePoint(int.tryParse(m[1]!)),
    )
    .replaceAll(RegExp('&colon;', caseSensitive: false), ':')
    .replaceAll(RegExp('&(?:tab|newline);', caseSensitive: false), '');

bool _isUnsafeUrl(String value) {
  // Browsers skip white space and control characters in a scheme.
  final url = _decodeEntities(
    value,
  ).replaceAll(RegExp(r'[\u0000-\u0020\u007f-\u00a0]'), '').toLowerCase();
  return url.startsWith('javascript:') ||
      url.startsWith('vbscript:') ||
      (url.startsWith('data:') && !url.startsWith('data:image/'));
}

bool _isUnsafeAttribute(String name, String value) =>
    name.startsWith('on') ||
    name == 'target' ||
    (_urlAttributes.contains(name) && _isUnsafeUrl(value));

/// The styles and the content of an HTML mail without what could run or
/// navigate. It is still only to be shown with JavaScript disabled.
///
/// Every tag is read like a browser does and written anew with `<` and quotes
/// escaped in its attributes, so that broken markup cannot hide another tag.
String sanitizeMailHtml(String html) {
  final out = StringBuffer();
  final tagName = RegExp(r'[^\s/>]+');
  final space = RegExp(r'[\s/]*');
  final attributeName = RegExp(r'=?[^\s/>=]*');
  final equals = RegExp(r'\s*=\s*');
  final unquoted = RegExp(r'[^\s>]*');
  final letter = RegExp('[a-zA-Z]');

  int after(String mark, int from) {
    final at = html.indexOf(mark, from);
    return at < 0 ? html.length : at + mark.length;
  }

  var i = 0;
  while (i < html.length) {
    final open = html.indexOf('<', i);
    if (open < 0) {
      out.write(html.substring(i));
      break;
    }
    out.write(html.substring(i, open));

    if (html.startsWith('<!--', open)) {
      // From the dashes of the start, as `<!-->` is a whole comment.
      i = after('-->', open + 2);
      continue;
    }
    final closing = html.startsWith('</', open);
    final nameAt = open + (closing ? 2 : 1);
    if (!html.startsWith(letter, nameAt)) {
      if (closing || html.startsWith(RegExp('[!?]'), nameAt)) {
        i = after('>', nameAt);
      } else {
        out.write('&lt;');
        i = nameAt;
      }
      continue;
    }

    final nameMatch = tagName.matchAsPrefix(html, nameAt)!;
    // A `<` within a name would start a tag for a less strict reader.
    final name = nameMatch[0]!.toLowerCase();
    final attributes = StringBuffer();
    i = nameMatch.end;
    while (true) {
      i = space.matchAsPrefix(html, i)!.end;
      if (i >= html.length || html[i] == '>') break;
      final attribute = attributeName.matchAsPrefix(html, i)!;
      final key = attribute[0]!.toLowerCase();
      i = attribute.end;
      String? value;
      final assign = equals.matchAsPrefix(html, i);
      if (assign != null) {
        i = assign.end;
        final quote = i < html.length ? html[i] : '';
        if (quote == '"' || quote == "'") {
          final end = html.indexOf(quote, i + 1);
          value = html.substring(i + 1, end < 0 ? html.length : end);
          i = end < 0 ? html.length : end + 1;
        } else {
          final match = unquoted.matchAsPrefix(html, i)!;
          value = match[0]!;
          i = match.end;
        }
      }
      if (key.contains(RegExp('[<"\'=]')) ||
          _isUnsafeAttribute(key, value ?? '')) {
        continue;
      }
      attributes.write(' $key');
      if (value != null) {
        final escaped = value
            .replaceAll('"', '&quot;')
            .replaceAll('<', '&lt;')
            .replaceAll('>', '&gt;');
        attributes.write('="$escaped"');
      }
    }
    // A tag that never ends is not one.
    if (i >= html.length) break;
    i++;

    if (name.contains('<') || _droppedTags.contains(name)) continue;
    if (_droppedWithContent.contains(name)) {
      if (closing) continue;
      final end = RegExp(
        '</$name(?=[\\s/>])[^>]*>',
        caseSensitive: false,
      ).allMatches(html, i).firstOrNull;
      if (end != null) {
        i = end.end;
      } else if (name == 'script' || name == 'iframe') {
        break;
      }
      continue;
    }
    if (closing) {
      out.write('</$name>');
      continue;
    }
    out.write('<$name$attributes>');
    if (name == 'style') {
      final end = html.toLowerCase().indexOf('</style', i);
      final css = html.substring(i, end < 0 ? html.length : end);
      out.write(css.replaceAll('<!--', '').replaceAll('<', r'\3c '));
      if (end < 0) {
        out.write('</style>');
        break;
      }
      i = end;
    }
  }
  return out.toString();
}

final RegExp _cidReference = RegExp(
  r'''\bcid:((?:(?!&quot;|&#34;|&#39;|&apos;)[^\s"'<>)])+)''',
  caseSensitive: false,
);

String _cidKey(String raw) {
  var id = raw.trim().replaceAll('&amp;', '&');
  try {
    id = Uri.decodeComponent(id);
  } catch (_) {
    // Not percent-encoded.
  }
  return id.replaceAll(RegExp(r'^<|>$'), '').toLowerCase();
}

/// The `Content-ID`s, in the form of [normalizeContentId], that a page uses.
Set<String> referencedContentIds(String html) => {
  for (final m in _cidReference.allMatches(html)) _cidKey(m[1]!),
};

String normalizeContentId(String contentId) => _cidKey(contentId);

/// Puts `data:` URLs, by normalized `Content-ID`, in place of `cid:` ones.
String replaceContentIds(String html, Map<String, String> dataUrls) =>
    html.replaceAllMapped(
      _cidReference,
      (m) => dataUrls[_cidKey(m[1]!)] ?? m[0]!,
    );

/// A light page that fits the screen, around sanitized HTML.
String wrapMailHtml(String sanitized) =>
    '''
<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<style>
:root { color-scheme: light; }
body {
  margin: 0;
  padding: 14px;
  background: #ffffff;
  color: #1f2328;
  font: 15px/1.5 -apple-system, Roboto, sans-serif;
  overflow-wrap: break-word;
}
img { max-width: 100%; height: auto; }
pre { white-space: pre-wrap; }
</style>
</head>
<body>
$sanitized
</body>
</html>
''';

/// The readable text of an HTML mail, for where no web view can show it.
String mailHtmlToText(String html) =>
    sanitizeMailHtml(html)
        .replaceAll(
          RegExp(
            r'<(style|title)\b[^>]*>.*?</\1>',
            caseSensitive: false,
            dotAll: true,
          ),
          '',
        )
        .replaceAll(RegExp(r'\s+'), ' ')
        .replaceAll(
          RegExp(r'<br\b[^>]*>|</(?:p|div|tr|li|h[1-6]|table|blockquote)>'),
          '\n',
        )
        .replaceAll(RegExp('<[^>]*>'), '')
        .replaceAll(RegExp('&nbsp;', caseSensitive: false), ' ')
        .replaceAll('&lt;', '<')
        .replaceAll('&gt;', '>')
        .replaceAll('&quot;', '"')
        .replaceAllMapped(
          RegExp(r'&#x?[0-9a-fA-F]+;'),
          (m) => _decodeEntities(m[0]!),
        )
        .replaceAll('&amp;', '&')
        .replaceAll(RegExp(r' *\n *'), '\n')
        .replaceAll(RegExp(r'\n{3,}'), '\n\n')
        .trim();
