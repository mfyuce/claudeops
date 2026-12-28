/**
 * Replaces `runningRow()` (web.py ~1730-1760). Column order (`<td>`s)
 * must stay exactly as below — `global.css`'s `.runtab th:nth-child(3)`/
 * `:nth-child(7)` mobile-hiding rules depend on it (see the file header
 * comment in `styles/global.css`).
 *
 * The terminal button just flips `openTerminalFor` in `App` (via
 * `onToggleTerminal`) — no modal exists yet (plan Sequencing step 8).
 * Deliberately NOT rendering any placeholder/inline terminal UI here, per
 * the plan: "leave `openTerminalFor` truly unused downstream".
 */

import { LabelChips } from "../shared/LabelChips";
import { useState } from "react";
import { apiTermMirrorWindow, apiTermOpenWindow } from "../../api/client";
import { describeApiError } from "../../api/errors";
import { friendlyError } from "../../api/ucliErrors";
import { showToast } from "../../state/toast";
import { useLang } from "../../i18n/LangContext";
import { useStatusContext } from "../../state/StatusContext";
import { LOCAL_HOST, rowKey } from "../../state/hosts";
import type { ReviewRun, SessionInfo } from "../../api/types";
import { ReviewChatModal } from "../ReviewChatModal";
import type { SelectionControls } from "../../state/selection";
import type { TabKey } from "../../state/tabs";
import { CwdCell } from "../shared/CwdCell";
import { effectiveModel } from "../shared/effectiveModel";
import { isProtectedName } from "../shared/protectedNames";
import { CacheBadge } from "../shared/CacheBadge";
import { ContextBadge } from "../shared/ContextBadge";
import { UsageTotalBadge } from "../shared/UsageTotalBadge";
import { PhaseBadge } from "../shared/PhaseBadge";
import { FailedTurnsBadge } from "../shared/FailedTurnsBadge";
import { UsageBadge } from "../shared/UsageBadge";
import { AdoptRow } from "./AdoptRow";
import { UcliAskBox } from "./UcliAskBox";
import { UcliChecksMode } from "./UcliChecksMode";
import { HoCell } from "./HoCell";
import { OptionsRow } from "./OptionsRow";

const RUNNING_ROW_COLSPAN = 10;

interface SessionRowProps {
  session: SessionInfo;
  selection: SelectionControls;
  /** Bu (kayıtsız) satır koşan bir review sürecine aitse: devral yerine salt-okunur izle. */
  reviewRun?: ReviewRun;
  isOptionsOpen: boolean;
  onToggleOptions: () => void;
  isAdoptOpen: boolean;
  onToggleAdopt: () => void;
  onToggleTerminal: (host: string, name: string) => void;
  onSwitchTab: (tab: TabKey) => void;
}

