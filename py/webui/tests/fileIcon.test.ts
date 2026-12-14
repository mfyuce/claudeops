/** fileIcon (FilesView simge eşlemesi). Çalıştır: node --experimental-strip-types --test py/webui/tests/fileIcon.test.ts */
import { test } from "node:test";
import assert from "node:assert/strict";
import { fileIcon } from "../src/components/TerminalModal/fileViewerKind.ts";

test("folder, known types and default", () => {
  assert.equal(fileIcon("src", true), "📁");
  assert.equal(fileIcon("a.PDF", false), "📕");
  assert.equal(fileIcon("x.rs", false), "🦀");
  assert.equal(fileIcon("notes.md", false), "📝");
  assert.equal(fileIcon("pic.JPG", false), "🖼️");
  assert.equal(fileIcon("b.json", false), "🧾");
  assert.equal(fileIcon("t.csv", false), "📊");
  assert.equal(fileIcon("a.zip", false), "🗜️");
  assert.equal(fileIcon("song.mp3", false), "🎵");
  assert.equal(fileIcon("v.mp4", false), "🎬");
  assert.equal(fileIcon("weird.xyz", false), "📄");
  assert.equal(fileIcon("Makefile", false), "📄");
});
