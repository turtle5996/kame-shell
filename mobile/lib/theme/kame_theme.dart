import 'package:flutter/material.dart';

/// Color tokens matching the kame-shell mobile UI design.
abstract final class KameColors {
  static const Color ink = Color(0xFF090C0D);
  static const Color panel = Color(0xFF0D1213);
  static const Color raised = Color(0xFF131A1A);
  static const Color line = Color(0xFF1E2927);
  static const Color text = Color(0xFFD9E4DF);
  static const Color muted = Color(0xFF84968F);
  static const Color shell = Color(0xFF4DB08C);
  static const Color deep = Color(0xFF1C5F49);
  static const Color danger = Color(0xFFF08A7C);
  static const Color warn = Color(0xFFD9B26A);
  static const Color offlineStroke = Color(0xFF5B6A65);
  static const Color onAccent = Color(0xFF04110C);
  static const Color subtleText = Color(0xFFA9B8B2);
}

ThemeData buildKameTheme() {
  const colorScheme = ColorScheme.dark(
    primary: KameColors.shell,
    onPrimary: KameColors.onAccent,
    primaryContainer: KameColors.deep,
    onPrimaryContainer: Colors.white,
    secondary: KameColors.deep,
    onSecondary: Colors.white,
    surface: KameColors.ink,
    onSurface: KameColors.text,
    surfaceContainerLowest: KameColors.ink,
    surfaceContainerLow: KameColors.panel,
    surfaceContainer: KameColors.raised,
    surfaceContainerHigh: KameColors.raised,
    surfaceContainerHighest: KameColors.line,
    error: KameColors.danger,
    onError: KameColors.ink,
    outline: KameColors.line,
    outlineVariant: KameColors.line,
  );

  return ThemeData(
    useMaterial3: true,
    brightness: Brightness.dark,
    colorScheme: colorScheme,
    scaffoldBackgroundColor: KameColors.ink,
    canvasColor: KameColors.panel,
    dividerColor: KameColors.line,
    appBarTheme: const AppBarTheme(
      backgroundColor: KameColors.ink,
      foregroundColor: KameColors.text,
      elevation: 0,
      scrolledUnderElevation: 0,
      surfaceTintColor: Colors.transparent,
      titleTextStyle: TextStyle(
        color: KameColors.text,
        fontSize: 22,
        fontWeight: FontWeight.w700,
        letterSpacing: -0.3,
      ),
    ),
    cardTheme: CardThemeData(
      color: KameColors.raised,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(13)),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: KameColors.panel,
      hintStyle: const TextStyle(color: KameColors.muted, fontSize: 13),
      labelStyle: const TextStyle(color: KameColors.muted, fontSize: 13),
      contentPadding: const EdgeInsets.symmetric(horizontal: 13, vertical: 11),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(10),
        borderSide: const BorderSide(color: KameColors.line),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(10),
        borderSide: const BorderSide(color: KameColors.line),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(10),
        borderSide: const BorderSide(color: KameColors.shell, width: 1.4),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: KameColors.deep,
        foregroundColor: Colors.white,
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        textStyle: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(9)),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        backgroundColor: KameColors.line,
        foregroundColor: KameColors.text,
        side: BorderSide.none,
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        textStyle: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(9)),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        foregroundColor: KameColors.shell,
        textStyle: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
      ),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.all(Colors.white),
      trackColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) return KameColors.shell;
        return const Color(0xFF33413D);
      }),
      trackOutlineColor: WidgetStateProperty.all(Colors.transparent),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: KameColors.raised,
      contentTextStyle: const TextStyle(color: KameColors.text, fontSize: 13),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10),
        side: const BorderSide(color: KameColors.line),
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: KameColors.panel,
      indicatorColor: KameColors.deep,
      height: 58,
      labelTextStyle: WidgetStateProperty.resolveWith((states) {
        final selected = states.contains(WidgetState.selected);
        return TextStyle(
          fontSize: 11,
          fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
          color: selected ? KameColors.shell : KameColors.muted,
        );
      }),
      iconTheme: WidgetStateProperty.resolveWith((states) {
        final selected = states.contains(WidgetState.selected);
        return IconThemeData(
          size: 21,
          color: selected ? Colors.white : KameColors.muted,
        );
      }),
    ),
    navigationRailTheme: const NavigationRailThemeData(
      backgroundColor: KameColors.panel,
      indicatorColor: KameColors.deep,
      selectedIconTheme: IconThemeData(color: Colors.white, size: 22),
      unselectedIconTheme: IconThemeData(color: KameColors.muted, size: 22),
      selectedLabelTextStyle: TextStyle(
        fontSize: 11.5,
        fontWeight: FontWeight.w600,
        color: KameColors.shell,
      ),
      unselectedLabelTextStyle: TextStyle(
        fontSize: 11.5,
        fontWeight: FontWeight.w400,
        color: KameColors.muted,
      ),
    ),
    bottomSheetTheme: const BottomSheetThemeData(
      backgroundColor: KameColors.panel,
      constraints: BoxConstraints(maxWidth: 560),
    ),
    textTheme: const TextTheme(
      bodyMedium: TextStyle(color: KameColors.text, fontSize: 14, height: 1.4),
      bodySmall: TextStyle(color: KameColors.muted, fontSize: 12, height: 1.35),
      titleMedium: TextStyle(
        color: KameColors.text,
        fontSize: 15,
        fontWeight: FontWeight.w600,
      ),
    ),
  );
}

