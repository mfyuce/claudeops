/**
 * Reviewer identity panel (steward role `reviewer`, `/api/steward/review/*`): project x model matrix, pool toggles,
 * manual runs, running jobs, review file viewer and the findings flow (verify / approve / reject / export).
 * Shown by `StewardTab` instead of the normal project panels. No timer of its own: `refreshKey` is the parent's
 * `data.steward` WS-slice key, a change re-fetches; every write re-fetches once.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  apiReviewCancel,
  apiReviewExport,
  apiReviewFinding,
  apiReviewLessonResend,
  apiReviewPool,
  apiStewardConfig,
  apiReviewRun,
  apiReviewBulk,
  apiReviewVerify,
  apiReviewWhere,
  getReviewFile,
  getReviewFindings,
  getReviewLessons,
  getReviewRuns,
  getReviewState,
} from "../api/client";
import { describeApiError } from "../api/errors";
import { friendlyError } from "../api/ucliErrors";
import { ErrorBox } from "./shared/ErrorBox";
import { NumberSetting } from "./shared/NumberSetting";
import { TextSetting } from "./shared/TextSetting";
import { useLang } from "../i18n/LangContext";
import { showToast } from "../state/toast";
import type { ReviewFinding, ReviewLesson, ReviewRemoteProject, ReviewPair, ReviewRun, ReviewStateResult } from "../api/types";
import { ReviewChatModal } from "./ReviewChatModal";
import { Pagination } from "./shared/Pagination";
import { usePagination } from "../hooks/usePagination";
import { matchesText } from "./shared/searchFilter";

type ReviewSub = "board" | "where" | "lessons" | "findings" | "settings";

const STATUS_COLOR: Record<string, string> = {
  done: "#2e9d57",
  partial: "#d19a1e",
  error: "#d1453b",
  model_fallback: "#c4631f",
  limit: "#8b6bd1",
  running: "#3b82d1",
};
const LESSON_COLOR: Record<string, string> = {
  pending: "#8a8f98",
  sent: "#3b82d1",
  stale: "#d19a1e",
  failed: "#d1453b",
  done: "#2e9d57",
};
const FINDING_STATES = ["new", "verify_sent", "verified", "refuted", "unclear", "approved", "rejected", "exported", "dup"];
const DONE_STATES = ["exported", "rejected", "dup"];   // işlenmiş bulgular: "tüm durumlar"da gizli

function when(ts: number | undefined, never: string): string {
  if (!ts) return never;
  const d = new Date(ts * 1000);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

const card: React.CSSProperties = { border: "1px solid var(--border)", borderRadius: 8, padding: ".5rem .7rem", background: "var(--panel)" };

function WhereRow({
  rp,
  busy,
  t,
  onApply,
}: {
  rp: ReviewRemoteProject;
  busy: boolean;
  t: ReturnType<typeof useLang>["t"];
  onApply: (project: string, where: string, path: string) => void;
}) {
  const [where, setWhere] = useState(rp.where);
  const [path, setPath] = useState(rp.local_path);
  return (
    <div className="opts">
      <span style={{ minWidth: "9rem" }}>
        <b>{rp.project}</b> <span className="opts-hint">@{rp.host}</span>
      </span>
      <select value={where} disabled={busy} aria-label={rp.project} onChange={(e) => setWhere(e.target.value)}>
        <option value="ask">{t.rvWhereAsk}</option>
        <option value="local">{t.rvWhereLocal}</option>
        <option value="remote">{t.rvWhereRemote}</option>
        <option value="off">{t.rvWhereOff}</option>
      </select>
      {where === "local" && (
        <input type="text" value={path} placeholder={t.rvWhereLocalPath} style={{ flex: 1, minWidth: "10rem" }} onChange={(e) => setPath(e.target.value)} />
      )}
      <button
        type="button"
        disabled={busy || (where === rp.where && (where !== "local" || path === rp.local_path))}
        onClick={() => onApply(rp.project, where, where === "local" ? path : "")}
      >
        {t.rvWhereApply}
      </button>
    </div>
  );
}

export function ReviewPanel({ sid, refreshKey, search = "" }: { sid: string; refreshKey: string; search?: string }) {
  const { t, lang } = useLang();
  const [st, setSt] = useState<ReviewStateResult | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [newProject, setNewProject] = useState("");
  const [file, setFile] = useState<{ path: string; text: string; truncated: boolean } | null>(null);
  const [fProject, setFProject] = useState("");
  const [fState, setFState] = useState("");
  const [findings, setFindings] = useState<ReviewFinding[]>([]);
  const [runs, setRuns] = useState<ReviewRun[]>([]);
  const [lessons, setLessons] = useState<ReviewLesson[]>([]);
  const [lessonTarget, setLessonTarget] = useState("");
  const [showDoneLessons, setShowDoneLessons] = useState(false);
  const [openRun, setOpenRun] = useState<ReviewRun | null>(null);
  const [sub, setSub] = useState<ReviewSub>("board");
  const sidRef = useRef(sid);
  const loadSeq = useRef(0); // yalnız en son yükleme sonucu uygulanır (süzgeç hızlı değişirse eski yanıt ezmesin)
  useEffect(() => {
    sidRef.current = sid;
  }, [sid]);

  const load = useCallback(
    () => {
      const seq = ++loadSeq.current;
      return Promise.all([getReviewState(sid), getReviewFindings(sid, fProject, fState), getReviewRuns(), getReviewLessons(sid)]).then(
        ([s, f, rr, ls]) => {
          if (sidRef.current !== sid || seq !== loadSeq.current) return;
          if (s.ok) {
            setSt(s);
            setError("");
          } else setError(s.error || t.requestFailed);
          if (f.ok) setFindings((f.findings ?? []).filter((x) => fState !== "" || !DONE_STATES.includes(x.state)));   // işlenmiş (exported/rejected/dup) bulgular "tüm durumlar"da gizli; yalnız o durum seçilince görünür
          if (rr.ok) setRuns((rr.runs ?? []).filter((r) => r.sid === sid));
          if (ls.ok) {
            setLessons(ls.lessons ?? []);
            setLessonTarget(ls.target ?? "");
          }
        },
        (e: unknown) => {
          if (sidRef.current !== sid || seq !== loadSeq.current) return;
          setError(friendlyError(describeApiError(e, t), lang));
        },
      );
    },
    [sid, fProject, fState, t, lang],
  );
  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  async function act(fn: () => Promise<{ ok: boolean; error?: string }>, okText?: string, after?: () => void) {
    if (busy) return;
    setBusy(true);
    try {
      const r = await fn();
      if (!r.ok) showToast(r.error || t.requestFailed);
      else {
        if (okText) showToast(okText, "success");
        after?.();
      }
    } catch (e) {
      showToast(describeApiError(e, t));
    } finally {
      setBusy(false);
      void load();
    }
  }

  async function openFile(path: string) {
    try {
      const r = await getReviewFile(sid, path);
      if (r.ok) setFile({ path: r.path ?? path, text: r.text ?? "", truncated: !!r.truncated });
      else showToast(r.error || t.requestFailed);
    } catch (e) {
      showToast(describeApiError(e, t));
    }
  }

  const targets = st?.targets ?? [];
  const running = st?.running ?? [];
  const projects = (st?.pool ?? []).map((r) => r.project);
  const exportProjects = Array.from(new Set(findings.filter((f) => f.state === "approved").map((f) => f.project)));
  const visibleLessons = lessons.filter((l) => showDoneLessons || l.status !== "done").slice().reverse();
  // Top search box (case- and Turkish-letter-insensitive) filters these lists too; sub-tab counters follow it.
  const sq = search.trim();
  const fPool = (st?.pool ?? []).filter((r) => matchesText([r.project, r.source], sq));
  const fWhere = (st?.remote_projects ?? []).filter((r) => matchesText([r.project, r.host, r.where, r.local_path], sq));
  const fLessons = visibleLessons.filter((l) => matchesText([l.line, l.status, l.ack, l.note, l.session], sq));
  const fFindings = findings.filter((f) => matchesText([f.project, f.ref, f.severity, f.title, f.where, f.body, f.state, f.verdict], sq));
  const poolPg = usePagination(fPool);
  const wherePg = usePagination(fWhere);
  const lessonPg = usePagination(fLessons);
  const findingPg = usePagination(fFindings);

  function Cell({ project, tk, mode, model, pair }: { project: string; tk: string; mode: string; model: string; pair: ReviewPair | null | undefined }) {
    const status = pair?.status ?? "";
    // `runs` is newest-first (io path ends in the timestamp, sorted descending), so `find` yields the latest run.
    const lastRun = runs.find((r) => r.project === project && `${r.mode}/${r.model}` === tk);
    const color = STATUS_COLOR[status];
    return (
      <td style={{ whiteSpace: "nowrap" }}>
        <span
          className="cli-badge"
          style={color ? { borderColor: color, color } : undefined}
          title={[status, pair?.error, pair?.label_seen ? `label: ${pair.label_seen}` : ""].filter(Boolean).join(" · ") || undefined}
        >
          {status || "—"} {when(pair?.finished_at ?? pair?.started_at, t.rvNever)}
        </span>{" "}
        {pair?.file && (
          <button type="button" className="linkbtn" title={t.rvOpenFile} onClick={() => void openFile(pair.file as string)}>
            ⎘
          </button>
        )}
        {lastRun && (
          <button type="button" className="linkbtn" title={t.rvChat} onClick={() => setOpenRun(lastRun)}>
            💬
          </button>
        )}
        <button
          type="button"
          className="linkbtn"
          title={`${t.rvRunTitle}: ${tk}`}
          disabled={busy || status === "running" || running.includes(`${project}|${tk}`)}
          onClick={() => void act(() => apiReviewRun(sid, project, mode, model), t.rvDone)}
        >
          ▶
        </button>
      </td>
    );
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: ".8rem", minWidth: 0 }}>
      <h3 style={{ margin: 0 }}>{t.rvTitle}</h3>
      <span className="opts-hint">{t.rvDesc}</span>
      {!st && !error && <div className="opts-hint" role="status">…</div>}
      {st && !st.enabled && <div className="warn-banner">{t.rvOff}</div>}
      {error && <ErrorBox text={error} />}

      <div className="tabs">
        <button type="button" className={sub === "board" ? "active" : ""} onClick={() => setSub("board")}>
          {t.rvSubBoard} ({sq ? fPool.length : (st?.pool.length ?? 0)})
        </button>
        <button type="button" className={sub === "where" ? "active" : ""} onClick={() => setSub("where")}>
          {t.rvWhereTitle} ({sq ? fWhere.length : (st?.remote_projects ?? []).length})
        </button>
        <button type="button" className={sub === "lessons" ? "active" : ""} onClick={() => setSub("lessons")}>
          {t.rvLessons} ({sq ? fLessons.filter((l) => l.status !== "done").length : lessons.filter((l) => l.status !== "done").length})
        </button>
        <button type="button" className={sub === "findings" ? "active" : ""} onClick={() => setSub("findings")}>
          {t.rvFindings} ({sq ? fFindings.length : findings.length})
        </button>
        <button type="button" className={sub === "settings" ? "active" : ""} onClick={() => setSub("settings")}>
          {t.rvSubSettings}
        </button>
      </div>

      {sub === "board" && (
        <>
      {st && fPool.length === 0 && <span className="opts-hint">{sq && st.pool.length ? t.noSearchMatches : t.rvNoPool}</span>}
      {st && targets.length === 0 && <span className="opts-hint">{t.rvNoTargets}</span>}
      {st && st.pool.length > 0 && (
        <span className="opts-hint">{t.rvSummary(st.pool.filter((r) => r.enabled).length, st.pool.length, running.length, targets.length)}</span>
      )}
      {st && fPool.length > 0 && (
        <div className="tablewrap" style={{ overflowX: "auto" }}>
          <table>
            <thead>
              <tr>
                <th>{t.rvEnabled}</th>
                <th>{t.rvProject}</th>
                {targets.map((tg) => (
                  <th key={tg.key} title={tg.key}>
                    {tg.mode}:{tg.slug || tg.model}{tg.effort ? `@${tg.effort}` : ""}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {poolPg.pageItems.map((row) => (
                <tr key={row.project}>
                  <td>
                    <input
                      type="checkbox"
                      checked={row.enabled}
                      disabled={busy}
                      aria-label={`${t.rvEnabled}: ${row.project}`}
                      onChange={(e) => void act(() => apiReviewPool(sid, e.target.checked ? "enable" : "disable", row.project))}
                    />
                  </td>
                  <td style={{ whiteSpace: "nowrap" }}>
                    <b>{row.project}</b>
                    {row.complete && (
                      <span className="cli-badge" style={{ marginLeft: ".3rem", borderColor: STATUS_COLOR.done, color: STATUS_COLOR.done }}>
                        ✓ {t.rvComplete}
                      </span>
                    )}{" "}
                    <button
                      type="button"
                      className="linkbtn"
                      title={t.rvOnlyTip}
                      disabled={busy || (row.enabled && st.pool.every((o) => o.project === row.project || !o.enabled))}
                      onClick={() =>
                        void act(() => apiReviewPool(sid, "only", row.project))
                      }
                    >
                      {t.rvOnly}
                    </button>{" "}
                    {row.enabled && (
                      <button
                        type="button"
                        className="linkbtn"
                        disabled={busy}
                        aria-pressed={!!row.focus}
                        title={lang === "tr" ? "Odak: işi olan odak projeler sırada her zaman öne geçer" : "Focus: focused projects with work left always go first in the queue"}
                        onClick={() => void act(() => apiReviewPool(sid, row.focus ? "unfocus" : "focus", row.project))}
                      >
                        {row.focus ? "★" : "☆"} {lang === "tr" ? "odak" : "focus"}
                      </button>
                    )}{" "}
                    <button type="button" className="linkbtn" disabled={busy} onClick={() => void act(() => apiReviewPool(sid, "remove", row.project))}>
                      {t.rvRemove}
                    </button>
                  </td>
                  {targets.map((tg) => (
                    <Cell key={tg.key} project={row.project} tk={tg.key} mode={tg.mode} model={tg.effort ? `${tg.model}@${tg.effort}` : tg.model} pair={row.pairs[tg.key]} />
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {st && fPool.length > 0 && <Pagination page={poolPg.page} totalPages={poolPg.totalPages} onChange={poolPg.setPage} />}
        </>
      )}
      {sub === "where" && (
        <>
      {st && fWhere.length === 0 && <span className="opts-hint">{sq && (st.remote_projects ?? []).length ? t.noSearchMatches : "—"}</span>}
      {st && fWhere.length > 0 && (
        <div className="opts" style={{ flexDirection: "column", alignItems: "stretch" }}>
          <b>{t.rvWhereTitle}</b>
          {wherePg.pageItems.map((rp) => (
            <WhereRow key={`${rp.project}:${rp.where}:${rp.local_path}`} rp={rp} busy={busy} t={t} onApply={(pr, w, lp) => void act(() => apiReviewWhere(sid, pr, w, lp))} />
          ))}
        </div>
      )}
      <Pagination page={wherePg.page} totalPages={wherePg.totalPages} onChange={wherePg.setPage} />
        </>
      )}
      {sub === "board" && (
      <div className="opts">
        <input
          type="text"
          value={newProject}
          placeholder={t.rvPoolAdd}
          style={{ flex: 1, minWidth: "10rem" }}
          onChange={(e) => setNewProject(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && newProject.trim()) void act(() => apiReviewPool(sid, "add", newProject.trim()), undefined, () => setNewProject(""));
          }}
        />
        <button type="button" disabled={busy || !newProject.trim()} onClick={() => void act(() => apiReviewPool(sid, "add", newProject.trim()), undefined, () => setNewProject(""))}>
          {t.rvAddBtn}
        </button>
      </div>
      )}
      {sub === "settings" && (
        <>
      {st && (
      <div className="opts" title={t.rvAutoHint}>
        <label>
          <input
            type="checkbox"
            checked={!!st.auto_verify}
            disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_auto_verify", e.target.checked ? "on" : "off", sid), t.rvDone)}
          />{" "}
          {t.rvAutoVerify}
        </label>
        <label title={t.rvAutoApproveHint}>
          {t.rvAutoApprove}{" "}
          <select
            value={st.auto_approve ?? 0}
            disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_auto_approve", Number(e.target.value), sid), t.rvDone)}
          >
            <option value={0}>{t.rvAutoApproveOff}</option>
            <option value={1}>{t.rvAutoApproveP3}</option>
            <option value={2}>{t.rvAutoApproveP2}</option>
            <option value={3}>{t.rvAutoApproveAll}</option>
          </select>
        </label>
        <label title={t.rvAutoExportHint}>
          <input
            type="checkbox"
            checked={!!st.auto_export}
            disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_auto_export", e.target.checked ? "on" : "off", sid), t.rvDone)}
          />{" "}
          {t.rvAutoExport}
        </label>
        {!!st.manual_export_needed?.length && (
          <span className="opts-hint" title={st.manual_export_needed.map((r) => `${r.project} ${r.id} ${r.title}`).join("\n")}>
            {t.rvManualExport.replace("{n}", String(st.manual_export_needed.length))}
          </span>
        )}
      </div>
      )}
      {st && (
      <div className="opts" title={t.rvEvrenHint}>
        <span className="opts-hint">{t.rvEvrenTitle}</span>
        <label>
          <input
            type="checkbox"
            checked={!!st.evren_script}
            disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_evren_script", e.target.checked ? "read" : "off", sid), t.rvDone)}
          />{" "}
          {t.rvEvrenScript}
        </label>
        <NumberSetting label={t.rvEvrenToolCalls} value={st.max_tool_calls ?? 0} width="4.5rem"
          onSave={(n) => void act(() => apiStewardConfig("review_max_tool_calls", n, sid), t.rvDone)} />
        <NumberSetting label={t.rvEvrenContextKib} value={st.max_context_kib ?? 0} width="5rem"
          onSave={(n) => void act(() => apiStewardConfig("review_max_context_kib", n, sid), t.rvDone)} />
        <NumberSetting label={t.rvEvrenReadKib} value={st.max_read_kib ?? 0} width="5rem"
          onSave={(n) => void act(() => apiStewardConfig("review_max_read_kib", n, sid), t.rvDone)} />
      </div>
      )}

      {st && (
      <div className="opts" title={t.rvSlotsHint}>
        <span className="opts-hint">{t.rvSlotsTitle}</span>
        <TextSetting label={t.rvSlots} value={st.slots_spec ?? ""} width="16rem" placeholder="agy=2,evren=1,codex=0"
          onSave={(v) => void act(() => apiStewardConfig("review_slots", v, sid), t.rvDone)} />
        <label className="opts-hint" title={t.rvEvrenAutoHint}>
          <input type="checkbox" checked={!!st.evren_autoscale} disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_evren_autoscale", e.target.checked ? "on" : "off", sid), t.rvDone)} />{" "}
          {t.rvEvrenAuto}
        </label>
        {st.evren_autoscale && (
          <span className="opts-hint" title={t.rvEvrenAutoHint}>
            {st.evren_quota?.daily_remaining_tokens != null
              ? `${t.rvEvrenQuotaDaily}: ${(st.evren_quota.daily_remaining_tokens / 1e6).toFixed(1)}M / ${((st.evren_quota.daily_limit_tokens ?? 0) / 1e6).toFixed(0)}M · ${t.rvEvrenQuotaSlots}: ${st.evren_quota.slots ?? "?"}${st.evren_quota.backoff_level ? ` · ${t.rvEvrenQuotaBackoff}: ${st.evren_quota.backoff_level}` : ""}`
              : t.rvEvrenQuotaNone}
          </span>
        )}
        {st.copilot_quota && (st.copilot_quota.used_pct != null || st.copilot_quota.blocked_until) && (
          <span className="opts-hint" title={st.copilot_quota.block_reason ?? st.copilot_quota.detail ?? ""}>
            {t.rvCopilotQuota}: {st.copilot_quota.used_pct != null ? `%${Math.round(st.copilot_quota.used_pct)}` : "?"} / %{st.copilot_quota.stop_pct}
            {st.copilot_quota.blocked_until ? ` · ${t.rvCopilotBlockedUntil}: ${new Date(st.copilot_quota.blocked_until * 1000).toLocaleString()}` : ""}
          </span>
        )}
        <TextSetting label={t.rvAgyModels} value={st.agy_models ?? ""} width="22rem" placeholder={t.rvModelsAll}
          onSave={(v) => void act(() => apiStewardConfig("review_agy_models", v, sid), t.rvDone)} />
        <TextSetting label={t.rvEvrenModels} value={st.evren_models ?? ""} width="22rem" placeholder={t.rvModelsAll}
          onSave={(v) => void act(() => apiStewardConfig("review_evren_models", v, sid), t.rvDone)} />
        <label className="opts-hint">
          {t.rvClaudeAuth}{" "}
          <select value={st.claude_auth || "api"} disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_claude_auth", e.target.value, sid), t.rvDone)}>
            <option value="api">{t.rvClaudeAuthApi}</option>
            <option value="subscription">{t.rvClaudeAuthSub}</option>
          </select>
        </label>
        <TextSetting label={t.rvClaudeModels} value={st.claude_models ?? ""} width="26rem" placeholder={st.claude_effective ?? ""}
          onSave={(v) => void act(() => apiStewardConfig("review_claude_models", v, sid), t.rvDone)} />
      </div>
      )}
      {st && (
      <div className="opts" title={t.rvVerifierHint}>
        <span className="opts-hint">{t.rvVerifierTitle} <code>{st.verify_effective ?? ""}</code></span>
        <label className="opts-hint">
          {t.rvVerifyMode}{" "}
          <select value={st.verify_mode || "session"} disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_verify_mode", e.target.value, sid), t.rvDone)}>
            <option value="self">{t.rvVerifyModeSelf}</option>
            <option value="session">{t.rvVerifyModeSession}</option>
          </select>
        </label>
        <label className="opts-hint">
          {t.rvVerifyProvider}{" "}
          <select value={st.verify_provider || "claude"} disabled={busy}
            onChange={(e) => void act(() => apiStewardConfig("review_verify_provider", e.target.value, sid), t.rvDone)}>
            {["claude", "codex", "evren", "agy"].map((v) => <option key={v} value={v}>{v}</option>)}
          </select>
        </label>
        <TextSetting label={t.rvVerifyModel} value={st.verify_model ?? ""} width="14rem" placeholder={t.rvVerifyModelDefault}
          onSave={(v) => void act(() => apiStewardConfig("review_verify_model", v, sid), t.rvDone)} />
</div>
      )}
        </>
      )}

      {sub === "board" && (
        <>
      <h4 style={{ margin: 0 }}>{t.rvRunning}</h4>
      {running.length === 0 && <span className="opts-hint">{t.rvNoRunning}</span>}
      {running.length > 0 && (
        <div className="opts">
          {running.map((k) => (
            <span key={k} className="cli-badge" style={{ borderColor: STATUS_COLOR.running, color: STATUS_COLOR.running, overflowWrap: "anywhere" }}>
              {k}
            </span>
          ))}
          <button type="button" className="retire" disabled={busy} onClick={() => void act(() => apiReviewCancel(sid, ""), t.rvDone)}>
            {t.rvCancelAll}
          </button>
          {Array.from(new Set(running.map((k) => k.split("|")[0]))).map((p) => (
            <button key={p} type="button" disabled={busy} onClick={() => void act(() => apiReviewCancel(sid, p), t.rvDone)}>
              {t.rvCancel} {p}
            </button>
          ))}
        </div>
      )}
        </>
      )}

      {file && (
        <div style={card}>
          <div className="opts">
            <b style={{ overflowWrap: "anywhere" }}>{file.path}</b>
            {file.truncated && <span className="legend">{t.rvTruncated}</span>}
            <button type="button" onClick={() => setFile(null)}>
              {t.rvFileClose}
            </button>
          </div>
          <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: "28rem", overflow: "auto", margin: ".4rem 0 0" }}>{file.text}</pre>
        </div>
      )}

      {sub === "lessons" && (
        <>
      <h4 style={{ margin: 0 }}>
        {t.rvLessons}
        {lessonTarget ? ` → ${lessonTarget}` : ""}
      </h4>
      <span className="opts-hint">{t.rvLessonsDesc}</span>
      {fLessons.length === 0 && <span className="opts-hint">{sq && lessons.length ? t.noSearchMatches : t.rvLessonsNone}</span>}
      {lessons.some((l) => l.status === "done") && (
        <button type="button" className="linkbtn" onClick={() => setShowDoneLessons((v) => !v)}>
          {showDoneLessons ? "işlenenleri gizle" : `işlenenleri göster (${lessons.filter((l) => l.status === "done").length})`}
        </button>
      )}
      {lessonPg.pageItems.map((l) => {
          const label = { pending: t.rvLessonPending, sent: t.rvLessonSent, stale: t.rvLessonStale, failed: t.rvLessonFailed, done: t.rvLessonDone }[l.status];
          return (
            <div key={l.id} style={card}>
              <div className="legend" style={{ margin: 0, overflowWrap: "anywhere" }}>
                <span className="cli-badge" style={{ borderColor: LESSON_COLOR[l.status], color: LESSON_COLOR[l.status] }}>
                  {label}
                  {l.status === "done" && l.ack ? ` · ${l.ack}` : ""}
                </span>{" "}
                {l.sent_at ? when(l.sent_at, "") : ""}
                {l.fails > 0 && l.status !== "done" ? ` · ×${l.fails}` : ""}
                {l.session ? ` · ${l.session}` : ""}
              </div>
              <div style={{ margin: ".3rem 0", overflowWrap: "anywhere" }}>{l.line}</div>
              {l.note && <div className="legend" style={{ overflowWrap: "anywhere" }}>{l.note}</div>}
              {l.status !== "pending" && (
                <div className="opts">
                  <button type="button" disabled={busy} onClick={() => void act(() => apiReviewLessonResend(sid, l.id), t.rvLessonResent)}>
                    {t.rvLessonResend}
                  </button>
                </div>
              )}
            </div>
          );
        })}
      <Pagination page={lessonPg.page} totalPages={lessonPg.totalPages} onChange={lessonPg.setPage} />
        </>
      )}

      {sub === "findings" && (
        <>
      <h4 style={{ margin: 0 }}>{t.rvFindings}</h4>
      <div className="opts">
        <select value={fProject} onChange={(e) => setFProject(e.target.value)} aria-label={t.rvProject}>
          <option value="">{t.rvAllProjects}</option>
          {projects.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
        <select value={fState} onChange={(e) => setFState(e.target.value)} aria-label="state">
          <option value="">{t.rvAllStates}</option>
          {FINDING_STATES.map((s) => (
            <option key={s} value={s}>
              {s}
            </option>
          ))}
        </select>
        {fProject && (
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void act(() => apiReviewVerify(sid, fProject, findings.filter((f) => ["new", "verify_sent", "unclear"].includes(f.state)).map((f) => f.id)), t.rvVerifySent)
            }
          >
            {t.rvVerify}
          </button>
        )}
        {findings.some((f) => f.state === "verified" && (!fProject || f.project === fProject)) && (
          <button
            type="button"
            disabled={busy}
            onClick={() => void act(() => apiReviewBulk(sid, "approve", fProject), t.rvApproveAllDone)}
          >
            {t.rvApproveAll}
          </button>
        )}
        {exportProjects.map((p) =>
          (["todo", "tbd"] as const).map((kind) => (
            <button key={`${p}-${kind}`} type="button" disabled={busy} onClick={() => void act(async () => {
              const r = await apiReviewExport(sid, p, kind);
              const n = r.skipped_sensitive?.length ?? 0;
              if (n > 0) showToast(`${n} ${t.rvSkippedSensitive}: ${p}`);
              return r;
            }, `${t.rvExported}: ${p}`)}>
              {p}: {kind === "todo" ? t.rvExportTodo : t.rvExportTbd}
            </button>
          )),
        )}
      </div>
      {fFindings.length === 0 && <span className="opts-hint">{sq && findings.length ? t.noSearchMatches : t.rvNoFindings}</span>}
      {findingPg.pageItems.map((f) => (
        <div key={f.id} style={card}>
          <div className="legend" style={{ margin: 0, overflowWrap: "anywhere" }}>
            <b>{f.project}</b> · {f.ref} · {f.severity} · <span className="cli-badge">{f.state}</span>
            {f.where ? ` · ${f.where}` : ""}
          </div>
          <div style={{ margin: ".3rem 0", overflowWrap: "anywhere" }}>{f.title}</div>
          {f.verdict && <div className="legend" style={{ overflowWrap: "anywhere" }}>{f.verdict}</div>}
          <div className="opts">
            <button type="button" className="linkbtn" onClick={() => void openFile(f.review_file)}>
              {t.rvOpenFile}
            </button>
            <button
              type="button"
              disabled={busy || !["new", "verify_sent", "unclear"].includes(f.state)}
              onClick={() => void act(() => apiReviewVerify(sid, f.project, [f.id]), t.rvVerifySent)}
            >
              {t.rvVerify}
            </button>
            <button
              type="button"
              className="go"
              disabled={busy || !["verified", "unclear"].includes(f.state)}
              title={f.state === "refuted" ? t.rvRefutedHint : undefined}
              onClick={() => void act(() => apiReviewFinding(sid, f.id, "approve"))}
            >
              {t.rvApprove}
            </button>
            <button
              type="button"
              className="retire"
              disabled={busy || !["new", "verify_sent", "verified", "refuted", "unclear"].includes(f.state)}
              onClick={() => void act(() => apiReviewFinding(sid, f.id, "reject"))}
            >
              {t.rvReject}
            </button>
          </div>
        </div>
      ))}
      <Pagination page={findingPg.page} totalPages={findingPg.totalPages} onChange={findingPg.setPage} />
        </>
      )}
      {openRun && <ReviewChatModal key={openRun.io} run={openRun} onClose={() => setOpenRun(null)} />}
    </div>
  );
}
