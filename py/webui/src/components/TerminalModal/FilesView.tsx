/**
 * "Dosyalar" sub-tab (2026-09-05, user: "...folderları browse ve dosya
 * indirme ve dosyaları terminalde listeleme ve indirme ... şimdilik en
 * buyuk eksikliğim bu") — a small folder browser scoped to this session's
 * allowed roots (`files.py`'s `roots_for_session()`: the project's own cwd,
 * plus a claude session's own transcript folder). No polling — unlike
 * TerminalView/ChatView this only fetches on mount and when the user
 * navigates (a directory listing has no reason to refresh itself every
 * couple of seconds), mirroring ChatView's mount-only-while-active
 * lifecycle in `TerminalModal.tsx`.
 *
 * Downloads are plain `<a href>` navigations to `filesDownloadUrl()`, not a
 * JS fetch+blob — the backend's `Content-Disposition: attachment` header
 * makes the browser handle the save UI itself.
 *
 * Upload (2026-09-26) is the reverse direction — this DOES need a JS call
 * (`apiFilesUpload`, XHR-based for progress) since there's no way to point
 * an `<a>`/`<form>` at an arbitrary local `File` otherwise. An existing-name
 * collision is checked client-side against the entries already in `state`
 * (no wasted round-trip to discover what a `_files_list` call just told us)
 * with a `window.confirm` before resending with `overwrite`.
 */
import { useEffect, useRef, useState } from "react";
import {
  apiFilesDelete,
  apiFilesMkdir,
  apiFilesRename,
  apiFilesUpload,
  apiVscodeOpen,
  filesDownloadUrl,
  getFilesList,
} from "../../api/client";
import { callAction } from "../../api/errors";
import { showToast } from "../../state/toast";
import type { FileEntry, FileRoot } from "../../api/types";
import { useLang } from "../../i18n/LangContext";
import { fileIcon, isViewable } from "./fileViewerKind";
import { ReaderLinks } from "./ReaderLinks";

interface FilesViewProps {
  name: string;
  host: string;
  onView: (path: string) => void;
  /** Emekli/salt-okunur oturum: yükleme, yeni klasör, yeniden adlandırma ve silme gizlenir (UI-03). */
  readOnly?: boolean;
}

type FilesState =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "ok"; roots: FileRoot[]; path: string; entries: FileEntry[] };

function joinPath(base: string, entryName: string): string {
  return base.endsWith("/") ? base + entryName : `${base}/${entryName}`;
}