/// Returns the semantic color for a remaining-percent value.
Color kameQuotaColor(double remainingPercent) {
  if (remainingPercent < 20) return KameColors.danger;
  if (remainingPercent < 40) return KameColors.warn;
  return KameColors.shell;
}

/// Rounded section card matching the `.bx` style in the mockup.
class KameSectionCard extends StatelessWidget {
  const KameSectionCard({
    super.key,
    required this.child,
    this.padding = const EdgeInsets.all(13),
    this.margin,
  });

  final Widget child;
  final EdgeInsetsGeometry padding;
  final EdgeInsetsGeometry? margin;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      margin: margin,
      padding: padding,
      decoration: BoxDecoration(
        color: KameColors.raised,
        borderRadius: BorderRadius.circular(13),
      ),
      child: child,
    );
  }
}

/// Small circle indicator for online/offline states.
class KameStatusDot extends StatelessWidget {
  const KameStatusDot({
    super.key,
    required this.online,
    this.size = 9,
    this.color,
  });

  final bool online;
  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final fillColor = color ?? KameColors.shell;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: online ? fillColor : Colors.transparent,
        border: online
            ? null
            : Border.all(color: KameColors.offlineStroke, width: 2),
      ),
    );
  }
}

/// Progress bar with optional threshold coloring (<20 danger, <40 warn, >=40 shell).
class KameProgressBar extends StatelessWidget {
  const KameProgressBar({
    super.key,
    required this.percent,
    this.useQuotaThresholds = true,
    this.color,
    this.height = 7,
  });

  /// Value from 0 to 100.
  final double percent;
  final bool useQuotaThresholds;
  final Color? color;
  final double height;

  @override
  Widget build(BuildContext context) {
    final clamped = percent.clamp(0.0, 100.0);
    final barColor =
        color ?? (useQuotaThresholds ? kameQuotaColor(clamped) : KameColors.shell);

    return ClipRRect(
      borderRadius: BorderRadius.circular(height / 2),
      child: SizedBox(
        height: height,
        width: double.infinity,
        child: ColoredBox(
          color: KameColors.line,
          child: Align(
            alignment: Alignment.centerLeft,
            child: FractionallySizedBox(
              widthFactor: clamped / 100.0,
              heightFactor: 1,
              child: ColoredBox(color: barColor),
            ),
          ),
        ),
      ),
    );
  }
}

/// Key/value metadata row matching `.kv` in the mockup.
class KameKeyValueRow extends StatelessWidget {
  const KameKeyValueRow({
    super.key,
    required this.label,
    required this.value,
    this.valueColor,
  });

  final String label;
  final String value;
  final Color? valueColor;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        Text(
          label,
          style: const TextStyle(color: KameColors.muted, fontSize: 13),
        ),
        const SizedBox(width: 12),
        Flexible(
          child: Text(
            value,
            textAlign: TextAlign.end,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: valueColor ?? KameColors.text,
              fontSize: 13,
              fontWeight: FontWeight.w500,
            ),
          ),
        ),
      ],
    );
  }
}
