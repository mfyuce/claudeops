/**
 * Replaces `bulkBar()` + `bulkAct()` (web.py ~1618-1695). Owns
 * bulk-busy/message locally (`BULK_BUSY`/`BULK_MSG` were module-level
 * globals in the original — here they're this component's own
 * `useState`, which is fine: `BulkBar` itself isn't something that needs
 * to survive being unmounted, unlike `OptionsRow`/`AdoptRow`).
 *
 * Note the per-item error text in `handleBulk` deliberately does NOT go
 * through `describeApiError()` (`../../api/errors.ts`) — the original's
 * `bulkAct()` has its own, less-processed error format (bare literal
 * `"401"`, and the unexpected-response text with no `requestFailed`
 * prefix) that's different from `call()`'s alert-text convention used by
 * `OptionsRow`/`AdoptRow`. Reproduced here exactly rather than reusing the
 * other helper, since the two really are different strings in the
 * original, not an arbitrary inconsistency to "fix".
 */

import { Fragment, useState } from "react";
import { apiGet, apiPost, apiStart, apiNewChat, apiTermMirrorWindow, ApiError, type StartPayload, type NewChatPayload } from "../../api/client";
import { useLang } from "../../i18n/LangContext";
import { useStatusContext } from "../../state/StatusContext";
import { cliOptionsFor, LOCAL_HOST, rowKey } from "../../state/hosts";
import { showToast } from "../../state/toast";
import { CAP_CODE, offerCapRetry } from "../../state/capRetry";
import type { ApiResult, SessionInfo } from "../../api/types";
import { describeResError } from "../../api/errors";
import type { SelectionControls } from "../../state/selection";
import { effectiveModel } from "../shared/effectiveModel";
import { TabHint } from "../shared/TabHint";
import { defaultEffort, defaultPermissionMode } from "./cliDefaults";

type BulkAction = "start" | "handover" | "compact" | "stop" | "forcestop" | "close" | "retire" | "reset" | "restart" | "newchat";

interface BulkBarProps {
  tab: "running" | "registered";
  /** The current tab's full row set (not just the selected ones) — needed
   * to resolve which selected names are actually visible here (mirrors
   * the original's `rows.filter(r => SEL.has(r.name))`) and for "select
   * needs-ho". */
  rows: SessionInfo[];
  selection: SelectionControls;
}

