/**
 * Replaces `unifiedOptsRow()` (web.py ~1971-1999) — and structurally
 * eliminates the `optsChoice` shadow-state dict that existed *only* to
 * survive `render()`'s `innerHTML=` wipe every ~4s. Everything in this
 * row's in-progress selection is plain local `useState`, initialized
 * fresh from `session`/`StatusContext` on mount, full stop — no
 * module-level or parent-level dict keyed by session name anywhere.
 * Reopening the row (the parent unmounts/remounts this component — see
 * `RunningTab`/`RegisteredTab`'s `openOptionsFor === name` conditional
 * render) starts fresh, same as the original's `optsChoice[name] = null`
 * on close.
 *
 * This is THE core regression check the whole rewrite exists for: type
 * into the free-text "other model" input, wait through a background
 * `StatusContext` update (the 4s poll) — since that poll only changes
 * `StatusContext`'s `data` and this component's position in the tree
 * never changes, React never unmounts it, so `modelOther` survives
 * untouched. See the top-level README/handover notes for how this was
 * actually observed against the real backend, not just reasoned about.
 */

import { useEffect, useState } from "react";
import { apiNewChat, apiStart, apiStop } from "../../api/client";
import { callAction, describeApiError, describeResError } from "../../api/errors";
import { friendlyError } from "../../api/ucliErrors";
import { offerCapRetry } from "../../state/capRetry";
import { TabHint } from "../shared/TabHint";
import { useEscapeKey } from "../shared/useEscapeKey";
import { showToast } from "../../state/toast";
import { useLang } from "../../i18n/LangContext";
import { useStatusContext } from "../../state/StatusContext";
import { cliListFor, cliOptionsFor, LOCAL_HOST } from "../../state/hosts";
import type { SessionInfo } from "../../api/types";
import type { TabKey } from "../../state/tabs";
import { effectiveModel } from "../shared/effectiveModel";
import { CliFields, OTHER_MODEL_VALUE } from "./CliFields";
import { EMPTY_UCLI_START, serviceEffortLevels, toCliOpts, UcliStartOpts, type UcliPreset, type UcliStartState } from "./UcliStartOpts";
import { defaultEffort, defaultModel, defaultPermissionMode } from "./cliDefaults";

type Mode = "resume" | "reset" | "newchat" | "restart";

interface OptionsRowProps {
  session: SessionInfo;
  colspan: number;
  onClose: () => void;
  /** `runDiagAfterFailure`'s cross-tab jump needs the tab switcher `App`
   * owns — threaded down through `RunningTab`/`RegisteredTab`. */
  onSwitchTab: (tab: TabKey) => void;
}

/** Original: `d.getFullYear() + String(d.getMonth()+1).padStart(2,'0') +
 * String(d.getDate()).padStart(2,'0')` (web.py `todayStr()`). */
function todayStr(): string {
  const d = new Date();
  return `${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, "0")}${String(d.getDate()).padStart(2, "0")}`;
}