export function SessionRow({
  session,
  selection,
  reviewRun,
  isOptionsOpen,
  onToggleOptions,
  isAdoptOpen,
  onToggleAdopt,
  onToggleTerminal,
  onSwitchTab,
}: SessionRowProps) {
  const { t, lang } = useLang();
  const { data, refresh } = useStatusContext();
  const [openingWindow, setOpeningWindow] = useState(false);
  const [openingMirror, setOpeningMirror] = useState(false);
  const [watching, setWatching] = useState(false);

  // `diag.windowless` is inherently LOCAL-only (the aggregator's own
  // gnome-terminal-window bookkeeping) — a remote session's host may well
  // have its own windowless sessions, but this panel has no visibility into
  // that host's diag state, so never show the badge for a non-local row.
  const windowless = session.host === LOCAL_HOST && session.tmux && !!data?.diag.windowless?.includes(session.name);

  // `session.model` roster/instance KAYDINDAKİ ("sonraki başlatmada kullanılacak") model;
  // çalışan session'ın GERÇEKTE kullandığı model `live_model` (claude için jsonl'daki canlı
  // değer, aksi halde cmdline'daki). Tablo çalışanın gerçeğini göstermeli (TODO.md 2026-10-09:
  // vc20261008 canlıda sonnet-5-5'e geçirilmişti, tablo kayıttaki haiku'yu basıyordu).
  const shownModel = effectiveModel(session);
  const modelDiffers = session.running && !!session.live_model && !!session.model && session.live_model !== session.model;
  const waitingMinutes = session.waiting_since ? Math.max(0, Math.floor((Date.now() / 1000 - session.waiting_since) / 60)) : null;

  async function handleOpenWindow() {
    setOpeningWindow(true);
    try {
      const res = await apiTermOpenWindow({ name: session.name, host: session.host, lang });
      if (!res.ok) showToast(`${session.name}: ${res.error}`);
    } catch (e) {
      showToast(friendlyError(describeApiError(e, t), lang));
    } finally {
      setOpeningWindow(false);
    }
    refresh();
  }

  // A remote session has no terminal window on THIS desktop (the existing "open window" acts on the
  // host where the session runs). The mirror button opens a live read-only `cops watch` window here.
  const mirrorable = session.host !== LOCAL_HOST && session.tmux;

  async function handleOpenMirror() {
    setOpeningMirror(true);
    const label = `${session.host}:${session.name}`;
    try {
      const res = await apiTermMirrorWindow({ name: session.name, host: session.host, lang });
      if (!res.ok) showToast(`${label}: ${res.error}`);
      else if (res.already_open) showToast(t.mirrorAlreadyOpen(label, !!res.focused), "info");
      else showToast(t.mirrorOpened(label), "success");
    } catch (e) {
      showToast(friendlyError(describeApiError(e, t), lang));
    } finally {
      setOpeningMirror(false);
      refresh();
    }
  }

  return (
    <>
      <tr>
        <td className="selcell">
          <input
            type="checkbox"
            checked={selection.selected.has(rowKey(session))}
            onChange={(e) => selection.toggle(rowKey(session), e.target.checked)}
          />
        </td>
        <td className="namecell">
          {session.name}
          {session.host === LOCAL_HOST && <LabelChips projectKey={session.label_key ?? session.name} labels={session.labels} />}
          <div className="mobile-meta">
            {shownModel} · {session.cli} · {session.cpu != null ? `${session.cpu.toFixed(1)}%` : "—"}
          </div>
          {session.instance && session.blueprint && (
            <span className="cli-badge" style={{ whiteSpace: "nowrap" }} title={t.instanceBadgeHint(session.blueprint)}>
              ↳ {session.blueprint}
            </span>
          )}
          {session.host !== LOCAL_HOST && (
            <span className="cli-badge" title={t.hostBadgeHint(session.host)}>
              {session.host}
            </span>
          )}
          {session.owner && (
            <span className="cli-badge" title={t.ownerBadgeHint(session.owner)}>
              @{session.owner}
            </span>
          )}
          {isProtectedName(session.name) && (
            <span className="unreg-badge" title={t.protectedHint}>
              {t.protectedBadge}
            </span>
          )}
          {session.registered === false && (
            <span className="unreg-badge" title={session.inside ? t.insideHint(session.inside) : t.unregHint}>
              {t.unregBadge}
            </span>
          )}
          {windowless && (
            <span className="unreg-badge" title={t.windowlessHint}>
              {t.windowlessBadge}
            </span>
          )}
          {session.inside && (
            <span className="unreg-badge inside-badge" title={t.insideHint(session.inside)}>
              {t.insideBadge(session.inside)}
            </span>
          )}
          {session.no_terminal && (
            <span className="unreg-badge" title={t.noTerminalHint}>
              {t.noTerminalBadge}
            </span>
          )}
          {session.idle_spin && (
            <span className="unreg-badge" title={t.idleSpinHint}>
              {t.idleSpinBadge}
            </span>
          )}
          {session.waiting_for && (
            <span className="unreg-badge" title={t.waitingHint(session.waiting_for, waitingMinutes)}>
              {t.waitingBadge}
            </span>
          )}
          {session.usage && <UsageBadge usage={session.usage} />}
          {session.phase && <PhaseBadge phase={session.phase} />}
          {session.failed_turns && <FailedTurnsBadge failed={session.failed_turns} />}
          {session.cache && <CacheBadge cache={session.cache} />}
          {session.context && <ContextBadge context={session.context} />}
          {session.usage_total && <UsageTotalBadge usage={session.usage_total} />}
          {/* ucli rozetleri isim hücresinde: cli sütunu <=640px'te gizli, burada dar ekranda da görünür */}
          {session.cli === "ucli" && session.live_effort && (
            <span className="cli-badge" title="Düşünme düzeyi (çalışan süreçten) / reasoning effort of the running process">
              {session.live_effort}
            </span>
          )}
          {session.cli === "ucli" && session.ucli_flags?.write && (
            <span className="cli-badge" title="Yazma izni açık / file writes allowed (--allow-edit)">
              ✎
            </span>
          )}
          {session.cli === "ucli" && session.ucli_flags?.exec && (
            <span className="cli-badge" title="Komut çalıştırma açık / command exec allowed (--allow-exec)">
              exec
            </span>
          )}
          {session.cli === "ucli" && session.ucli_flags?.max_cost_usd != null && (
            <span className="cli-badge" title="Tur başına USD tavanı / per-turn USD cap (--max-cost-usd)">
              ≤${session.ucli_flags.max_cost_usd}
            </span>
          )}
          {session.cli === "ucli" && session.ucli_flags?.checks && <UcliChecksMode name={session.name} host={session.host} />}
          {session.cli === "ucli" && session.ucli_flags?.ask && session.host === LOCAL_HOST && <UcliAskBox name={session.name} />}
        </td>
        <td title={modelDiffers ? t.modelLiveDiffersHint(session.model) : undefined}>
          {shownModel}
          {modelDiffers && <span style={{ opacity: 0.55 }}> *</span>}
        </td>
        <td>
          <span className="cli-badge">{session.cli}</span>
        </td>
        <td>
          <span
            className={`dot ${session.busy ? "busy" : "on"}`}
            title={session.busy == null ? undefined : session.busy ? t.busyHint : t.idleHint}
          />
          {t.pidWord}
          {session.pid}
        </td>
        <td>{session.cpu != null ? session.cpu.toFixed(1) : "—"}</td>
        <HoCell session={session} />
        <td>{session.kind || "—"}</td>
        <CwdCell cwd={session.cwd} name={session.name} />
        <td>
          <div className="actioncell">
            {session.registered === false && reviewRun ? (
              <>
                <span className="cli-badge" title={t.rvWatchTitle}>review · {reviewRun.project}</span>
                <button type="button" className="start" title={t.rvWatchTitle} onClick={() => setWatching(true)}>
                  {t.rvWatchBtn}
                </button>
                {watching && <ReviewChatModal run={reviewRun} onClose={() => setWatching(false)} />}
              </>
            ) : session.registered === false ? (
              // shell içinde elle açılmış: devral kapat+yeniden aç demek, sunucu reddeder; sunulmaz.
              !session.inside && (
                <button type="button" className="start" onClick={onToggleAdopt}>
                  {t.adoptBtn}
                </button>
              )
            ) : (
              <button type="button" className="start" onClick={onToggleOptions}>
                {t.optionsBtn}
              </button>
            )}
            {session.tmux && (
              <button type="button" className="start" onClick={() => onToggleTerminal(session.host, session.name)}>
                {t.terminalBtn}
              </button>
            )}
            {mirrorable && (
              <button
                type="button"
                className="start"
                disabled={openingMirror}
                title={t.mirrorBtnHint(session.host)}
                onClick={() => void handleOpenMirror()}
              >
                {/* Open/closed marker: only when the backend knows (`mirror_open` absent = unknown, never "closed"). */}
                {typeof session.mirror_open === "boolean" && (
                  <span
                    className={`dot ${session.mirror_open ? "on" : "off"}`}
                    title={session.mirror_open ? t.mirrorStateOpen : t.mirrorStateClosed}
                  />
                )}
                {openingMirror ? t.openingMirror : t.mirrorBtn}
              </button>
            )}
            {windowless && (
              <button
                type="button"
                className="start"
                disabled={openingWindow}
                title={t.windowlessHint}
                onClick={() => void handleOpenWindow()}
              >
                {openingWindow ? t.openingWindow : t.openWindowBtn}
              </button>
            )}
          </div>
        </td>
      </tr>
      {session.registered === false && !session.inside && isAdoptOpen && (
        <AdoptRow session={session} colspan={RUNNING_ROW_COLSPAN} onClose={onToggleAdopt} />
      )}
      {session.registered !== false && isOptionsOpen && (
        <OptionsRow session={session} colspan={RUNNING_ROW_COLSPAN} onClose={onToggleOptions} onSwitchTab={onSwitchTab} />
      )}
    </>
  );
}