function parentOf(path: string): string {
  const idx = path.replace(/\/+$/, "").lastIndexOf("/");
  return idx > 0 ? path.slice(0, idx) : "/";
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i += 1;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[i]}`;
}

const BOX_STYLE: React.CSSProperties = {
  width: "min(560px, 85vw)",
  maxHeight: "calc(92vh - 160px)",
  overflow: "auto",
  boxSizing: "border-box",
};

export function FilesView({ name, host, onView, readOnly = false }: FilesViewProps) {
  // VS Code opens on the machine running the server; for a remote host that
  // is not the user's own machine, so the button is hidden there.
  const canOpenVscode = !host || host === "local";
  const { t, lang } = useLang();
  const [currentPath, setCurrentPath] = useState<string | null>(null);
  const [state, setState] = useState<FilesState>({ kind: "loading" });
  const [refreshKey, setRefreshKey] = useState(0);
  const [uploading, setUploading] = useState<{ file: string; fraction: number } | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    let cancelled = false;
    setState({ kind: "loading" });
    void (async () => {
      try {
        const d = await getFilesList(name, lang, currentPath ?? undefined, host);
        if (cancelled) return;
        if (!d.ok) {
          setState({ kind: "error", message: d.error });
          return;
        }
        setState({ kind: "ok", roots: d.roots, path: d.path, entries: d.entries });
        if (currentPath === null) setCurrentPath(d.path);
      } catch (e) {
        if (cancelled) return;
        setState({ kind: "error", message: e instanceof Error ? e.message : String(e) });
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [name, host, lang, currentPath, refreshKey]);

  if (state.kind === "loading") return null;
  if (state.kind === "error") {
    return (
      <div style={BOX_STYLE}>
        {t.filesLoadError}
        {state.message}
      </div>
    );
  }

  const { roots, path, entries } = state;
  const atRoot = roots.some((r) => r.path === path);

  // Sequential (not parallel) on purpose: one XHR at a time keeps the
  // progress readout meaningful and avoids saturating the connection for
  // what's already a single-user/single-machine tool.
  async function handleFiles(fileList: FileList | null) {
    if (readOnly) return;
    if (!fileList || fileList.length === 0) return;
    const existing = new Set(entries.map((e) => e.name));
    for (const file of Array.from(fileList)) {
      const overwrite = existing.has(file.name);
      if (overwrite && !window.confirm(t.filesUploadConfirmOverwrite.replace("{name}", file.name))) {
        continue;
      }
      setUploading({ file: file.name, fraction: 0 });
      try {
        const res = await apiFilesUpload(name, lang, path, file, {
          host,
          overwrite,
          onProgress: (fraction) => setUploading({ file: file.name, fraction }),
        });
        if (!res.ok) showToast(t.filesUploadError + res.error);
      } catch (e) {
        showToast(t.filesUploadError + (e instanceof Error ? e.message : String(e)));
      }
    }
    setUploading(null);
    setRefreshKey((k) => k + 1);
  }

  async function handleNewFolder() {
    if (readOnly) return;
    const folderName = window.prompt(t.filesNewFolderPrompt);
    if (!folderName || !folderName.trim()) return;
    try {
      const res = await apiFilesMkdir(name, lang, path, folderName.trim(), host);
      if (!res.ok) showToast(t.filesActionError + res.error);
      else setRefreshKey((k) => k + 1);
    } catch (e) {
      showToast(t.filesActionError + (e instanceof Error ? e.message : String(e)));
    }
  }

  async function handleDelete(entry: FileEntry) {
    if (readOnly) return;
    const template = entry.is_dir ? t.filesDeleteConfirmFolder : t.filesDeleteConfirm;
    if (!window.confirm(template.replace("{name}", entry.name))) return;
    try {
      const res = await apiFilesDelete(name, lang, joinPath(path, entry.name), host);
      if (!res.ok) showToast(t.filesActionError + res.error);
      else setRefreshKey((k) => k + 1);
    } catch (e) {
      showToast(t.filesActionError + (e instanceof Error ? e.message : String(e)));
    }
  }

  async function handleRename(entry: FileEntry) {
    if (readOnly) return;
    const newName = window.prompt(t.filesRenamePrompt, entry.name);
    if (!newName || !newName.trim() || newName.trim() === entry.name) return;
    try {
      const res = await apiFilesRename(name, lang, joinPath(path, entry.name), newName.trim(), host);
      if (!res.ok) showToast(t.filesActionError + res.error);
      else setRefreshKey((k) => k + 1);
    } catch (e) {
      showToast(t.filesActionError + (e instanceof Error ? e.message : String(e)));
    }
  }

  return (
    <div style={BOX_STYLE}>
      {roots.length > 1 && (
        <div style={{ display: "flex", gap: ".4rem", alignItems: "center", marginBottom: ".4rem", flexWrap: "wrap" }}>
          <span style={{ fontSize: ".75rem", opacity: 0.7 }}>{t.filesRootLabel}</span>
          {roots.map((r) => (
            <button key={r.key} type="button" onClick={() => setCurrentPath(r.path)} disabled={r.path === path}>
              {r.key}
            </button>
          ))}
        </div>
      )}
      <div style={{ marginBottom: ".4rem" }}>
        {/* Path used to share a nowrap flex row with the 3 buttons below, `flex: 1`
            leaving it whatever sliver they didn't need — on a narrow phone that's a
            few px, and `overflowWrap: anywhere` then wraps it one character per line
            (live mobile report, 2026-09-29, same root cause as FileRow's name column).
            Its own full-width block: still wraps (a deep path legitimately can span
            multiple lines), but only because the path itself is long, not because
            three buttons are competing with it for the same line. */}
        <div
          style={{
            fontFamily: "monospace",
            fontSize: ".75rem",
            opacity: 0.8,
            overflowWrap: "anywhere",
            marginBottom: ".3rem",
          }}
        >
          {path}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: ".5rem", flexWrap: "wrap" }}>
          {canOpenVscode && <button
            type="button"
            title={t.filesOpenVscodeHint}
            style={{ whiteSpace: "nowrap", fontSize: ".75rem" }}
            onClick={() => void callAction(() => apiVscodeOpen(name, lang, path, host), "vscode", t)}
          >
            {t.filesOpenVscode}
          </button>}
          {!readOnly && <button
            type="button"
            style={{ whiteSpace: "nowrap", fontSize: ".75rem" }}
            disabled={uploading !== null}
            onClick={() => fileInputRef.current?.click()}
          >
            {t.filesUpload}
          </button>}
          {!readOnly && <button
            type="button"
            style={{ whiteSpace: "nowrap", fontSize: ".75rem" }}
            onClick={() => void handleNewFolder()}
          >
            {t.filesNewFolder}
          </button>}
          <input
            ref={fileInputRef}
            type="file"
            multiple
            style={{ display: "none" }}
            onChange={(e) => {
              void handleFiles(e.target.files);
              e.target.value = ""; // aynı dosyayı arka arkaya seçince onChange yine tetiklensin
            }}
          />
        </div>
      </div>
      {uploading && (
        <div style={{ fontSize: ".75rem", opacity: 0.8, marginBottom: ".4rem" }}>
          ⬆ {uploading.file} — {Math.round(uploading.fraction * 100)}%
        </div>
      )}
      {!atRoot && (
        <button type="button" style={{ marginBottom: ".4rem" }} onClick={() => setCurrentPath(parentOf(path))}>
          {t.filesUp}
        </button>
      )}
      <div
        onDragOver={(e) => {
          e.preventDefault();
          setDragOver(true);
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragOver(false);
          void handleFiles(e.dataTransfer.files);
        }}
        style={{
          border: dragOver ? "1px dashed var(--accent, currentColor)" : "1px dashed transparent",
          borderRadius: "4px",
          transition: "border-color .1s",
        }}
      >
        {entries.length === 0 ? (
          <div>{t.filesEmpty}</div>
        ) : (
          <div>
            {entries.map((e) => (
              <FileRow key={e.name} entry={e} onOpenDir={() => setCurrentPath(joinPath(path, e.name))}
                       downloadUrl={filesDownloadUrl(name, lang, joinPath(path, e.name), host)}
                       downloadLabel={t.filesDownload} viewLabel={t.filesView} vscodeLabel={t.filesOpenVscode}
                       deleteLabel={t.filesDelete} renameLabel={t.filesRename} readOnly={readOnly}
                       readerLinks={<ReaderLinks name={name} host={host} path={joinPath(path, e.name)} />}
                       onView={isViewable(e.name) ? () => onView(joinPath(path, e.name)) : null}
                       onOpenVscode={canOpenVscode ? () => void callAction(() => apiVscodeOpen(name, lang, joinPath(path, e.name), host), "vscode", t) : null}
                       onDelete={() => void handleDelete(e)} onRename={() => void handleRename(e)} />
            ))}
          </div>
        )}
        {!readOnly && <div style={{ fontSize: ".7rem", opacity: 0.5, marginTop: ".3rem", textAlign: "center" }}>
          {t.filesUploadHint}
        </div>}
      </div>
    </div>
  );
}

function FileRow({
  entry, onOpenDir, downloadUrl, downloadLabel, viewLabel, vscodeLabel, deleteLabel, renameLabel, readOnly,
  onView, onOpenVscode, onDelete, onRename, readerLinks,
}: {
  entry: FileEntry;
  onOpenDir: () => void;
  downloadUrl: string;
  downloadLabel: string;
  viewLabel: string;
  vscodeLabel: string;
  deleteLabel: string;
  renameLabel: string;
  readOnly?: boolean;
  onView: (() => void) | null;
  readerLinks?: React.ReactNode;
  onOpenVscode: (() => void) | null;
  onDelete: () => void;
  onRename: () => void;
}) {
  const rowStyle: React.CSSProperties = {
    display: "flex", alignItems: "center", gap: ".4rem", flexWrap: "wrap",
    padding: ".25rem 0", borderBottom: "1px solid var(--border)", fontSize: ".85rem",
  };
  // Rename/delete apply equally to files and directories — rendered once,
  // shared by both branches below (only the leading icon/name area differs).
  const mutationButtons = readOnly ? null : (
    <>
      <button type="button" title={renameLabel} style={{ whiteSpace: "nowrap" }} onClick={onRename}>
        {renameLabel}
      </button>
      <button type="button" title={deleteLabel} style={{ whiteSpace: "nowrap" }} onClick={onDelete}>
        {deleteLabel}
      </button>
    </>
  );
  // Name truncates with an ellipsis instead of wrapping: the row packs an icon,
  // size, and up to 5 nowrap action buttons/links alongside it, so on a narrow
  // mobile viewport the name's flex share can shrink to just a few px — with
  // the old `overflowWrap: "anywhere"` that meant wrapping one character (or
  // two) per line instead of overflowing (live mobile report, 2026-09-29,
  // screenshot of a .docx name rendered as a single-letter-per-line ladder).
  // `minWidth: 0` is required on every flex ancestor down to the name span
  // itself — flex items don't shrink below their content's min-content width
  // by default, ellipsis-on-overflow needs that override to ever kick in.
  // 14 Ara (sahip): mobilde ad KESİLMESİN/gizlenmesin. Satır sarar (`flexWrap`), ad en az ~10rem pay alır ve gerekirse
  // satır içinde bölünerek TAM görünür; eylem düğmeleri dar ekranda alt satıra iner (tek harf/satır merdiveni olmaz,
  // çünkü ad `flex-basis: 10rem` ile dar payda sıkışmaz, düğmeler sığmazsa kendileri sarar).
  const nameStyle: React.CSSProperties = {
    minWidth: 0, flex: "1 1 10rem", overflowWrap: "anywhere", whiteSpace: "normal", textAlign: "left",
  };
  if (entry.is_dir) {
    return (
      <div style={rowStyle}>
        <button type="button" onClick={onOpenDir} title={entry.name}
                style={{ flex: "1 1 10rem", minWidth: 0, textAlign: "left", background: "none", display: "flex", gap: ".4rem" }}>
          <span>{fileIcon(entry.name, true)}</span>
          <span style={nameStyle}>{entry.name}</span>
        </button>
        {mutationButtons}
      </div>
    );
  }
  return (
    <div style={rowStyle}>
      <span>{fileIcon(entry.name, false)}</span>
      <span style={nameStyle} title={entry.name}>{entry.name}</span>
      <span style={{ opacity: 0.6, whiteSpace: "nowrap" }}>{formatSize(entry.size)}</span>
      {onView && (
        <button type="button" title={viewLabel} style={{ whiteSpace: "nowrap" }} onClick={onView}>
          👁
        </button>
      )}
      {readerLinks}
      {onOpenVscode && (
        <button type="button" title={vscodeLabel} style={{ whiteSpace: "nowrap" }} onClick={onOpenVscode}>
          {"</>"}
        </button>
      )}
      <a href={downloadUrl} download={entry.name} style={{ whiteSpace: "nowrap" }}>
        {downloadLabel}
      </a>
      {mutationButtons}
    </div>
  );
}
