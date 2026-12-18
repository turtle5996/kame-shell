/** Puts `@path ` into a message at the cursor, set apart from the text around it. */
export function insertMention(text: string, at: number, path: string): { text: string; cursor: number } {
  const before = text.slice(0, at);
  const after = text.slice(at);
  const inserted = `${/\S$/.test(before) ? " " : ""}@${path} `;
  return { text: before + inserted + after.replace(/^ /, ""), cursor: at + inserted.length };
}
