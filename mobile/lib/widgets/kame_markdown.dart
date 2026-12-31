import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../theme/kame_theme.dart';

/// Lightweight custom Markdown renderer tailored for assistant chat bubbles.
///
/// Supports fenced code blocks (with language tag and copy button), inline code,
/// headings (`#`–`######`), bold/italic/bold-italic, and bullet/numbered lists.
class KameMarkdown extends StatelessWidget {
  const KameMarkdown({
    super.key,
    required this.data,
    this.textStyle,
  });

  final String data;
  final TextStyle? textStyle;

  @override
  Widget build(BuildContext context) {
    final baseStyle = textStyle ??
        const TextStyle(
          color: KameColors.text,
          fontSize: 14,
          height: 1.45,
        );
    final blocks = _parseBlocks(data);
    if (blocks.isEmpty) {
      return SelectableText(data, style: baseStyle);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (var i = 0; i < blocks.length; i++) ...[
          if (i > 0) const SizedBox(height: 6),
          _buildBlock(context, blocks[i], baseStyle),
        ],
      ],
    );
  }

  Widget _buildBlock(
    BuildContext context,
    _MdBlock block,
    TextStyle baseStyle,
  ) {
    return switch (block) {
      _CodeBlock(:final language, :final code) => _CodeBlockCard(
        language: language,
        code: code,
      ),
      _HeadingBlock(:final level, :final text) => SelectableText.rich(
        TextSpan(
          children: _parseInlineSpans(
            text,
            baseStyle.copyWith(
              fontSize: _headingSize(level),
              fontWeight: FontWeight.w700,
              height: 1.3,
              color: KameColors.text,
            ),
          ),
        ),
      ),
      _ListItemBlock(:final marker, :final text) => Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(right: 6),
            child: Text(
              marker,
              style: baseStyle.copyWith(
                color: KameColors.shell,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          Expanded(
            child: SelectableText.rich(
              TextSpan(children: _parseInlineSpans(text, baseStyle)),
            ),
          ),
        ],
      ),
      _ParagraphBlock(:final text) => SelectableText.rich(
        TextSpan(children: _parseInlineSpans(text, baseStyle)),
      ),
    };
  }

  double _headingSize(int level) => switch (level) {
    1 => 19,
    2 => 17,
    3 => 15.5,
    _ => 14.5,
  };
}

class _CodeBlockCard extends StatelessWidget {
  const _CodeBlockCard({required this.language, required this.code});

  final String language;
  final String code;