export function BulkBar({ tab, rows, selection }: BulkBarProps) {
  const { t, lang } = useLang();
  const { data, refresh } = useStatusContext();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");

  const selectedRows = rows.filter((r) => selection.selected.has(rowKey(r)));
  const canAct = selectedRows.length > 0 && !busy;

  const labels: Record<BulkAction, string> = {
    start: t.bulkStartBtn,
    handover: t.handoverBtn,
    compact: t.compactBtn,
    stop: t.stopBtn,
    forcestop: t.forceStopBtn,
    close: t.disableBtn,
    retire: t.retireBtn,
    reset: t.resetBtn,
    restart: t.modeRestart,
    newchat: t.modeNewchat,
  };
  const explanations: Record<BulkAction, string> = {
    start: t.legendBulkStart,
    handover: t.legendHandover,
    compact: t.legendCompact,
    stop: t.legendStop,
    forcestop: t.legendForceStop,
    close: t.legendDisable,
    retire: t.legendRetire,
    reset: t.legendReset,
    restart: t.legendRestart,
    newchat: t.legendNewchatBulk,
  };

  /** Mirrors `OptionsRow`'s untouched initial state (`../RunningTab/OptionsRow.tsx`)
   * — "default parameters" means exactly what opening a row and immediately
   * hitting "Devam Et" without changing anything would send: the session's
   * own roster/settings default model, `permission=auto`, the CLI's highest
   * effort level, same `cli`, resume (not fresh). */
  function startPayloadFor(s: SessionInfo): StartPayload {
    const cliOptions = cliOptionsFor(data, s.host, s.cli);
    return {
      name: s.name,
      host: s.host,
      // Settings' default_model is the aggregator's own preference — only
      // meaningful for a local session, same rule as OptionsRow.tsx.
      model: s.host === LOCAL_HOST ? (data?.settings.default_model?.[s.cli] ?? "") : "",
      permission_mode: defaultPermissionMode(cliOptions),
      effort: defaultEffort(cliOptions),
      cli: s.cli,
      lang,
    };
  }

  /** Same shape/defaults as `startPayloadFor`, for the `restart`/`newchat`
   * actions' `/api/new-chat` call — `base` instead of `name`, no `fresh`
   * (a new chat is always a fresh spawn by construction).
   *
   * 2026-09-28 fix (same root cause + same fix as OptionsRow.tsx's `model`
   * useState): while `s` is running, prefer its own current model over the
   * aggregator's configured default — a bulk "restart" on a session running
   * a model claudeops has no live channel for (e.g. ucli's own in-REPL
   * `/model`) used to silently revert to the configured default instead of
   * staying put. */
  function newChatPayloadFor(s: SessionInfo): NewChatPayload {
    const cliOptions = cliOptionsFor(data, s.host, s.cli);
    return {
      base: s.name,
      host: s.host,
      model:
        s.host !== LOCAL_HOST
          ? ""
          : s.running && effectiveModel(s)
            ? effectiveModel(s) // 2026-10-09: canlı model (live_model), kayıtlı değil
            : (data?.settings.default_model?.[s.cli] ?? ""),
      permission_mode: defaultPermissionMode(cliOptions),
      effort: defaultEffort(cliOptions),
      cli: s.cli,
      lang,
    };
  }

  async function handleBulk(action: BulkAction, override?: SessionInfo[], confirmText?: (names: string[]) => string) {
    if (busy) return;
    let picked = override ?? selectedRows;
    let note = "";
    if (action === "close" || action === "retire" || action === "reset" || action === "restart" || action === "newchat") {
      // close/retire/reset/restart/newchat can't apply to an unregistered
      // (proc-scan-only) row — skip those, tell the user which ones
      // (original: bulkAct()'s `unreg` filter). `reset` needs this because
      // its fresh-start half calls `/api/start` (requires an ACTIVE roster
      // entry); `restart`/`newchat` need it because `/api/new-chat` resolves
      // `base` via `_new_chat_source()`, which fails ("base_not_in_roster")
      // for anything not in the roster or instances.json.
      const unreg = picked.filter((s) => s.registered === false).map((s) => s.name);
      if (unreg.length) {
        picked = picked.filter((s) => s.registered !== false);
        note = "\n\n" + t.bulkSkippedUnreg + unreg.join(", ");
      }
    }
    // Shell içinde elle açılmış satır: devir yapılamaz, kapat+yeniden aç da yok. Yıkıcı olmayan yön: atlanır ve söylenir
    // ("kapat" yalnız claude'u durdurur).
    if (action === "stop" || action === "reset" || action === "restart") {
      const inside = picked.filter((s) => s.running && s.inside);
      if (inside.length) {
        picked = picked.filter((s) => !inside.includes(s));
        const list = inside.map((s) => s.name).join(", ");
        note += "\n\n" + (action === "stop" ? t.bulkSkippedInsideStop(list, t.forceStopBtn) : t.bulkSkippedInside(list));
      }
    }
    const names = picked.map((s) => s.name);
    if (!names.length) {
      if (note) showToast(note.trim(), "info");
      return;
    }
    if (!window.confirm((confirmText?.(names) ?? t.bulkConfirm(labels[action], explanations[action], names)) + note)) return;

    setBusy(true);
    const errs: string[] = [];
    // Starts refused by the daily USD cap: one shared prompt retries them all after the cap is raised.
    type Res = { ok: boolean; error?: string; code?: string; today_usd?: number; cap_usd?: number };
    const capRetries: Array<() => Promise<Res>> = [];
    const cap: { res: Res | null } = { res: null };
    const noteCap = (res: Res, host: string, retry: () => Promise<Res>) => {
      if (res.ok || res.code !== CAP_CODE || host !== LOCAL_HOST) return;
      capRetries.push(retry);
      cap.res = res;
    };
    let done = 0;
    const pendingStops: Array<{ name: string; host: string }> = [];
    for (const s of picked) {
      const name = s.name;
      setMessage(`${labels[action]}: ${done + 1}/${names.length} — ${name}…`);
      try {
        if (action === "reset") {
          // Deliberately `/api/stop` (kill only), NOT `/api/close`: close
          // also deactivates the roster entry (`want_active=False`), which
          // would make the immediately-following `/api/start` fail with
          // "not active" — stop leaves the roster entry alone, so the fresh
          // start right after it actually works.
          const stopRes = await apiPost<ApiResult>("/api/stop", { name, host: s.host, lang });
          if (!stopRes.ok) {
            errs.push(`${name}: ${stopRes.error}`);
          } else {
            const startRes = await apiStart({ ...startPayloadFor(s), fresh: true });
            if (!startRes.ok) {
              errs.push(`${name}: ${describeResError(startRes, t)}`);
              noteCap(startRes, s.host, () => apiStart({ ...startPayloadFor(s), fresh: true }));
            }
          }
        } else if (action === "restart" || action === "newchat") {
          // Same split as OptionsRow's "restart"/"newchat" modes: `restart`
          // stops the running session first (only when still running — a row
          // could already be stopped by an earlier action in this same bulk
          // pass), `newchat` never stops it, leaving old and new running side
          // by side. `_new_chat` itself never touches the source session
          // either way (see its docstring) — the stop here is entirely this
          // action's own doing, same reasoning as OptionsRow's `handleGo`.
          let stopOk = true;
          if (action === "restart" && s.running) {
            const stopRes = await apiPost<ApiResult>("/api/stop", { name, host: s.host, lang });
            stopOk = stopRes.ok;
            if (!stopOk) errs.push(`${name}: ${stopRes.error}`);
          }
          if (stopOk) {
            const newChatRes = await apiNewChat(newChatPayloadFor(s));
            if (!newChatRes.ok) {
              errs.push(`${name}: ${describeResError(newChatRes, t)}`);
              noteCap(newChatRes, s.host, () => apiNewChat(newChatPayloadFor(s)));
            }
          }
        } else if (action === "stop") {
          // "devir + kapat": arka plan işi başlar, hemen {pending} döner (uzun HTTP isteği yok: tünelde 524); durum aşağıda yoklanır.
          const r = await apiPost<ApiResult & { pending?: boolean }>("/api/stop", { name, host: s.host, lang, ho: true });
          if (!r.ok) errs.push(`${name}: ${r.error}`);
          else if (r.pending) pendingStops.push({ name, host: s.host });
        } else {
          const res =
            action === "start"
              ? await apiStart(startPayloadFor(s))
              : action === "forcestop"
                ? await apiPost<ApiResult>("/api/stop", { name, host: s.host, lang, force: true })     // devirsiz kapatma (sahip kararı 2026-11-06)
                : await apiPost<ApiResult>(`/api/${action}`, { name, host: s.host, lang });
          if (!res.ok) {
            errs.push(`${name}: ${describeResError(res, t)}`);
            if (action === "start") noteCap(res, s.host, () => apiStart(startPayloadFor(s)));
          }
        }
      } catch (e) {
        if (e instanceof ApiError) {
          if (e.status === 401) errs.push(`${name}: 401`);
          else errs.push(`${name}: ${t.unexpectedResponse(e.status)}`);
        } else {
          errs.push(`${name}: ${e instanceof Error ? e.message : String(e)}`);
        }
      }
      done++;
    }
    if (pendingStops.length) {
      // Tüm devirler PARALEL yürür; hepsi bitene ya da üst süre (iş 300 sn + pay) dolana kadar yokla.
      const deadline = Date.now() + 330_000;
      let waiting = pendingStops.slice();
      while (waiting.length && Date.now() < deadline) {
        setMessage(t.stopWaiting(pendingStops.length - waiting.length, pendingStops.length));
        await new Promise((r) => setTimeout(r, 3000));
        const still: typeof waiting = [];
        for (const p of waiting) {
          try {
            const st = await apiGet<{ state: string; result?: ApiResult }>(
              `/api/stop/status?name=${encodeURIComponent(p.name)}&host=${encodeURIComponent(p.host)}`,
            );
            if (st.state === "pending") still.push(p);
            else if (st.state === "error") errs.push(`${p.name}: ${st.result?.error ?? t.requestFailed}`);
            else if (st.state === "none") errs.push(`${p.name}: ${t.stopStatusLost}`);
          } catch {
            still.push(p); // geçici ağ/tünel hatası: bir sonraki turda yeniden dene
          }
        }
        waiting = still;
      }
      for (const p of waiting) errs.push(`${p.name}: ${t.stopStatusTimeout}`);
    }
    setBusy(false);
    setMessage(t.bulkDone(names.length - errs.length, errs.length) + (errs.length ? "\n" + errs.join("\n") : "") + (errs.length && action === "stop" ? "\n" + t.stopFailHint : ""));
    if (cap.res && capRetries.length) {
      // Re-send every cap-refused start in order; report the first failure (a still-capped one keeps the prompt open).
      offerCapRetry(cap.res, `${capRetries.length}×`, LOCAL_HOST, async () => {
        for (const retry of capRetries) {
          const r = await retry();
          if (!r.ok) return r;
        }
        return { ok: true };
      });
    }
    selection.replace([]);
    refresh();
  }

  /** Uzak host başına "tüm CLI'ları kapat": çalışan satırlar, shell_* / cops* / rvw_* hariç; onay diyaloğu; varsayılan devir + kapat
   * (mevcut `stop` yolu: `ho:true`, devir alınamazsa kapatmaz). */
  function handleCloseRemoteHost(host: string) {
    const running = rows.filter((s) => s.running && s.host === host);
    const excluded = (n: string) => /^(shell_|cops|rvw_)/.test(n);
    const targets = running.filter((s) => !excluded(s.name));
    const skipped = running.filter((s) => excluded(s.name)).map((s) => s.name);
    if (!targets.length) {
      showToast(t.closeRemoteNone, "info");
      return;
    }
    void handleBulk("stop", targets, (names) => t.closeRemoteConfirm(host, names, skipped));
  }

  const remoteHosts = Array.from(new Set(rows.filter((s) => s.running && s.host !== LOCAL_HOST).map((s) => s.host))).sort();

  function handleSelectNeedsHo() {
    // Original: `for (const s of LAST.sessions) if (s.running &&
    // s.needs_ho === true) SEL.add(s.name);` over ALL sessions — but this
    // button only renders for tab === "running", and `rows` there is
    // already exactly `sessions.filter(s => s.running)`, so filtering
    // just `needs_ho === true` over `rows` is equivalent.
    selection.replace(rows.filter((s) => s.needs_ho === true).map(rowKey));
  }

  // "Dikkat gerekenleri seç" (2026-09-15, AND'e çevrildi — kullanıcı: "or
  // degil and"): idle (busy===false, EXPLICITLY not-busy — `null`/unknown
  // atlanır, needs_ho/client_count'taki AYNI "bilinmeyen ≠ güvenli-bilinen"
  // duruşu) VE AYRICA tmux'un scrollback tavanına yaklaşmış olması
  // (`history_warn_at`, Settings — varsayılan 1900, `HISTORY_LIMIT`in
  // kendisi 2000 ve sabit) — İKİSİ BİRDEN gerekir, ne salt idle ne salt
  // uzun-scrollback tek başına yeterli değil.
  function handleSelectAttention() {
    const historyWarnAt = data?.settings.history_warn_at ?? 1900;
    selection.replace(
      rows
        .filter((s) => s.busy === false && s.history_size != null && s.history_size >= historyWarnAt)
        .map(rowKey),
    );
  }

  // "Penceresizleri seç" (2026-10-19, TODO "pencereleri kapatınca arkada koşuyor", karar (3)): otomatik
  // DURDURMA yok; yalnız seçer, durdurma kullanıcının mevcut Durdur düğmesiyle (onay penceresi dahil).
  // `diag.windowless` YEREL tmux oturumlarının listesidir ve null = bilinmiyor (boş liste DEĞİL): ikisinde de
  // hiçbir şey seçilmez ve kullanıcıya söylenir. Uzak satırlar bu listede yok (bkz. SessionRow).
  function handleSelectWindowless() {
    const list = data?.diag.windowless;
    if (list == null) {
      showToast(t.windowlessUnknown, "info");
      return;
    }
    const picked = rows.filter((s) => s.host === LOCAL_HOST && s.tmux && list.includes(s.name));
    if (!picked.length) showToast(t.windowlessNone, "info");
    selection.replace(picked.map(rowKey));
  }

  // "Uzak pencereleri aç" (2026-10-19, kullanıcı TODO'su): uzak host'lardaki çalışan tmux oturumlarının YEREL
  // `cops watch` mirror pencerelerini toplu açar. Seçim varsa yalnız seçilen uzak satırlar, yoksa pencere AÇIK
  // OLMAYAN (`mirror_open !== true`; bilinmeyen = açık sayılmaz) tüm uzak satırlar. Zaten açık olan pencere
  // backend'de tekrar açılmaz (`already_open`). 4'lü gruplar + aralarında 2 sn: toplu gnome-terminal açılışı ve
  // uzak panele art arda bağlanma yükü (CLAUDE.md: köprü/toplu açılışlarda 4'lü grup).
  async function handleOpenRemoteMirrors() {
    if (busy) return;
    const pool = selectedRows.length ? selectedRows : rows;
    const targets = pool.filter((s) => s.host !== LOCAL_HOST && s.running && s.tmux && s.mirror_open !== true);
    if (!targets.length) {
      showToast(t.mirrorAllNone, "info");
      return;
    }
    if (!window.confirm(t.mirrorAllConfirm(targets.map((s) => `${s.host}:${s.name}`)))) return;
    setBusy(true);
    const errs: string[] = [];
    let done = 0;
    for (let i = 0; i < targets.length; i += 4) {
      const group = targets.slice(i, i + 4);
      setMessage(`${t.mirrorAllBtn}: ${Math.min(i + 4, targets.length)}/${targets.length}…`);
      await Promise.all(
        group.map(async (s) => {
          try {
            const res = await apiTermMirrorWindow({ name: s.name, host: s.host, lang });
            if (!res.ok) errs.push(`${s.host}:${s.name}: ${res.error}`);
          } catch (e) {
            errs.push(`${s.host}:${s.name}: ${e instanceof Error ? e.message : String(e)}`);
          }
          done++;
        }),
      );
      if (i + 4 < targets.length) await new Promise((r) => setTimeout(r, 2000));
    }
    setBusy(false);
    setMessage(t.bulkDone(done - errs.length, errs.length) + (errs.length ? "\n" + errs.join("\n") : ""));
    refresh();
  }

  const legendRows: [string, string][] =
    tab === "running"
      ? [
          [t.modeRestart, t.legendRestart],
          [t.modeNewchat, t.legendNewchatBulk],
          [t.resetBtn, t.legendReset],
          [t.handoverBtn, t.legendHandover],
          [t.compactBtn, t.legendCompact],
          [t.stopBtn, t.legendStop],
          [t.forceStopBtn, t.legendForceStop],
          [t.disableBtn, t.legendDisable],
          [t.retireBtn, t.legendRetire],
        ]
      : [
          [t.bulkStartBtn, t.legendBulkStart],
          [t.disableBtn, t.legendDisable],
          [t.retireBtn, t.legendRetire],
        ];

  // Çalışan ve kayıtlı sekmelerde ortak "devre dışı bırak + emekli et" düğmeleri (önceden iki yerde satır satır kopyaydı).
  const closeRetireButtons = (
    <>
      <button type="button" className="closebtn" disabled={!canAct} title={t.legendDisable} onClick={() => void handleBulk("close")}>
        {t.disableBtn}
      </button>
      <button type="button" className="retire" disabled={!canAct} title={t.legendRetire} onClick={() => void handleBulk("retire")}>
        {t.retireBtn}
      </button>
    </>
  );

  return (
    <>
      <div className="bulkbar">
        <span className="selcount">
          {t.selWord}: {selectedRows.length}
        </span>
        {tab === "running" && (
          <>
            <button
              type="button"
              className="handover"
              disabled={!canAct}
              title={t.legendRestart}
              onClick={() => void handleBulk("restart")}
            >
              {t.modeRestart}
            </button>
            <button
              type="button"
              className="handover"
              disabled={!canAct}
              title={t.legendNewchatBulk}
              onClick={() => void handleBulk("newchat")}
            >
              {t.modeNewchat}
            </button>
            <button
              type="button"
              className="handover"
              disabled={!canAct}
              title={t.legendReset}
              onClick={() => void handleBulk("reset")}
            >
              {t.resetBtn}
            </button>
            <button
              type="button"
              className="handover"
              disabled={!canAct}
              title={t.legendHandover}
              onClick={() => void handleBulk("handover")}
            >
              {t.handoverBtn}
            </button>
            <button
              type="button"
              className="handover"
              disabled={!canAct}
              title={t.legendCompact}
              onClick={() => void handleBulk("compact")}
            >
              {t.compactBtn}
            </button>
            <button
              type="button"
              className="stop"
              disabled={!canAct}
              title={t.legendStop}
              onClick={() => void handleBulk("stop")}
            >
              {t.stopBtn}
            </button>
            <button
              type="button"
              className="stop"
              disabled={!canAct}
              title={t.legendForceStop}
              onClick={() => void handleBulk("forcestop")}
            >
              {t.forceStopBtn}
            </button>
            {closeRetireButtons}
            <button type="button" className="selho" disabled={busy} title={t.hoHint} onClick={handleSelectNeedsHo}>
              {t.selectNeedsHo}
            </button>
            <button type="button" className="selho" disabled={busy} title={t.attentionHint} onClick={handleSelectAttention}>
              {t.selectAttention}
            </button>
            <button type="button" className="selho" disabled={busy} title={t.windowlessSelectHint} onClick={handleSelectWindowless}>
              {t.selectWindowless}
            </button>
            <button type="button" className="selho" disabled={busy} title={t.mirrorAllHint} onClick={() => void handleOpenRemoteMirrors()}>
              {t.mirrorAllBtn}
            </button>
            {remoteHosts.map((h) => (
              <button key={h} type="button" className="retire" disabled={busy} title={t.closeRemoteHint} onClick={() => handleCloseRemoteHost(h)}>
                {t.closeRemoteBtn(h)}
              </button>
            ))}
          </>
        )}
        {tab === "registered" && (
          <>
            <button
              type="button"
              className="start"
              disabled={!canAct}
              title={t.legendBulkStart}
              onClick={() => void handleBulk("start")}
            >
              {t.bulkStartBtn}
            </button>
            {closeRetireButtons}
          </>
        )}
        <span className="bulkmsg">{message}</span>
      </div>
      <TabHint>
        <div className="legend">
          {legendRows.map(([k, v], i) => (
            <Fragment key={k}>
              {i > 0 && <br />}
              <b>{k}</b> — {v}
            </Fragment>
          ))}
        </div>
      </TabHint>
    </>
  );
}
