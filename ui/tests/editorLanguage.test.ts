import assert from "node:assert/strict";
import { test } from "node:test";
import { languageIdForPath } from "../src/editorLanguage.ts";

const check = (cases: Record<string, string | null>) => {
  for (const [path, id] of Object.entries(cases)) assert.equal(languageIdForPath(path), id, path);
};

test("a language is picked by extension, whatever its case", () => {
  check({
    "src/a.ts": "typescript",
    "a.TSX": "tsx",
    "a.mjs": "javascript",
    "a.jsx": "jsx",
    "main.rs": "rust",
    "a.pyw": "python",
    "tsconfig.jsonc": "json",
    "App.vue": "html",
    "a.scss": "css",
    "README.md": "markdown",
    "ci.yml": "yaml",
    "Info.plist": "xml",
    "q.sql": "sql",
    "a.hpp": "cpp",
    "main.go": "go",
    "build.gradle.kts": "java",
    "run.zsh": "shell",
    "Cargo.toml": "toml",
    "app.ini": "properties",
    "a.ps1": "powershell",
  });
});

test("some files are known by their name", () => {
  check({
    Dockerfile: "dockerfile",
    "docker/Dockerfile.dev": "dockerfile",
    Makefile: "shell",
    ".env": "properties",
    "ui/.env.local": "properties",
    "/home/me/.bashrc": "shell",
    "C:\\Users\\me\\.zshrc": "shell",
    "Cargo.lock": "toml",
  });
});

test("anything else is plain text", () => {
  check({ LICENSE: null, "a.unknown": null, "yarn.lock": null, "dir.ts/file": null, ts: null, "": null });
});