  Future<void> _copy(BuildContext context) async {
    await Clipboard.setData(ClipboardData(text: code));
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('코드를 복사했습니다.'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final label = language.isNotEmpty ? language : 'code';
    return Container(
      width: double.infinity,
      decoration: BoxDecoration(
        color: KameColors.ink,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: KameColors.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: const BoxDecoration(
              color: KameColors.panel,
              borderRadius: BorderRadius.vertical(top: Radius.circular(9)),
              border: Border(bottom: BorderSide(color: KameColors.line)),
            ),
            child: Row(
              children: [
                Flexible(
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: KameColors.muted,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                      fontFamily: 'monospace',
                    ),
                  ),
                ),
                const Spacer(),
                const SizedBox(width: 8),
                InkWell(
                  key: const Key('markdown.code.copy'),
                  borderRadius: BorderRadius.circular(6),
                  onTap: () => _copy(context),
                  child: const Padding(
                    padding: EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(
                          Icons.copy_rounded,
                          size: 13,
                          color: KameColors.subtleText,
                        ),
                        SizedBox(width: 4),
                        Text(
                          '복사',
                          style: TextStyle(
                            color: KameColors.subtleText,
                            fontSize: 11,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            child: SelectableText(
              code,
              style: const TextStyle(
                color: KameColors.text,
                fontSize: 12.5,
                height: 1.45,
                fontFamily: 'monospace',
              ),
            ),
          ),
        ],
      ),
    );
  }
}

sealed class _MdBlock {
  const _MdBlock();
}

class _CodeBlock extends _MdBlock {
  const _CodeBlock({required this.language, required this.code});
  final String language;
  final String code;
}

class _HeadingBlock extends _MdBlock {
  const _HeadingBlock({required this.level, required this.text});
  final int level;
  final String text;
}

class _ListItemBlock extends _MdBlock {
  const _ListItemBlock({required this.marker, required this.text});
  final String marker;
  final String text;
}

class _ParagraphBlock extends _MdBlock {
  const _ParagraphBlock({required this.text});
  final String text;
}

final _fenceOpenRe = RegExp(r'^```([^\s`]*)\s*$');
final _headingRe = RegExp(r'^(#{1,6})\s+(.*)$');
final _bulletRe = RegExp(r'^\s*[-*•]\s+(.*)$');
final _orderedRe = RegExp(r'^\s*(\d+\.)\s+(.*)$');

List<_MdBlock> _parseBlocks(String input) {
  final lines = input.replaceAll('\r\n', '\n').split('\n');
  final blocks = <_MdBlock>[];
  final paragraph = <String>[];

  void flushParagraph() {
    if (paragraph.isEmpty) return;
    blocks.add(_ParagraphBlock(text: paragraph.join('\n')));
    paragraph.clear();
  }

  var i = 0;
  while (i < lines.length) {
    final line = lines[i];

    final fenceMatch = _fenceOpenRe.firstMatch(line.trim());
    if (fenceMatch != null) {
      flushParagraph();
      final language = fenceMatch.group(1) ?? '';
      final codeLines = <String>[];
      i++;
      while (i < lines.length && lines[i].trim() != '```') {
        codeLines.add(lines[i]);
        i++;
      }
      if (i < lines.length && lines[i].trim() == '```') {
        i++;
      }
      blocks.add(_CodeBlock(language: language, code: codeLines.join('\n')));
      continue;
    }

    if (line.trim().isEmpty) {
      flushParagraph();
      i++;
      continue;
    }

    final headingMatch = _headingRe.firstMatch(line);
    if (headingMatch != null) {
      flushParagraph();
      blocks.add(
        _HeadingBlock(
          level: headingMatch.group(1)!.length,
          text: headingMatch.group(2)!.trim(),
        ),
      );
      i++;
      continue;
    }

    final bulletMatch = _bulletRe.firstMatch(line);
    if (bulletMatch != null) {
      flushParagraph();
      blocks.add(_ListItemBlock(marker: '•', text: bulletMatch.group(1)!));
      i++;
      continue;
    }

    final orderedMatch = _orderedRe.firstMatch(line);
    if (orderedMatch != null) {
      flushParagraph();
      blocks.add(
        _ListItemBlock(
          marker: orderedMatch.group(1)!,
          text: orderedMatch.group(2)!,
        ),
      );
      i++;
      continue;
    }

    paragraph.add(line);
    i++;
  }

  flushParagraph();
  return blocks;
}

final _inlineTokenRe = RegExp(
  r'`([^`\n]+)`'
  r'|\*\*\*([^\n]+?)\*\*\*'
  r'|\*\*([^\n]+?)\*\*'
  r'|__([^\n]+?)__'
  r'|\*([^\s*](?:[^\n*]*[^\s*])?)\*'
  r'|(?<!\w)_([^\s_](?:[^\n_]*[^\s_])?)_(?!\w)',
);

List<InlineSpan> _parseInlineSpans(String text, TextStyle baseStyle) {
  final spans = <InlineSpan>[];
  var cursor = 0;

  for (final match in _inlineTokenRe.allMatches(text)) {
    if (match.start > cursor) {
      spans.add(
        TextSpan(text: text.substring(cursor, match.start), style: baseStyle),
      );
    }

    final code = match.group(1);
    final boldItalic = match.group(2);
    final bold = match.group(3) ?? match.group(4);
    final italic = match.group(5) ?? match.group(6);

    if (code != null) {
      spans.add(
        TextSpan(
          text: code,
          style: baseStyle.copyWith(
            fontFamily: 'monospace',
            fontSize: (baseStyle.fontSize ?? 14) - 1,
            color: KameColors.shell,
            backgroundColor: KameColors.ink,
          ),
        ),
      );
    } else if (boldItalic != null) {
      spans.add(
        TextSpan(
          text: boldItalic,
          style: baseStyle.copyWith(
            fontWeight: FontWeight.w700,
            fontStyle: FontStyle.italic,
          ),
        ),
      );
    } else if (bold != null) {
      spans.add(
        TextSpan(
          text: bold,
          style: baseStyle.copyWith(fontWeight: FontWeight.w700),
        ),
      );
    } else if (italic != null) {
      spans.add(
        TextSpan(
          text: italic,
          style: baseStyle.copyWith(fontStyle: FontStyle.italic),
        ),
      );
    }
    cursor = match.end;
  }

  if (cursor < text.length) {
    spans.add(TextSpan(text: text.substring(cursor), style: baseStyle));
  }
  return spans;
}