export function OptionsRow({ session, colspan, onClose, onSwitchTab }: OptionsRowProps) {
  useEscapeKey(onClose);   // belge düzeyinde: odak diyalog dışında (düğme) kalsa da Esc kapatır
  const { t, lang } = useLang();
  const { data, refresh } = useStatusContext();

  // 2026-09-15 fix: a RUNNING session used to offer only "newchat" here — the
  // only way to get the BulkBar-equivalent of "reset" (stop + restart fresh,
  // same name) on a single row was the separate bulk button. A user reaching
  // for "restart this" via Options (the natural place to look, e.g. right
  // after a session hits READY FOR HANDOVER) had no such option and picked
  // "newchat" instead, leaving the old conversation dangling AND creating a
  // needless "<name>_1" sibling — the mechanism behind years of accumulated
  // "_1.._N" roster clutter on the SAME base (live user report, not a guess:
  // "stop and start da cli ismi eski cli ismi artı _1 şeklinde geliyor").
  // "resume" still makes no sense while running (nothing to resume into).
  //
  // 2026-09-18 follow-up (live user report on an instance, "qve20260915"):
  // "reset" reusing the SAME name was itself a footgun once the running
  // session was an instance rather than a blueprint — its whole point (per
  // the 2026-09-15 note above) was dodging permanent roster.tsv clutter,
  // but that clutter risk is gone now that instances live in instances.json
  // (cheap, browsable via History, individually "unut"-able). Reusing the
  // same name still silently drops the old conversation's reachability
  // (`resume` for that name now resumes the NEW one), which the user does
  // NOT want as the default gesture even though they don't reach for
  // "reset" often. New default is "restart": stop, THEN `/api/new-chat`
  // off the same blueprint (never touches the old record otherwise, see
  // `_new_chat`'s docstring) — old name stops and stays fully resumable
  // (Registered for a blueprint, History for an instance), new one gets
  // its own dated identity. Deliberately not plain "newchat": that leaves
  // the old one running, which left unchecked accumulates duplicate live
  // sessions on the same blueprint every time you "restart" — still
  // offered as its own choice for when running both at once is the point.
  // "reset" (same name, old conversation unreachable) stays available,
  // just no longer the default.
  // Shell içinde elle açılmış: kapat+yeniden aç claude'u kabuktan koparır (ad kabukla aynıysa açılamaz), yalnız "yeni chat".
  const nested = session.running && !!session.inside;
  const [mode, setMode] = useState<Mode>(() => (session.running ? (nested ? "newchat" : "restart") : "resume"));
  const [cli, setCli] = useState(session.cli);
  // "" = use the backend's own default (`provider.model_choices()[0]`, or the
  // session's current model on resume). TODO L73 (2026-09-02): pre-fill from
  // the user's persisted per-CLI default if they've set one — still just an
  // initial suggestion, not a lock-in; changing the dropdown overrides it for
  // this one invocation same as before.
  // Settings' `default_model` is the AGGREGATOR's own preference — a remote
  // host has no visibility into it (and vice versa), so only pre-fill for a
  // local session; a remote one starts blank and lets that host's own
  // backend default (`fallback_model` in `_start()`) take over.
  //
  // 2026-09-28 fix (live user report: a "restart" on a session whose model
  // had been switched live, e.g. ucli's own `/model`, silently landed back
  // on the aggregator's configured default instead of what was actually
  // running — claudeops has no way to learn a live in-process model switch,
  // so the session's OWN last-known model is the best available signal of
  // "what the user is currently running"). While the session is running —
  // default mode is "restart" (see above), which stops it and respawns off
  // the same blueprint — prefer that over the aggregator default; a genuinely
  // fresh "newchat" off a stopped/never-run session still gets the aggregator
  // default as before.
  //
  // 2026-10-09: a live channel now exists for claude (and cmdline for the rest):
  // `live_model` (web.py `_live_model_effort`, jsonl-verified). Prefer it over the
  // roster/instance record, which holds the model the session was last STARTED with
  // (vc20261008: record said haiku, the process had run sonnet-5-5 for hours).
  // `currentModelLabel` below deliberately keeps the REGISTERED model: the "" option
  // resolves to it on the backend.
  const [model, setModel] = useState(() => {
    if (session.host !== LOCAL_HOST) return "";
    if (session.running && effectiveModel(session)) return effectiveModel(session);
    return data?.settings.default_model?.[session.cli] ?? "";
  });
  const [modelOther, setModelOther] = useState("");
  const [permissionMode, setPermissionMode] = useState(() => defaultPermissionMode(cliOptionsFor(data, session.host, session.cli)));
  const [effort, setEffort] = useState(() => defaultEffort(cliOptionsFor(data, session.host, session.cli)));
  const [busy, setBusy] = useState(false);
  const [ucliStart, setUcliStart] = useState<UcliStartState>(EMPTY_UCLI_START);
  // effort list follows service + model (Settings table); an invalid current value is reset to the closest valid one
  const effortLevels = cli === "ucli" && session.host === LOCAL_HOST
    ? serviceEffortLevels(data?.settings.ucli_services, ucliStart.service, ucliStart.serviceModel) ?? undefined
    : undefined;
  const effortKey = effortLevels ? effortLevels.join(",") : null;
  useEffect(() => {
    if (!effortLevels || effortLevels.length === 0 || effortLevels.includes(effort)) return;
    setEffort(effortLevels.includes("medium") ? "medium" : effortLevels[effortLevels.length - 1]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effortKey, effort]);

  // `cliListFor` can come back empty for a not-yet-known/unreachable remote
  // host — always fall back to at least the session's own current cli, same
  // as the original single-host `data?.cli_list ?? [session.cli]` fallback.
  const cliListRaw = cliListFor(data, session.host);
  const cliList = cliListRaw.length ? cliListRaw : [session.cli];
  const cliOptions = cliOptionsFor(data, session.host, cli);
  const currentModelLabel =
    cli === session.cli ? session.model || defaultModel(cliOptions) : defaultModel(cliOptions);

  const modeChoices: [Mode, string][] = nested
    ? [["newchat", t.modeChoiceNewchatOnly]]
    : session.running
    ? [
        ["restart", t.modeChoiceRestart],
        ["newchat", t.modeChoiceNewchatOnly],
        ["reset", t.modeChoiceReset],
      ]
    : [
        ["resume", t.modeChoiceResume],
        ["reset", t.modeChoiceReset],
        ["newchat", t.modeChoiceNewchat],
      ];
  const modeLabels: Record<Mode, string> = {
    resume: t.modeResume,
    reset: t.modeReset,
    newchat: t.modeNewchat,
    restart: t.modeRestart,
  };

  // Deliberate, minor improvement over the original's onCliChange(): that
  // one kept whatever model/pm/effort had been chosen for the PREVIOUS
  // CLI and re-rendered the new CLI's option lists against them, which
  // usually matches nothing (a claude permission-mode string is unlikely
  // to also be a valid agy one) and silently falls back to the browser's
  // native first-option default anyway. Resetting explicitly here reaches
  // the same end state without carrying stale, CLI-incompatible values
  // through local state in between.
  function handleCliChange(newCli: string) {
    setCli(newCli);
    setModel(session.host === LOCAL_HOST ? (data?.settings.default_model?.[newCli] ?? "") : "");
    setModelOther("");
    setPermissionMode(defaultPermissionMode(cliOptionsFor(data, session.host, newCli)));
    setEffort(defaultEffort(cliOptionsFor(data, session.host, newCli)));
    setUcliStart(EMPTY_UCLI_START);
  }

  /** ucli preset: fill the model / effort fields that live here (the rest is filled in `UcliStartOpts`). */
  function applyPreset(p: UcliPreset) {
    if (p.model && ucliStart.service === "evren") {
      if (cliOptions.models.includes(p.model)) {
        setModel(p.model);
      } else {
        setModel(OTHER_MODEL_VALUE);
        setModelOther(p.model);
      }
    }
    if (p.effort && (!effortLevels || effortLevels.includes(p.effort))) setEffort(p.effort);
  }

  /** Replaces `runDiagAfterFailure(msg)` (web.py ~2723-2730) minus the
   * parts of it that reach into the Diagnostics tab's own internals
   * (`loadDiagLog()`/`doDiagTest()`) — that tab doesn't exist yet this
   * stage (plan Sequencing step 7), so this just offers the tab switch,
   * which is the structural reason `activeTab` lives in `App`. */
  function confirmDiagFollowup(message: string) {
    if (window.confirm(message + "\n\n" + t.diagRunAfterFail)) {
      onSwitchTab("diag");
    }
  }

  async function handleGo() {
    const ucliExtra = cli === "ucli" && session.host === LOCAL_HOST;
    const cliOpts = ucliExtra ? toCliOpts(ucliStart) : undefined;
    if (ucliExtra && ucliStart.service !== "evren" && (!ucliStart.serviceModel.trim() || ucliStart.serviceModel.trim() === "x-")) {
      showToast(lang === "tr" ? "Hizmet için model gir" : "Enter a model for the service");
      return;
    }
    setBusy(true);
    const resolvedModel =
      ucliExtra && ucliStart.service !== "evren"
        ? ucliStart.serviceModel.trim()
        : model === OTHER_MODEL_VALUE
          ? modelOther
          : model;
    if (mode === "newchat" || mode === "restart") {
      // "restart" is "newchat" plus a stop first (only when still running) —
      // `_new_chat` never touches the source session itself (see its
      // docstring), so without the stop the old name would keep running
      // alongside the new one, same as plain "newchat". A failed stop aborts
      // before spawning the new one rather than leaving two live sessions
      // sharing state on the same cwd.
      let stoppedByUs = false;
      // Rollback: the stop already happened, so a failed new chat (e.g. empty model list) would leave NO session (TODO 1117).
      // Best-effort: start the old name again with the server's recorded settings and say so.
      const rollback = async () => {
        if (!stoppedByUs) return;
        stoppedByUs = false;
        try {
          const r = await apiStart({ name: session.name, host: session.host, lang });
          showToast(r.ok ? t.restartRolledBack(session.name) : t.restartRollbackFailed(session.name));
        } catch {
          showToast(t.restartRollbackFailed(session.name));
        }
      };
      try {
        let stopOk = true;
        if (mode === "restart" && session.running) {
          const stopRes = await apiStop({ name: session.name, host: session.host, lang });
          stopOk = stopRes.ok;
          stoppedByUs = stopRes.ok;
          if (!stopRes.ok) showToast(`${session.name}: ${stopRes.error}`);
        }
        if (stopOk) {
          const newChatBody = {
            base: session.name,
            host: session.host,
            model: resolvedModel,
            permission_mode: permissionMode,
            effort,
            cli,
            ...(cliOpts ? { cli_opts: cliOpts } : {}),
            lang,
          };
          const res = await apiNewChat(newChatBody);
          if (res.ok) showToast(t.newChatStarted + res.name, "success");
          else if (!offerCapRetry(res, session.name, session.host, () => apiNewChat(newChatBody))) {
            const msg = `${session.name}: ${describeResError(res, t)}`;
            if (res.code === "spawn_refused") showToast(msg);     // kota/giriş reddi: tanılama sekmesi önerisi anlamsız
            else confirmDiagFollowup(msg);
            await rollback();
          }
        }
      } catch (e) {
        showToast(friendlyError(describeApiError(e, t), lang));
        await rollback();
      }
    } else {
      // "reset" while still running (modeChoices above) needs the same
      // stop-then-fresh-start sequence BulkBar's bulk "reset" already does —
      // `/api/start` alone would just fail with "already_running".
      // The cap refusal (`code: "ucli_daily_cap"`) happens AFTER the stop: the retry resends only the start.
      const startBody = {
        name: session.name,
        host: session.host,
        model: resolvedModel,
        permission_mode: permissionMode,
        effort,
        cli,
        ...(cliOpts ? { cli_opts: cliOpts } : {}),
        fresh: mode === "reset",
        lang,
      };
      await callAction(
        async () => {
          if (session.running) {
            const stopRes = await apiStop({ name: session.name, host: session.host, lang });
            if (!stopRes.ok) return stopRes;
          }
          return apiStart(startBody);
        },
        session.name,
        t,
        (msg, res) => {
          if (offerCapRetry(res, session.name, session.host, () => apiStart(startBody))) return;
          if (!res.ok && res.code === "spawn_refused") showToast(msg);
          else confirmDiagFollowup(msg);
        },
      );
    }
    // Original: unconditionally closes + refreshes after the request
    // settles, success or failure alike (`optsFor = null;
    // optsChoice[name] = null; refresh();` right after the try/catch).
    onClose();
    refresh();
  }

  return (
    <tr className="opts-row">
      <td colSpan={colspan}>
        {/* WEBUI-TODO 45: modal başlat diyalogu; arka plana tıklama / Esc kapatır. İçerik aynı (UcliStartOpts üzerine kurulu). */}
        <div className="modal-backdrop" onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}>
        <div className="opts modal-dialog" role="dialog" aria-modal="true">
          {session.running && !session.inside && <TabHint>{t.runningNote(session.name)}</TabHint>}
          {session.inside && <p className="opts-hint">{t.insideHint(session.inside)}</p>}
          <div className="modes">
            {modeChoices.map(([value, label]) => (
              <label className="mode-radio" key={value}>
                <input
                  type="radio"
                  name={`mode-${session.name}`}
                  value={value}
                  checked={mode === value}
                  onChange={() => setMode(value)}
                />{" "}
                {label}
              </label>
            ))}
          </div>
          <span className="opts-hint">
            {mode === "newchat" || mode === "restart"
              ? t.autoNameHint((session.instance && session.blueprint) || session.name, todayStr())
              : ""}
          </span>
          <label>
            {t.cliLabel}
            <select value={cli} onChange={(e) => handleCliChange(e.target.value)}>
              {cliList.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          </label>
          <CliFields
            currentModelLabel={currentModelLabel}
            model={model}
            modelOther={modelOther}
            permissionMode={permissionMode}
            effort={effort}
            cliOptions={cliOptions}
            onModelChange={setModel}
            onModelOtherChange={setModelOther}
            onPermissionModeChange={setPermissionMode}
            onEffortChange={setEffort}
            effortLevels={effortLevels}
            hideModel={cli === "ucli" && session.host === LOCAL_HOST && ucliStart.service !== "evren"}
          />
          {cli === "ucli" && session.host === LOCAL_HOST && (
            <UcliStartOpts value={ucliStart} onChange={setUcliStart} lang={lang} cwd={session.cwd} onPreset={applyPreset} />
          )}
          <button type="button" className="go" disabled={busy} onClick={() => void handleGo()}>
            {busy ? t.starting : modeLabels[mode]}
          </button>
          <button type="button" onClick={onClose}>
            {t.cancelBtn}
          </button>
        </div>
        </div>
      </td>
    </tr>
  );
}
