/** Shared by `FilesView.tsx` (folder browser) and `UrlBanner.tsx` (terminal
 * file-mention list) — both need to decide whether a file gets a "view"
 * action at all, and `FileViewerModal.tsx` needs to know how to render what
 * it fetched. Deliberately narrow (2026-09-05, user: "md/html/txt/text
 * bazlı dosyalar") rather than "any text-ish extension" — expanding the list
 * is a one-line change here whenever actually needed.
 */
const VIEWABLE_EXTENSIONS = new Set(["md", "markdown", "txt", "text", "html", "htm"]);

function extOf(filename: string): string {
  const dot = filename.lastIndexOf(".");
  return dot >= 0 ? filename.slice(dot + 1).toLowerCase() : "";
}

export function isViewable(filename: string): boolean {
  return VIEWABLE_EXTENSIONS.has(extOf(filename));
}

/** "markdown" gets rendered (via `marked` + DOMPurify); everything else
 * viewable (txt/html/htm) is shown as plain escaped source text — html/htm
 * is deliberately NOT rendered live (a project file could contain a
 * `<script>`, which would run in the panel's own origin if injected as
 * markup; showing it as inert text avoids that entirely). */
export function viewerKind(filename: string): "markdown" | "source" {
  const ext = extOf(filename);
  return ext === "md" || ext === "markdown" ? "markdown" : "source";
}

const READER_FILE_EXTENSIONS = new Set(["pdf", "epub", "docx", "odt"]);
const READER_TEXT_EXTENSIONS = new Set([
  "txt", "text", "md", "markdown", "tex", "html", "htm", "csv", "log", "json", "yaml", "yml", "toml", "ini", "cfg", "xml",
  "py", "js", "ts", "tsx", "jsx", "sh", "rs", "go", "c", "h", "cpp", "java", "rb", "css", "sql",
]);

/** cops reader (hoca-reader embedded at `/reader/`): which query key opens the file — "file-url" (extension-sniffed binary documents)
 * or "text-url" (text/markdown/LaTeX/code); null = not readable there. */
export function readerKind(filename: string): "file-url" | "text-url" | null {
  const ext = extOf(filename);
  if (READER_FILE_EXTENSIONS.has(ext)) return "file-url";
  if (READER_TEXT_EXTENSIONS.has(ext)) return "text-url";
  return null;
}

const ICON_BY_EXT: Record<string, string> = {};
const ICON_GROUPS: Array<[string, string[]]> = [
  ["🐍", ["py", "pyw", "ipynb"]],
  ["🦀", ["rs"]],
  ["🟨", ["js", "mjs", "cjs", "jsx"]],
  ["🔷", ["ts", "tsx"]],
  ["⌨️", ["sh", "bash", "zsh", "fish", "ps1", "bat"]],
  ["🧩", ["c", "h", "cpp", "hpp", "cc", "go", "java", "kt", "rb", "php", "cs", "swift", "lua", "pl", "r", "sql", "css", "scss", "html", "htm", "vue", "svelte", "xml"]],
  ["📝", ["md", "markdown", "txt", "text", "rst", "tex", "log", "rtf", "docx", "doc", "odt"]],
  ["📕", ["pdf", "epub"]],
  ["🖼️", ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "tif", "tiff", "heic", "avif"]],
  ["🎵", ["mp3", "wav", "flac", "ogg", "m4a", "aac", "opus"]],
  ["🎬", ["mp4", "mkv", "mov", "avi", "webm", "m4v"]],
  ["🗜️", ["zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst"]],
  ["🧾", ["json", "jsonl", "yaml", "yml", "toml", "ini", "cfg", "conf", "env", "lock"]],
  ["📊", ["csv", "tsv", "xlsx", "xls", "ods", "parquet"]],
  ["🗄️", ["db", "sqlite", "sqlite3"]],
];
for (const [icon, exts] of ICON_GROUPS) for (const e of exts) ICON_BY_EXT[e] = icon;

/** Dosya listesi simgesi: klasör, uzantıya göre tür, bilinmeyen için varsayılan sayfa. */
export function fileIcon(filename: string, isDir: boolean): string {
  if (isDir) return "📁";
  return ICON_BY_EXT[extOf(filename)] ?? "📄";
}
