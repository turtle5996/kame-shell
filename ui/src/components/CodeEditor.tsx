import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, HighlightStyle, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { searchKeymap, searchPanelOpen } from "@codemirror/search";
import { Annotation, Compartment, EditorState, Prec, Transaction } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  placeholder,
} from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { useEffect, useLayoutEffect, useRef } from "react";
import { loadLanguageExtension } from "../editorLanguage";

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.modifier, t.operatorKeyword], color: "#c59cf0" },
  { tag: [t.string, t.special(t.string), t.regexp, t.attributeValue], color: "#a8d68a" },
  { tag: [t.number, t.bool, t.null, t.atom], color: "#e8b06c" },
  { tag: [t.comment, t.meta], color: "var(--color-muted)", fontStyle: "italic" },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: "#7cc4f0" },
  { tag: [t.typeName, t.className, t.namespace], color: "#6fd3c1" },
  { tag: [t.propertyName, t.attributeName], color: "#a9c8e8" },
  { tag: [t.tagName, t.heading], color: "var(--color-shell)", fontWeight: "600" },
  { tag: [t.link, t.url], color: "#7cc4f0", textDecoration: "underline" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strong, fontWeight: "700" },
  { tag: t.invalid, color: "var(--color-danger)" },
]);

const theme = EditorView.theme(
  {
    "&": { height: "100%", fontSize: "13px", backgroundColor: "transparent", color: "var(--color-text)" },
    // `body` turns selection off.
    "&, .cm-content": { userSelect: "text", WebkitUserSelect: "text" },
    "&.cm-focused": { outline: "none" },
    ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "20px" },
    ".cm-content": { padding: "12px 0", caretColor: "var(--color-text)" },
    ".cm-line": { padding: "0 16px" },
    ".cm-cursor": { borderLeftColor: "var(--color-text)" },
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": {
      backgroundColor: "color-mix(in srgb, var(--color-shell) 30%, transparent)",
    },
    ".cm-gutters": {
      backgroundColor: "var(--color-ink)",
      color: "color-mix(in srgb, var(--color-muted) 60%, transparent)",
      borderRight: "1px solid var(--color-line)",
      userSelect: "none",
      WebkitUserSelect: "none",
    },
    ".cm-lineNumbers .cm-gutterElement": { minWidth: "48px", padding: "0 12px 0 16px" },
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--color-raised) 55%, transparent)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--color-raised)", color: "var(--color-muted)" },
    "&.cm-focused .cm-matchingBracket": { backgroundColor: "color-mix(in srgb, var(--color-shell) 25%, transparent)" },
    ".cm-placeholder": { fontFamily: "var(--font-sans)", color: "var(--color-muted)" },
    ".cm-panels": { backgroundColor: "var(--color-panel)", color: "var(--color-text)" },
    ".cm-panels-bottom": { borderTop: "1px solid var(--color-line)" },
    ".cm-textfield, .cm-button": {
      backgroundColor: "var(--color-raised)",
      backgroundImage: "none",
      border: "1px solid var(--color-line)",
      color: "var(--color-text)",
    },
    ".cm-searchMatch": { backgroundColor: "#e8b06c40" },
    ".cm-searchMatch-selected": { backgroundColor: "#e8b06c80" },
  },
  { dark: true },
);

/** Marks a change that came in through `value`, which is not reported back. */
const external = Annotation.define<boolean>();

const readOnlyState = (readOnly: boolean) => [EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)];

interface Props {
  path: string;
  value: string;
  readOnly: boolean;
  onChange: (value: string) => void;
  ariaLabel: string;
}

export default function CodeEditor({ path, value, readOnly, onChange, ariaLabel }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>(null);
  const compartments = useRef({ language: new Compartment(), readOnly: new Compartment() });
  /** The editor outlives renders, so it calls whatever is current. */
  const changed = useRef(onChange);

  useLayoutEffect(() => {
    changed.current = onChange;
  });

  useLayoutEffect(() => {
    const { language, readOnly: access } = compartments.current;
    const editor = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          bracketMatching(),
          indentOnInput(),
          highlightActiveLine(),
          placeholder("빈 파일입니다."),
          // Ahead of the default keymap, which would only collapse the selection.
          Prec.high(
            keymap.of([
              {
                key: "Escape",
                run: (v) => {
                  if (searchPanelOpen(v.state)) return false;
                  v.contentDOM.blur();
                  return true;
                },
              },
            ]),
          ),
          keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap, indentWithTab]),
          syntaxHighlighting(highlight),
          theme,
          language.of([]),
          access.of(readOnlyState(readOnly)),
          EditorView.contentAttributes.of({ "aria-label": ariaLabel }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged && !update.transactions.some((tr) => tr.annotation(external))) {
              changed.current(update.state.doc.toString());
            }
          }),
        ],
      }),
    });
    view.current = editor;
    return () => {
      editor.destroy();
      view.current = null;
    };
    // Created once. The effects below keep it up to date.
  }, []);

  useLayoutEffect(() => {
    const editor = view.current!;
    if (value === editor.state.doc.toString()) return;
    editor.dispatch({
      changes: { from: 0, to: editor.state.doc.length, insert: value },
      // Undo must not bring back what was replaced on disk.
      annotations: [external.of(true), Transaction.addToHistory.of(false)],
    });
  }, [value]);

  useLayoutEffect(() => {
    view.current!.dispatch({ effects: compartments.current.readOnly.reconfigure(readOnlyState(readOnly)) });
  }, [readOnly]);

  useEffect(() => {
    let stale = false;
    const apply = (extension: Parameters<Compartment["reconfigure"]>[0]) => {
      if (!stale) view.current?.dispatch({ effects: compartments.current.language.reconfigure(extension) });
    };
    apply([]);
    // Without its language the file is still editable as plain text.
    loadLanguageExtension(path).then(
      (extension) => apply(extension ?? []),
      (e) => console.warn("language not loaded", e),
    );
    return () => void (stale = true);
  }, [path]);

  return <div ref={host} className="min-h-0 min-w-0 flex-1" />;
}
