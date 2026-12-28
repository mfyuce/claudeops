/**
 * Replaces `ensureXtermFor`/`pollTerm`/`loadXtermLib` (web.py ~2012-2274),
 * plus (per this stage's explicit brief) the special-key buttons, the
 * command input+send button, the copy-visible-output button, and the
 * `UrlBanner`. Always mounted for as long as `TerminalModal` is open
 * (visibility toggled via the `hidden` prop, not conditional
 * mount/unmount) — see `TerminalModal.tsx`'s header comment for why that
 * asymmetry with `ChatView` is deliberate, matching the original exactly.
 *
 * One deliberate placement difference from the original, called out
 * explicitly since it moves a control to a different DOM parent than
 * `termRow()` had it in: the "copy visible output" button lived in the
 * original's MODAL HEADER (`termRow()`, always visible regardless of
 * sub-tab). This stage's brief assigns porting it to `TerminalView`
 * instead, grouped with the other term-specific action controls (key
 * buttons/input/send) rather than the shell — reasonable since the action
 * only concerns the term view (copying its ANSI-stripped output) and has
 * nothing to do with the chat sub-tab. Same underlying request/behavior,
 * just relocated.
 *
 * Two ways to get keystrokes INTO the pane, and they are deliberately
 * different: the command box at the bottom sends a whole message at once
 * (`/api/term/input`, backend appends Enter), while "live typing" (opt-in
 * toggle, remembered per browser) flips xterm's own `disableStdin` off and
 * forwards its `onData` stream verbatim (`/api/term/raw`, no Enter appended)
 * — that is the 2026-09-08 request "neden direk terminale yazamiyorum da
 * text box a yazmaya mecbur kaliorum". Default OFF on purpose: with it on,
 * a stray keypress while reading (or an arrow key meant for xterm's own
 * scrollback) lands in the running CLI.
 *
 * `inputText` (the command-input's typed-but-unsent text) is plain local
 * `useState` here — this is the second core regression check the whole
 * rewrite exists for (`StatusContext`'s 4s poll cannot touch this
 * component's props/position in the tree, so React never remounts it and
 * the text survives untouched, structurally, the same way `OptionsRow`'s
 * `modelOther` does).
 */

import { useEffect, useRef, useState } from "react";
import type { Terminal } from "@xterm/xterm";
import { apiContext, apiLiveEffort, apiLiveModel, apiTermInput, apiTermKey, apiTermRaw, apiTermSetMode, getTermOutput } from "../../api/client";
import type { TermSetModePayload } from "../../api/client";
import type { TermOutputResult, UsageEntry } from "../../api/types";
import { describeApiError } from "../../api/errors";
import { showToast } from "../../state/toast";
import { useTermOutput } from "../../hooks/useTermOutput";
import { useLang } from "../../i18n/LangContext";
import { useStatusContext } from "../../state/StatusContext";
import { cliOptionsFor, rowKey } from "../../state/hosts";
import { copyToClipboard } from "../shared/clipboard";
import { hasActiveSelectionWithin } from "../shared/selectionGuard";
import { PhaseBadge } from "../shared/PhaseBadge";
import { UsageBadge } from "../shared/UsageBadge";
import { computeFitFontSize, fitContainerToTerm } from "./xtermSizing";
import { UrlBanner } from "./UrlBanner";
import { lockDragAxis, type DragAxis } from "./touchAxis";

// The live-changeable mode list is NOT hardcoded here any more: it comes from
// the backend per CLI (`cli_options[cli].cyclable_modes`, i.e. the provider's
// own `cyclable_modes()`), because it is a per-CLI fact — codex/agy/shell have
// no Shift+Tab mode cycle at all and used to be offered claude's modes anyway.
// An empty list hides the picker entirely.

// A remote host's connection (VS Code devtunnel, Cloudflare, etc.) can have
// brief individual-request blips even while the underlying tunnel is fine
// overall — at a 200ms poll interval, treating every single failed tick as
// "unreachable" flashes the error over good content almost as fast as it
// clears (live report, 2026-09-07: "content comes up then quickly reverts").
// Local sessions go through no extra network hop and essentially never see
// isolated failures, so this costs them nothing — it only changes how many
// blips in a row it takes before a REAL outage is reported.
const CONSECUTIVE_FAILURES_BEFORE_ERROR = 5;
const INITIAL_COLS = 160;
const INITIAL_ROWS = 45;

// Mirrors `tmux_backend.HISTORY_LIMIT`/tmux.conf's pinned `history-limit` —
// not fetched from the backend for the same reason INITIAL_COLS/ROWS above
// aren't: it's a static config value, not per-session state. history_size
// can never exceed this (tmux evicts the oldest lines once it's hit).
// The WARN threshold, unlike the limit itself, IS a user preference
// (2026-09-15, Settings' `history_warn_at`, default 1900) — read from
// `data.settings` below rather than hardcoded, so the same number drives
// both this highlight and the main table's "select needs attention" button.
const HISTORY_LIMIT = 2000;

// Same list/order as the original's XTERM_KEYS (web.py ~2018) — 'Enter' is
// a SEPARATE special key from the input's own Enter-to-send behavior: it
// sends a bare Enter keypress straight to the tmux pane (e.g. to dismiss a
// "press enter to continue" prompt) without requiring any typed text,
// which sendTermInput() can't do (it early-returns on an empty input).
// Cross-checked against tmux_backend.py's real ALLOWED_SPECIAL_KEYS
// ({"C-c","C-d","Escape","Up","Down","Left","Right","Tab","Enter"}) — this
// button list now includes ctrl-d (21 Kas, owner: Ctrl+D never reached the pane).
const XTERM_KEYS: [string, string][] = [
  ["↵", "Enter"],
  ["ctrl-c", "C-c"],
  ["ctrl-d", "C-d"],
  ["esc", "Escape"],
  ["↑", "Up"],
  ["↓", "Down"],
  ["←", "Left"],
  ["→", "Right"],
  ["tab", "Tab"],
];

// Live typing knobs. Ordering matters more than latency: keystrokes are only
// correct if they reach the pane in the order they were typed, so there is
// never more than ONE /api/term/raw request in flight — anything typed while
// one is out accumulates and goes as the next batch. The timer below only
// keeps a fast burst (or a paste, which xterm hands over as a single chunk)
// from firing one HTTP request per character, which matters most on a
// tunneled/remote host.
const RAW_FLUSH_MS = 25;
// Mirrors the backend's MAX_TERM_RAW_CHARS — a paste bigger than this is
// sliced here into several ordered calls instead of being rejected whole.
const RAW_MAX_CHARS = 8192;
const LIVE_INPUT_STORAGE_KEY = "cops_term_live_input";

function readStoredLiveInput(): boolean {
  try {
    return localStorage.getItem(LIVE_INPUT_STORAGE_KEY) === "1";
  } catch {
    // ignore — same defensiveness as App.tsx's readStoredTab()
    return false;
  }
}

function stripAnsi(text: string): string {
  return text.replace(/\x1b\[[0-9;]*[a-zA-Z]/g, "").replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "");
}

interface XtermInstance {
  term: Terminal;
  cols: number;
  rows: number;
  lastText: string | null;
  // True while xterm's scrollback holds an on-demand history snapshot (lite mode only). The next
  // live write must then also wipe the scrollback (`3J`) so stale history never sits above the
  // live rows; see `loadHistory` / the write branch of the output effect.
  historyShown: boolean;
}

// Lite frames (TODO.md 2026-10-08 "Terminal karesi çok büyük") carry only the visible rows; the
// scrollback is fetched on demand. "off": xterm holds just the live rows. "loading": the history
// request is in flight. "on": the snapshot is in xterm's scrollback and live writes pause while
// the view is scrolled up (the same `!atBottom` rule a native scrollback always had).
type HistoryMode = "off" | "loading" | "on";

/** `capture-pane -p` ends with "\n"; xterm would scroll one row for it (top row lost, blank row at
 * the bottom). The backend's lite frames already omit it (`web_term_lite.viewport_text`); the
 * on-demand history snapshot gets the same treatment so both render the bottom rows identically. */
function dropFinalNewline(text: string): string {
  return text.endsWith("\n") ? text.slice(0, -1) : text;
}

type XtermState = "loading" | "ready" | "failed";

// Owned here (rather than in TerminalModal, which only stores the current
// value) because TerminalView is the thing that actually interprets it —
// which of its two internal blocks (canvas+controls vs. the info block
// below) that "info" state hides is TerminalView's own concern.
export type SubTab = "term" | "chat" | "files" | "info";

interface TerminalViewProps {
  name: string;
  host: string;
  activeSubTab: SubTab;
  onView: (path: string) => void;
}

export function TerminalView({ name, host, activeSubTab, onView }: TerminalViewProps) {
  const { t, lang } = useLang();
  const { data } = useStatusContext();
  // Falls back to the backend's own DEFAULT_SETTINGS value (1900) before the
  // first status load lands, so there's never a flash of an unhighlighted
  // state that then jumps once `data` arrives.
  const historyWarnAt = data?.settings.history_warn_at ?? 1900;
  const [modeBusy, setModeBusy] = useState(false);
  const [modeMsg, setModeMsg] = useState("");
  // Typed-text send: the box is cleared only after the server said ok:true; a failed send puts the text back
  // (remote hops can answer ok:false "unreachable" / session gone) and shows a short line. `sendBusy` blocks
  // double submits (no retry here: terminal input is not idempotent, a retry would type it twice).
  const [sendBusy, setSendBusy] = useState(false);
  const [sendErr, setSendErr] = useState("");

  const containerRef = useRef<HTMLDivElement | null>(null);
  const instRef = useRef<XtermInstance | null>(null);
  const [xtermState, setXtermState] = useState<XtermState>("loading");

  const [hint, setHint] = useState("");
  // The pane's ACTUAL current permission mode, re-read on every poll from the
  // status bar (null = unknown/not applicable) — the mode <select> shows this
  // rather than a placeholder, which is the whole point of TODO #78: a picker
  // that doesn't show the session's real state invites switching it by accident.
  const [paneMode, setPaneMode] = useState<string | null>(null);
  // Optimistic display for the model picker: claudeops has no way to read a
  // live /model change back (claude's status bar doesn't show the model), so
  // once the user picks one we keep showing it — but only for the exact
  // session+recorded-model it was picked against, so it can never leak onto
  // another session or survive a respawn with a different model. Derived
  // during render (no effect, nothing to reset).
  const [pickedModel, setPickedModel] = useState<{ value: string; forKey: string } | null>(null);
  const [rawText, setRawText] = useState("");
  const [fallbackText, setFallbackText] = useState("");
  const [masked, setMasked] = useState(false);
  const [historySize, setHistorySize] = useState<number | null>(null);
  // True while the pane is in the alternate screen buffer (Claude/agy/codex's
  // normal interactive TUI, also vim/htop/less) — tmux never accrues scrollback
  // there, so `historySize` is structurally frozen near 0 regardless of real
  // conversation volume (TODO.md 2026-09-29, live-verified on node_a's "oiso").
  // The counter below is misleading in this state, so it's hidden rather than
  // shown as a permanent "0/2000".
  const [alternateScreen, setAlternateScreen] = useState(false);
  // Lite-frame bookkeeping (see `HistoryMode`). `liteFrames`: the last ok frame was a lite one, i.e.
  // the backend supports it (an older backend ignores `lite=1` and keeps sending full frames, in
  // which case xterm already has the scrollback and none of the history UI applies).
  const [liteFrames, setLiteFrames] = useState(false);
  const [historyMode, setHistoryMode] = useState<HistoryMode>("off");
  // A lite frame has no `text` to scan, so the backend's URL/path lists feed the banner instead
  // (null = legacy frame: the banner scans `rawText` itself, as before).
  const [bannerLists, setBannerLists] = useState<{ urls: string[]; paths: string[] } | null>(null);
  // Refs because the wheel/touch handlers are registered once, inside the xterm mount effect.
  const historyBusyRef = useRef(false);
  const wantsHistoryRef = useRef<() => boolean>(() => false);
  const loadHistoryRef = useRef<() => void>(() => {});
  // The newest ok frame, kept even while writes are paused (scrolled up), so "back to live" can
  // repaint immediately instead of waiting for the next tick.
  const latestOkResultRef = useRef<TermOutputResult | null>(null);
  // On-demand only, same reasoning as `UsagePanel`'s own check button
  // (SettingsTab.tsx): a check really does inject `/context` into this live
  // session, so it's never auto-polled — reset to "idle" per Terminal open
  // isn't needed either, `name`/`host` changing remounts this component
  // fresh (TerminalModal.tsx keys it by session).
  const [contextState, setContextState] = useState<
    | { kind: "idle" }
    | { kind: "loading" }
    | { kind: "ok"; entries: UsageEntry[] }
    | { kind: "unavailable"; reason?: string }
    | { kind: "error"; message: string }
  >({ kind: "idle" });

  // TODO.md 2026-09-17: `session.live_model` freezes at the spawn-time --model
  // argument, so a live `/model` typed directly in the terminal (not through
  // claudeops' own dropdown) never showed up here. Unlike the context check
  // above, `_live_model()` only reads the session's jsonl (no injection, no
  // busy/masked concern) — so, unlike `contextState`, this is fetched
  // automatically rather than behind a button. Silently falls back to the old
  // frozen value on any failure/unavailability (`liveModel` just stays null);
  // no dedicated error UI, this is a quiet correction to an existing display,
  // not a user-initiated action of its own.
  const [liveModel, setLiveModel] = useState<string | null>(null);
  useEffect(() => {
    // No reset-to-null here: `name`/`host` changing remounts this whole
    // component fresh (`TerminalModal` keys by session, see its own comment),
    // and `lang` doesn't affect the fetched value — so there's nothing stale
    // to clear, and this keeps the effect lint-clean (no synchronous setState
    // at the top, only inside the async result below).
    let cancelled = false;
    void apiLiveModel({ name, host, lang })
      .then((res) => {
        if (!cancelled && res.ok && res.available && res.model) setLiveModel(res.model);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [name, host, lang]);

  // TODO.md 2026-10-07: `session.live_effort`'in effort karşılığı olan AYNI
  // staleness'ı, `liveModel` ile AYNI mekanizmayla (bkz. yukarıdaki not) —
  // spawn-time `--effort`, terminale direkt yazılan bir `/effort`'u hiç
  // görmüyordu.
  const [liveEffort, setLiveEffort] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void apiLiveEffort({ name, host, lang })
      .then((res) => {
        if (!cancelled && res.ok && res.available && res.effort) setLiveEffort(res.effort);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [name, host, lang]);

  const [inputText, setInputText] = useState("");
  // Masked (password) prompt ended: the box becomes a plain <textarea>, so whatever was typed/restored there must not
  // survive as clear text.
  const prevMaskedRef = useRef(false);
  useEffect(() => {
    if (prevMaskedRef.current && !masked) setInputText("");
    prevMaskedRef.current = masked;
  }, [masked]);
  const [copyLabel, setCopyLabel] = useState<string | null>(null);
  const copyResetTimer = useRef<number | null>(null);

  const [liveInput, setLiveInput] = useState<boolean>(readStoredLiveInput);
  const [liveMsg, setLiveMsg] = useState("");
  // "Ctrl" armer for live typing: a check/uncheck toggle (NOT one-shot — it
  // does not auto-release after a single key), so it stays on for as many
  // Ctrl+letter keystrokes in a row as the user wants (e.g. emacs's
  // Ctrl-X Ctrl-S: leave it checked across both). To follow a Ctrl+letter
  // with a plain letter instead (emacs's Ctrl-X v prefix), the user
  // unchecks it before that letter. Never persisted (unlike liveInput) —
  // it's a momentary modifier, not a standing preference, and only means
  // anything while liveInput is also on (see the [liveInput] effect below,
  // which forces this off whenever liveInput goes off).
  const [ctrlArmed, setCtrlArmed] = useState(false);
  // TBD#68: the Ctrl checkbox is for touch devices (no physical Ctrl key); hidden on desktop pointers.
  const [coarsePointer] = useState(
    () => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse)").matches,
  );
  // Everything the once-registered onData handler needs, held in refs: the
  // handler is installed in the mount effect below and would otherwise keep
  // that first render's props/state forever.
  const liveInputRef = useRef(liveInput);
  const ctrlHintRef = useRef("");
  ctrlHintRef.current = t.termCtrlNeedsLive;
  const ctxRef = useRef({ name, host, lang });
  const queueRawRef = useRef<(data: string) => void>(() => {});
  const pendingRawRef = useRef("");
  const rawSendingRef = useRef(false);
  const rawFlushTimer = useRef<number | null>(null);
  // How many consecutive ok:false term-output results (WS or backstop poll)
  // have arrived in a row — same tolerance concept as before the WS
  // migration, just counted here instead of inside the poll callback.
  const consecutiveFailuresRef = useRef(0);
  // Holds the latest result that arrived while the user had an active text
  // selection inside the terminal — see the selectionchange effect below
  // and selectionGuard.ts's header comment for why (2026-10-01 user report).
  const pendingResultRef = useRef<TermOutputResult | null>(null);

  // `hasActiveSelectionWithin` alone (selectionGuard.ts) only sees a real
  // browser `window.getSelection()` Range — xterm's own CSS sets
  // `user-select:none` on most of its DOM, so a normal drag-select over
  // terminal text never produces one; xterm tracks its OWN selection
  // instead (`term.hasSelection()`). Checking both means this gate actually
  // holds back a rewrite during a real xterm selection, not just the rare
  // case a native Range exists here (e.g. over xterm's hidden accessibility
  // mirror). ChatView's selection (plain markdown DOM) doesn't need this —
  // `hasActiveSelectionWithin` alone is correct there.
  function hasActiveSelection(): boolean {
    return hasActiveSelectionWithin(containerRef.current) || !!instRef.current?.term.hasSelection();
  }

  // ---- create the xterm.js instance once, dynamically importing the
  // library (and its CSS) so it code-splits and is only ever fetched when
  // a terminal is actually opened (original: loadXtermLib()'s lazy
  // <script>/<link> injection; here, bundled into dist/ instead of
  // CDN-vendored, so there's no runtime network dependency once built).
  useEffect(() => {
    let cancelled = false;
    let touchCleanup: (() => void) | null = null;
    void (async () => {
      try {
        const [{ Terminal }] = await Promise.all([import("@xterm/xterm"), import("@xterm/xterm/css/xterm.css")]);
        if (cancelled) return;
        const container = containerRef.current;
        if (!container) return;
        const fontSize = computeFitFontSize(INITIAL_COLS);
        const term = new Terminal({
          cols: INITIAL_COLS,
          rows: INITIAL_ROWS,
          scrollback: 5000,
          // `tmux capture-pane -p`'s plain-text mode (tmux_backend.py's
          // tmux_capture) emits bare \n, not \r\n — with convertEol:false
          // that's a line-feed with NO carriage return, so each new line
          // keeps the PREVIOUS line's cursor column instead of resetting to
          // 0, producing a diagonal staircase instead of a left-aligned
          // list (found live, 2026-09-01, testing the shell provider's
          // terminal — a real bug, unrelated to the touch-scroll one this
          // session started investigating). Content that already emits
          // proper \r\n (claude/agy's own TUI redraws) is unaffected —
          // \r-then-\n and convertEol's synthesized \r-then-\n land in the
          // same place, so this is a strict fix, not a trade-off.
          convertEol: true,
          // Read from the ref, not the state variable: this effect runs once,
          // asynchronously (dynamic import), so by the time it lands the user
          // may already have toggled live typing — the ref carries the current
          // value, and the [liveInput] effect below keeps it in sync after that.
          disableStdin: !liveInputRef.current,
          fontSize,
        });
        term.open(container);
        // Wheel scroll, replacing the old flat `scrollSensitivity: 20`
        // (removed 2026-09-14): that constant was xterm/VS Code's own
        // ScrollableElement applying ONE multiplier to the browser's raw
        // wheel deltaY, calibrated 2026-09-01 against Playwright's synthetic
        // CDP touch-scroll dispatch on this shrunk mobile font — which
        // reports much smaller deltaY than a real desktop mouse wheel or
        // trackpad. Applied uniformly, the same multiplier that made that
        // weak synthetic touch-scroll barely visible on mobile turned a real
        // wheel click on desktop into scrolling several screens at once
        // (live complaint: "wheel çok fazla kaydırıyor... nerede olduğunu
        // göremiyorsun"). Rather than guess a replacement constant (the same
        // class of problem, just moved), this uses xterm's own documented
        // escape hatch (`attachCustomWheelEventHandler`, returning false
        // fully replaces its default handling — no fighting the DOM event
        // system blind) to convert deltaY to rows using THIS pane's actual
        // rendered cell height (real container height ÷ real row count, not
        // an assumed pixel constant) — correct at any font size without
        // retuning — and hard-caps the result just under one screen height,
        // so a single wheel tick can never skip past content that was never
        // shown (user: "yukarı çıkarken en son satırlar bir önceki sayfadan
        // olsa" — consecutive views should always overlap, never gap).
        term.attachCustomWheelEventHandler((ev) => {
          if (ev.deltaY === 0) return true;
          const rows = term.rows || INITIAL_ROWS;
          let rowsDelta: number;
          if (ev.deltaMode === 1) {
            // DOM_DELTA_LINE — already line-granular; rare, but cheap to honor exactly.
            rowsDelta = ev.deltaY;
          } else if (ev.deltaMode === 2) {
            // DOM_DELTA_PAGE — essentially never fired by real devices, but defined.
            rowsDelta = ev.deltaY * rows;
          } else {
            // DOM_DELTA_PIXEL, the common case on every real mouse/trackpad.
            const cellHeightPx = container.clientHeight / rows || 17;
            rowsDelta = ev.deltaY / cellHeightPx;
          }
          // Lite mode: xterm has no scrollback until the history is fetched, so the first upward
          // gesture fetches it (and is consumed by that); later gestures scroll natively as before.
          if (rowsDelta < 0 && term.buffer.active.baseY === 0 && wantsHistoryRef.current()) {
            loadHistoryRef.current();
            return false;
          }
          const maxRows = Math.max(1, rows - 2);
          const rounded = Math.round(Math.abs(rowsDelta)) || 1;
          term.scrollLines(Math.sign(rowsDelta) * Math.min(rounded, maxRows));
          return false;
        });
        // Touch-drag scroll (2026-09-29 TODO: "can't scroll at all on
        // mobile", live-verified — `attachCustomWheelEventHandler` above
        // only ever sees `wheel` events, which a touchscreen never fires; a
        // touch drag fell through to `.xterm-viewport`'s native DOM scroll
        // instead, which never has real overflow to scroll into (xterm's
        // internal buffer growth isn't reflected in its DOM scrollHeight in
        // this app's setup — confirmed via `buffer.active.baseY` growing
        // steadily while `.xterm-viewport.scrollHeight` stayed pinned to
        // `clientHeight`), so touch scrolling did nothing at all. Same shape
        // as the wheel fix: skip native scroll, convert the drag distance to
        // rows with the identical real-cell-height math, and drive the same
        // already-proven `scrollLines()` call directly — this is a native
        // DOM `TouchEvent` listener (xterm has no `attachCustomTouch...`
        // equivalent API), so `{ passive: false }` + `preventDefault()` on
        // move is required to actually stop the browser's own touch-scroll/
        // pull-to-refresh from fighting it.
        // Sideways too (28 Ara): a pane wider than the screen (the font stops shrinking at 7px) overflows the
        // container, and `touchAction: pan-y` leaves horizontal panning to us. The first real movement locks the
        // direction; "x" moves the container's scrollLeft, "y" scrolls xterm's rows.
        let drag: { x0: number; y0: number; x: number; y: number; axis: DragAxis | null } | null = null;
        function handleTouchStart(ev: TouchEvent) {
          if (ev.touches.length !== 1) return;
          const { clientX: x, clientY: y } = ev.touches[0];
          drag = { x0: x, y0: y, x, y, axis: null };
        }
        function handleTouchMove(ev: TouchEvent) {
          // `!container` is always false here (the outer `if (!container) return`
          // above already guarantees it) — TS just can't carry that narrowing
          // into a function used as an addEventListener callback, since it runs
          // at an arbitrary later time it can't statically connect back.
          if (drag === null || ev.touches.length !== 1 || !container) return;
          const { clientX: x, clientY: y } = ev.touches[0];
          drag.axis ??= lockDragAxis(x - drag.x0, y - drag.y0);
          if (drag.axis === null) {
            // Undecided: still claim the event, or the browser starts its own pan. x/y are left at the start
            // point so this movement is applied once the direction is known.
            ev.preventDefault();
            return;
          }
          const dx = drag.x - x;
          // Finger moving DOWN the screen (y increasing) is the "pull down
          // to reveal earlier content" gesture — same convention as any
          // native scrollable list — so a falling touchLastY-minus-y (i.e.
          // negative) must scroll UP, matching scrollLines' own sign.
          const dy = drag.y - y;
          drag.x = x;
          drag.y = y;
          if (drag.axis === "x") {
            ev.preventDefault();
            container.scrollLeft += dx;
            return;
          }
          if (dy === 0) return;
          ev.preventDefault();
          const rows = term.rows || INITIAL_ROWS;
          const cellHeightPx = container.clientHeight / rows || 17;
          const rowsDelta = dy / cellHeightPx;
          // Same lite-mode hook as the wheel handler above (a pull-down gesture = scroll up).
          if (rowsDelta < 0 && term.buffer.active.baseY === 0 && wantsHistoryRef.current()) {
            loadHistoryRef.current();
            return;
          }
          const maxRows = Math.max(1, rows - 2);
          const rounded = Math.round(Math.abs(rowsDelta)) || 1;
          term.scrollLines(Math.sign(rowsDelta) * Math.min(rounded, maxRows));
        }
        function handleTouchEnd() {
          drag = null;
        }
        container.addEventListener("touchstart", handleTouchStart, { passive: true });
        container.addEventListener("touchmove", handleTouchMove, { passive: false });
        container.addEventListener("touchend", handleTouchEnd, { passive: true });
        container.addEventListener("touchcancel", handleTouchEnd, { passive: true });
        touchCleanup = () => {
          container.removeEventListener("touchstart", handleTouchStart);
          container.removeEventListener("touchmove", handleTouchMove);
          container.removeEventListener("touchend", handleTouchEnd);
          container.removeEventListener("touchcancel", handleTouchEnd);
        };
        // Registered once (the instance is created once); the indirection
        // through `queueRawRef` keeps it on the CURRENT props rather than this
        // closure's. xterm already suppresses key events while disableStdin is
        // true, but paste goes through a different path there, so the handler
        // re-checks the toggle itself rather than trusting that.
        term.onData((data) => queueRawRef.current(data));
        // Touch keyboards (Gboard) send punctuation and space as keyCode 229 + a non-composing `insertText`. xterm
        // handles that twice: CompositionHelper diffs the textarea on a setTimeout(0) after the 229 keydown, and
        // `_inputEvent` sends the data only when no keydown was seen. Which one wins depends on timing, so on a phone
        // a space after `-` was lost or sent twice (owner, 21 Ara; reproduced over CDP). On coarse pointers the
        // non-composing input event becomes the ONLY path: the 229 keydown never reaches xterm, the input event is
        // forwarded once through queueRaw (Ctrl arming still applies). Composition (word typing) stays with xterm.
        const xtermRoot = coarsePointer ? (container.querySelector(".xterm") as HTMLElement | null) : null;
        if (xtermRoot) {
          xtermRoot.addEventListener(
            "keydown",
            (e) => {
              if (e.keyCode === 229 && !e.isComposing) e.stopImmediatePropagation();
            },
            true,
          );
          xtermRoot.addEventListener(
            "input",
            (e) => {
              const ie = e as InputEvent;
              if (ie.isComposing) return;
              let data = "";
              if (ie.inputType === "insertText" && ie.data) data = ie.data;
              else if (ie.inputType === "deleteContentBackward") data = "\x7f";
              else if (ie.inputType === "insertLineBreak" || ie.inputType === "insertParagraph") data = "\r";
              if (!data) return;
              ie.stopImmediatePropagation();
              queueRawRef.current(data);
            },
            true,
          );
        }
        // Ctrl+letter: with live typing ON the browser shortcut (Ctrl+D = bookmark) must not fire — preventDefault, then let xterm
        // send the control code. With it OFF, xterm ignores keys (disableStdin) and Ctrl+D went to Chrome: show a hint instead
        // (never swallow Ctrl+C when text is selected, that is copy).
        term.attachCustomKeyEventHandler((ev) => {
          if (ev.type !== "keydown" || !ev.ctrlKey || ev.altKey || ev.metaKey) return true;
          const k = ev.key.toLowerCase();
          if (!["c", "d", "l", "z"].includes(k)) return true;
          if (liveInputRef.current) {
            ev.preventDefault();
            return true;
          }
          if (k === "c" && term.hasSelection()) return true;
          setLiveMsg(ctrlHintRef.current);
          return true;
        });
        // xterm's own CSS (`.xterm{user-select:none}`) means a drag-select
        // over terminal text does NOT produce a real `window.getSelection()`
        // Range the way it does in ChatView's plain markdown DOM — xterm
        // tracks selection itself (`hasSelection()`/`getSelection()`/this
        // event) and paints the highlight on its own. `hasActiveSelection()`
        // below already checks `term.hasSelection()` for the write-gate; this
        // just feeds xterm-internal selection changes into the SAME replay
        // trigger the selectionchange effect further down already listens
        // for, so a selection made/cleared entirely inside xterm (no native
        // Selection involved at all) still unblocks a held-back write. No
        // closure captured, so nothing here can go stale across renders.
        term.onSelectionChange(() => document.dispatchEvent(new Event("selectionchange")));
        instRef.current = { term, cols: INITIAL_COLS, rows: INITIAL_ROWS, lastText: null, historyShown: false };
        fitContainerToTerm(term, container, INITIAL_COLS, INITIAL_ROWS);
        // The [liveInput] effect below already does this on every TOGGLE, but
        // if live typing was remembered on from a previous session
        // (readStoredLiveInput()) that effect's first run lands before this
        // async import resolves — instRef.current is still null then, so its
        // own `if (!inst) return` skips the focus() call and it never fires
        // again on its own (liveInput itself didn't change). Catch that one
        // case here, once, right when the instance actually starts existing.
        if (liveInputRef.current) term.focus();
        setXtermState("ready");
      } catch {
        // Original deliberately does NOT latch a permanent "failed" flag
        // globally (a one-off mobile/cellular network hiccup used to
        // strand a tab on the raw-ANSI fallback forever) — here that
        // concern doesn't apply the same way: this effect runs once per
        // mount, and a fresh mount (a different session opened, or this
        // same one re-opened via a fresh `key`) gets its own fresh
        // attempt rather than reusing a cached failure.
        if (!cancelled) setXtermState("failed");
      }
    })();
    return () => {
      cancelled = true;
      touchCleanup?.();
      if (instRef.current) {
        try {
          instRef.current.term.dispose();
        } catch {
          // matches the original's empty catch around xtermInstances[prev].term.dispose()
        }
        instRef.current = null;
      }
    };
  }, []);

  // ---- re-fit the container to the CURRENT viewport whenever it changes.
  // `fitContainerToTerm` sets the container's width/height as fixed pixel
  // values (see xtermSizing.ts's header comment for why — cols/rows are the
  // real pty size, not something to shrink-to-fit), and the only two places
  // that ever call it are this component's mount (with the placeholder
  // INITIAL_COLS/ROWS) and the poll loop's `resized` branch below, which
  // fires only when the BACKEND's reported cols/rows change. A live pane's
  // real terminal size is usually stable for the session's whole lifetime,
  // so once those pixel dimensions are set they otherwise never get
  // recomputed — unlike the modal's own dvh-based outer bounds, this inner
  // container does not track the viewport on its own. A phone's on-screen
  // keyboard opening (toggled by "live typing", see the [liveInput] effect's
  // focus()/blur()) or closing, or a rotation, changes how much space is
  // actually available without ever touching cols/rows — left unhandled,
  // the terminal stays pinned at whatever size fit the viewport the LAST
  // time cols/rows happened to change, which reads as "stuck small" exactly
  // when there's now more room to use (2026-09-11 user report).
  useEffect(() => {
    function refit() {
      const inst = instRef.current;
      const container = containerRef.current;
      if (!inst || !container) return;
      inst.term.options.fontSize = computeFitFontSize(inst.cols);
      fitContainerToTerm(inst.term, container, inst.cols, inst.rows);
    }
    window.addEventListener("resize", refit);
    window.addEventListener("orientationchange", refit);
    window.visualViewport?.addEventListener("resize", refit);
    return () => {
      window.removeEventListener("resize", refit);
      window.removeEventListener("orientationchange", refit);
      window.visualViewport?.removeEventListener("resize", refit);
    };
  }, []);

  // ---- terminal output, for as long as this component is mounted (i.e.
  // for as long as the modal is open) — independent of `hidden`/`xtermState`,
  // matching the original's termPollTimer exactly. Delivery is now
  // `useTermOutput`'s job (WS-primary, REST-backstop, see that hook's
  // header comment); this effect keeps the exact same "what do I do with a
  // tick's result" logic the old inline poll() callback had, just applied
  // to whatever the hook's latest return value is instead of a fetch
  // resolution.
  // `xtermState !== "failed"`: lite frames only make sense with xterm (the plain-text fallback pane
  // has no on-demand history path), so a failed xterm load flips back to full frames like before.
  const termResult = useTermOutput(name, host, lang, xtermState !== "failed");

  useEffect(() => {
    const result = termResult;
    if (!result) return; // nothing delivered yet this mount

    if (result.ok) {
      consecutiveFailuresRef.current = 0;
    } else {
      consecutiveFailuresRef.current += 1;
      if (consecutiveFailuresRef.current < CONSECUTIVE_FAILURES_BEFORE_ERROR) {
        // Isolated blip — keep showing whatever's already on screen rather
        // than flashing an error that may well clear itself on the very
        // next tick.
        return;
      }
    }

    // Original: renderTermUrls(name, d.text) runs unconditionally
    // whenever d.ok, BEFORE the atBottom/xterm-instance branching below
    // — the URL banner always reflects the latest raw text regardless
    // of scroll-pause state or whether xterm loaded at all.
    // `lite !== true` always means a legacy full frame (older backend, or xterm failed to load).
    const lite = result.ok && result.lite === true;
    if (result.ok) {
      latestOkResultRef.current = result;
      // A lite frame's `text` is only the visible rows, so the banner gets the backend's
      // URL/path lists (extracted from the full capture) instead of scanning it.
      setRawText(lite ? "" : result.text);
      setBannerLists(lite ? { urls: result.urls ?? [], paths: result.paths ?? [] } : null);
      setLiteFrames(lite);
      setMasked(result.masked);
      setPaneMode(result.mode);
      setHistorySize(result.history_size);
      setAlternateScreen(!!result.alternate_screen);
    }

    const inst = instRef.current;
    if (inst) {
      const buf = inst.term.buffer.active;
      // Alternate-screen panes (Claude/agy/codex's own TUI) never carry real
      // scrollback — the `\x1b[3J`+rewrite above resets to a fresh
      // single-screen buffer every tick — but a stray sub-row viewportY/
      // baseY drift from that rewrite's trailing newline was still enough
      // to flip `atBottom` false with NOTHING actually different on
      // screen, silently freezing live updates behind a "scrolled up" hint
      // that had nothing to show for it (live-verified 2026-09-29: CDP
      // touch-drag on `oiso`/node_a produced a pixel-identical before/
      // after screenshot, yet the hint fired anyway). `result.ok` is
      // checked because ApiErr has no `alternate_screen` field; falling
      // back to the last-known state value covers the rare
      // over-threshold-failure tick where `inst` still runs.
      const isAltScreen = result.ok ? !!result.alternate_screen : alternateScreen;
      const atBottom = isAltScreen || buf.viewportY >= buf.baseY;
      if (!atBottom) {
        setHint(t.termScrolledHint);
        return;
      }
      setHint("");

      // Original reads d.cols/d.rows unconditionally (harmless in
      // untyped JS: undefined on a failed response, short-circuiting
      // `resized` to false) — ApiErr has no cols/rows field at all, so
      // the null-when-not-ok fallback below reproduces the same
      // falsy-short-circuit behavior in a type-safe way.
      const cols = result.ok ? result.cols : null;
      const rows = result.ok ? result.rows : null;
      const resized = !!(cols && rows && (cols !== inst.cols || rows !== inst.rows));
      if (resized && cols && rows) {
        inst.term.options.fontSize = computeFitFontSize(cols);
        inst.term.resize(cols, rows);
        inst.cols = cols;
        inst.rows = rows;
        if (containerRef.current) fitContainerToTerm(inst.term, containerRef.current, cols, rows);
      }

      if (result.ok && result.text === inst.lastText && !resized) {
        // identical content, not resized — skip reset+write entirely so
        // quiet ticks (no new output) never visibly flicker.
      } else if (hasActiveSelection()) {
        // The clear+rewrite (or reset) below would collapse the user's
        // active selection before they can copy it — hold this result back
        // instead of applying it; the selectionchange effect further down
        // replays the LATEST pending one once the selection clears or moves
        // elsewhere (2026-10-01 user report, see selectionGuard.ts).
        pendingResultRef.current = result;
      } else if (result.ok) {
        inst.lastText = result.text;
        // Legacy frames carry the whole scrollback and always reset it (`3J`). A lite frame only
        // repaints the live rows; its scrollback is wiped solely to drop a history snapshot the
        // user has scrolled away from, so stale history never sits above the live rows.
        const dropScrollback = !lite || inst.historyShown;
        if (inst.historyShown) {
          inst.historyShown = false;
          setHistoryMode("off");
        }
        // A separate synchronous term.reset() (blanks immediately) followed
        // by an async term.write() (parses/paints over one or more later
        // frames) leaves a gap the browser can paint mid-update — visible
        // as a flash on every content-changing tick during "Computing…"
        // (2026-08-31, ported fix from the original panel's pollTerm — same
        // root cause, independently re-discovered here). Folding the clear
        // into the write() call itself (as data, not an out-of-band API
        // call) makes clear+redraw a single pass through xterm's own parser
        // instead of two.
        inst.term.write(`\x1b[H\x1b[2J${dropScrollback ? "\x1b[3J" : ""}${result.text}`, () =>
          inst.term.scrollToBottom(),
        );
      } else {
        inst.lastText = null;
        inst.term.reset();
        inst.term.write(t.termGone(result.error));
      }
      return;
    }

    // xterm not ready/failed to load — plain ANSI-stripped fallback.
    setFallbackText(result.ok ? stripAnsi(result.text) : t.termGone(result.error));
  }, [termResult, t]);

  // Replays a result the effect above held back because the user had an
  // active selection (see `pendingResultRef`/`hasActiveSelectionWithin`
  // above) — fires once the selection clears or moves outside the
  // terminal. Deliberately minimal (just the write/reset, no resize or
  // banner-state replay): the common case is "selected, read, released a
  // moment later", not a long-held selection across a live resize.
  useEffect(() => {
    function onSelectionChange() {
      const pending = pendingResultRef.current;
      if (!pending || hasActiveSelection()) return;
      pendingResultRef.current = null;
      const inst = instRef.current;
      if (!inst) return;
      if (pending.ok) {
        inst.lastText = pending.text;
        // This replay wipes the scrollback (`3J`), so a history snapshot, if one was loaded
        // meanwhile, is gone too — keep the lite-mode bookkeeping in step.
        inst.historyShown = false;
        setHistoryMode("off");
        inst.term.write(`\x1b[H\x1b[2J\x1b[3J${pending.text}`, () => inst.term.scrollToBottom());
      } else {
        inst.lastText = null;
        inst.term.reset();
        inst.term.write(t.termGone(pending.error));
      }
    }
    document.addEventListener("selectionchange", onSelectionChange);
    return () => document.removeEventListener("selectionchange", onSelectionChange);
  }, [t]);

  useEffect(() => {
    return () => {
      if (copyResetTimer.current !== null) window.clearTimeout(copyResetTimer.current);
      if (rawFlushTimer.current !== null) window.clearTimeout(rawFlushTimer.current);
    };
  }, []);

  useEffect(() => {
    const prev = ctxRef.current;
    ctxRef.current = { name, host, lang };
    // Switching the modal to another session mid-type: whatever is still
    // buffered was meant for the PREVIOUS pane, so it is dropped rather than
    // delivered to the new one.
    if (prev.name !== name || prev.host !== host) pendingRawRef.current = "";
  }, [name, host, lang]);

  useEffect(() => {
    liveInputRef.current = liveInput;
    try {
      localStorage.setItem(LIVE_INPUT_STORAGE_KEY, liveInput ? "1" : "0");
    } catch {
      // ignore — localStorage can throw (private browsing/storage disabled)
    }
    // Ctrl-arming is meaningless without live typing (queueRaw() below never
    // runs at all while it's off) — force it off too so it can't stay
    // silently checked behind a disabled checkbox.
    if (!liveInput) setCtrlArmed(false);
    const inst = instRef.current;
    // null while the dynamic import is still in flight — that path reads the
    // ref above when it constructs the Terminal, so nothing is lost here.
    if (!inst) return;
    inst.term.options.disableStdin = !liveInput;
    if (liveInput) inst.term.focus();
    else inst.term.blur();
  }, [liveInput]);

  function flushRaw() {
    if (rawSendingRef.current || !pendingRawRef.current) return;
    const data = pendingRawRef.current.slice(0, RAW_MAX_CHARS);
    pendingRawRef.current = pendingRawRef.current.slice(RAW_MAX_CHARS);
    rawSendingRef.current = true;
    const { name: n, host: h, lang: l } = ctxRef.current;
    void apiTermRaw({ name: n, host: h, data, lang: l })
      .then((res) => setLiveMsg(res.ok ? "" : res.error))
      .catch((e) => setLiveMsg(describeApiError(e, t)))
      .finally(() => {
        rawSendingRef.current = false;
        // Whatever was typed while that request was out goes now, in order.
        if (pendingRawRef.current) flushRaw();
      });
  }

  function queueRaw(data: string) {
    if (!liveInputRef.current || !data) return;
    // Ctrl-armed: a lone a-z/A-Z keystroke becomes its Ctrl+letter control
    // byte (x -> 0x18, etc.) before it's queued — tmux_send_raw()/
    // `send-keys -l` forwards that byte to the pane untouched, same as a
    // real Ctrl+X on a physical keyboard. Only a chunk made purely of letters
    // is converted (mobile keyboards often deliver several letters per
    // onData call); anything else (an arrow key's escape sequence, a paste
    // with spaces/digits) passes through as-is so arming Ctrl can never
    // mangle it. `ctrlArmed` itself is read
    // directly (not via a ref) because this closure is re-pointed onto
    // `queueRawRef` after every render (see the effect below), so it
    // always sees the latest value already.
    // A touch keyboard often commits a word with its trailing space ("d "): the space is dropped, the letters convert.
    const armedLetters = ctrlArmed ? /^([a-zA-Z]+)\s*$/.exec(data) : null;
    const toSend = armedLetters
      ? Array.from(armedLetters[1], (c) => String.fromCharCode(c.toUpperCase().charCodeAt(0) - 64)).join("")
      : data;
    pendingRawRef.current += toSend;
    if (rawFlushTimer.current !== null) return;
    rawFlushTimer.current = window.setTimeout(() => {
      rawFlushTimer.current = null;
      flushRaw();
    }, RAW_FLUSH_MS);
  }

  // Deliberately dependency-less: re-pointed on every render so the handler
  // registered once on the xterm instance always calls the newest closure.
  useEffect(() => {
    queueRawRef.current = queueRaw;
    // Same trick for the wheel/touch handlers' lite-mode hook: only offer history while the
    // backend really sends lite frames, xterm has no scrollback yet, and there is some to load.
    wantsHistoryRef.current = () => liteFrames && historyMode === "off" && !alternateScreen && (historySize ?? 0) > 0;
    loadHistoryRef.current = () => void loadHistory();
  });

  // Lite mode keeps xterm's buffer to the live rows, so scrolling up has nothing to scroll into.
  // Fetch the full capture once (a plain, non-lite request), swap it in and park the view one page
  // above the bottom: the existing `!atBottom` rule then pauses live writes exactly like a native
  // scrollback always did (TODO.md 2026-10-08 "Terminal karesi çok büyük").
  async function loadHistory() {
    if (historyBusyRef.current || !instRef.current) return;
    historyBusyRef.current = true;
    setHistoryMode("loading");
    try {
      const res = await getTermOutput(name, lang, host);
      const inst = instRef.current;
      if (!inst) return;
      if (!res.ok) {
        setHistoryMode("off");
        showToast(`${name}: ${res.error}`);
        return;
      }
      inst.lastText = null; // the next live frame must repaint even if its text is unchanged
      inst.historyShown = true;
      setHistoryMode("on");
      setHint(t.termScrolledHint);
      inst.term.write(`\x1b[H\x1b[2J\x1b[3J${dropFinalNewline(res.text)}`, () => {
        inst.term.scrollToBottom();
        inst.term.scrollLines(-Math.max(1, inst.term.rows - 2));
      });
    } catch (e) {
      setHistoryMode("off");
      showToast(describeApiError(e, t));
    } finally {
      historyBusyRef.current = false;
    }
  }

  // "⇣ live": drop the history snapshot and repaint the newest frame right away (otherwise it
  // would wait for the next tick, which on a quiet pane can be seconds).
  function returnToLive() {
    const inst = instRef.current;
    if (!inst) return;
    const latest = latestOkResultRef.current;
    inst.historyShown = false;
    setHistoryMode("off");
    setHint("");
    if (latest && latest.ok) {
      inst.lastText = latest.text;
      inst.term.write(`\x1b[H\x1b[2J\x1b[3J${latest.text}`, () => inst.term.scrollToBottom());
    } else {
      inst.lastText = null;
      inst.term.scrollToBottom();
    }
  }

  function reportSendFailure(detail: string) {
    setSendErr(detail ? `${t.termSendFailed}: ${detail}` : t.termSendFailed);
  }

  function handleSendKey(key: string) {
    setSendErr("");
    apiTermKey({ name, host, key, lang })
      .then((res) => {
        if (!res.ok) reportSendFailure(res.error);
      })
      .catch((e) => reportSendFailure(describeApiError(e, t)));
  }

  function handleSend() {
    if (!inputText || sendBusy) return;
    const text = inputText;
    setSendBusy(true);
    setSendErr("");
    // Put the text back only if the user has not typed something new meanwhile. NEVER for a masked (password) prompt:
    // when the next frame reports `masked=false` the box turns into a plain <textarea> and would show the password
    // in clear text (same class as the 2026-09-08 leak); the user retypes it instead.
    const wasMasked = masked;
    const restore = () => {
      if (wasMasked) return;
      setInputText((cur) => (cur ? `${text}\n${cur}` : text));
    };
    apiTermInput({ name, host, text, lang })
      .then((res) => {
        if (res.ok) {
          setInputText((cur) => (cur === text ? "" : cur));
        } else {
          restore();
          reportSendFailure(res.error);
        }
      })
      .catch((e) => {
        restore();
        reportSendFailure(describeApiError(e, t));
      })
      .finally(() => setSendBusy(false));
  }

  // (host, name) is the identity everywhere — never a bare name (two hosts can
  // have a same-named session).
  const session = data?.sessions.find((s) => rowKey(s) === rowKey({ host, name }));
  const cliOpts = cliOptionsFor(data ?? null, host, session?.cli ?? "");
  // What the session is REALLY on: the jsonl-verified current model (see
  // `liveModel` above) first, then the running process's own spawn-time
  // --model, then what claudeops recorded for the name (a stopped/unknown proc).
  const knownModel = liveModel || session?.live_model || session?.model || "";
  const modelPickKey = `${rowKey({ host, name })}|${knownModel}`;
  const modelValue = pickedModel?.forKey === modelPickKey ? pickedModel.value : knownModel;
  const modelOptions =
    modelValue && !cliOpts.models.includes(modelValue) ? [modelValue, ...cliOpts.models] : cliOpts.models;

  async function handleSetMode(mode: TermSetModePayload["mode"]) {
    setModeBusy(true);
    setModeMsg("");
    try {
      const res = await apiTermSetMode({ name, host, mode, lang });
      setModeMsg(res.ok ? "" : res.error);
    } catch (e) {
      setModeMsg(describeApiError(e, t));
    } finally {
      setModeBusy(false);
    }
  }

  // No confirmed direct-argument syntax for /model (only /model with no args,
  // opening an interactive picker, is documented) — sent optimistically as a
  // convenience; if the CLI doesn't accept the argument the picker just opens
  // in the terminal itself and the user finishes the pick there, same as
  // typing it by hand. Nothing destructive either way.
  function handleSetModel(model: string) {
    if (!model) return;
    setSendErr("");
    apiTermInput({ name, host, text: `/model ${model}`, lang })
      .then((res) => {
        if (!res.ok) reportSendFailure(res.error);
      })
      .catch((e) => reportSendFailure(describeApiError(e, t)));
  }

  async function handleCheckContext() {
    setContextState({ kind: "loading" });
    try {
      const res = await apiContext({ name, host, lang });
      if (!res.ok) {
        setContextState({ kind: "error", message: res.error ?? "" });
        return;
      }
      if (res.available && res.entries) {
        setContextState({ kind: "ok", entries: res.entries });
      } else {
        setContextState({ kind: "unavailable", reason: res.reason });
      }
    } catch (e) {
      setContextState({ kind: "error", message: describeApiError(e, t) });
    }
  }

  async function handleCopyVisible() {
    try {
      const res = await getTermOutput(name, lang, host);
      if (!res.ok) {
        showToast(`${name}: ${res.error}`);
        return;
      }
      await copyToClipboard(stripAnsi(res.text));
      setCopyLabel(t.termCopied);
      if (copyResetTimer.current !== null) window.clearTimeout(copyResetTimer.current);
      copyResetTimer.current = window.setTimeout(() => setCopyLabel(null), 1200);
    } catch (e) {
      // Original's copyTermText() calls r.json() on the raw fetch response
      // with no r.ok/content-type/401 check at all — a 401 there throws a
      // JSON-parse SyntaxError caught by the same generic catch, showing a
      // confusing raw parse-error message instead of an auth message.
      // getTermOutput()/describeApiError() (shared with the rest of this
      // app) correctly detect a 401 first — a strict improvement that
      // falls out of reusing the shared client rather than a hand-rolled
      // fetch, not a deliberate behavior change.
      showToast(describeApiError(e, t));
    }
  }

  // Split rather than a single `hidden` flag: URL/mode/model/effort moved to
  // their own "info" sub-tab (2026-09-11, user: mobilde bu şerit terminali
  // sıkıştırıyordu — TODO.md "web panel Terminal: mobilde çok sıkışık") so
  // they're only shown/hidden together as their own group now, separate from
  // the canvas+live-typing+key-buttons+input-row group that stays on "term".
  const termHidden = activeSubTab !== "term";
  const infoHidden = activeSubTab !== "info";

  return (
    <>
      <div hidden={termHidden} style={{ width: "100%" }}>
        <div
          ref={containerRef}
          hidden={xtermState === "failed"}
          // A live-typing terminal swallows keystrokes that would otherwise do
          // nothing, so it has to LOOK different — otherwise there's no way to
          // tell whether what you just typed went to the CLI or nowhere.
          style={{
            background: "#111",
            padding: ".35rem",
            borderRadius: "4px",
            outline: liveInput ? "2px solid var(--accent)" : undefined,
            overflow: "auto",
            // xterm.js's own touch handling (selection/drag) can end up
            // competing with the browser's native touch-scroll on this
            // container's — and its internal .xterm-viewport's — overflow
            // (2026-08-31, live mobile report: "terminal doesn't scroll").
            // touch-action: pan-y is the standard hint for "a vertical drag
            // here is a scroll, not something else" — cheap/safe to set even
            // if it turns out not to be the whole story. Horizontal drags are
            // handled in handleTouchMove (scrollLeft).
            touchAction: "pan-y",
            maxWidth: "calc(95vw - 1.4rem)",
            // dvh, see TerminalModal.tsx's maxHeight comment. 270px = what the modal needs around
            // this pane (title + tabs above; toolbar, status lines and the live-input textarea below);
            // 130px left the textarea/send button off-screen at 100% zoom (2026-10-21).
            maxHeight: "calc(92dvh - 270px)",
            boxSizing: "content-box",
            fontFamily: "monospace",
            fontSize: ".8rem",
            color: "#ddd",
            whiteSpace: xtermState === "ready" ? undefined : "pre-wrap",
          }}
        />
        {xtermState === "failed" && (
          <pre
            style={{
              background: "#111",
              padding: ".35rem",
              borderRadius: "4px",
              overflow: "auto",
              maxWidth: "calc(95vw - 1.4rem)",
              // dvh, see TerminalModal.tsx's maxHeight comment; 270px: see the xterm container above.
              maxHeight: "calc(92dvh - 270px)",
              boxSizing: "content-box",
              fontFamily: "monospace",
              fontSize: ".8rem",
              color: "#ddd",
              whiteSpace: "pre-wrap",
              margin: 0,
            }}
          >
            {fallbackText}
          </pre>
        )}
        <div className="opts-hint" style={{ width: "100%", boxSizing: "border-box" }}>
          {historyMode === "loading" ? t.termHistoryLoading : hint}
        </div>
        <div className="opts" style={{ marginTop: ".4rem", width: "100%", boxSizing: "border-box" }}>
          <label title={t.termLiveHint}>
            <input
              type="checkbox"
              checked={liveInput}
              onChange={(e) => {
                setLiveInput(e.target.checked);
                setLiveMsg("");
              }}
            />{" "}
            {t.termLiveLabel}
          </label>
          {coarsePointer && (
            <label title={t.termCtrlHint}>
              <input
                type="checkbox"
                checked={ctrlArmed}
                disabled={!liveInput}
                onChange={(e) => setCtrlArmed(e.target.checked)}
              />{" "}
              {t.termCtrlLabel}
            </label>
          )}
          {XTERM_KEYS.map(([label, key]) => (
            <button type="button" key={key} onClick={() => handleSendKey(key)}>
              {label}
            </button>
          ))}
          <button type="button" title={t.termCopyHint} onClick={() => void handleCopyVisible()}>
            {copyLabel ?? t.termCopyBtn}
          </button>
          {liteFrames &&
            !alternateScreen &&
            (historySize ?? 0) > 0 &&
            (historyMode === "on" ? (
              <button type="button" title={t.termLiveBtnHint} onClick={returnToLive}>
                {t.termLiveBtn}
              </button>
            ) : (
              <button
                type="button"
                title={t.termHistoryBtnHint}
                disabled={historyMode === "loading"}
                onClick={() => void loadHistory()}
              >
                {t.termHistoryBtn}
              </button>
            ))}
          {historySize != null && !alternateScreen && (
            <span
              title={t.termHistorySizeHint}
              style={{
                fontSize: ".75rem",
                color: historySize >= historyWarnAt ? "var(--amber)" : "var(--muted)",
                fontWeight: historySize >= historyWarnAt ? 600 : undefined,
                cursor: "help",
              }}
            >
              {t.termHistorySize(historySize, HISTORY_LIMIT)}
            </span>
          )}
        </div>
        {/* `masked`/`termLiveOn`/`liveMsg` live OUTSIDE `.opts` on purpose
            (2026-09-14 fix, live screenshot evidence): `.opts-hint`/
            `.warn-banner` are both `flex-basis:100%` (the "take a full row
            inside a flex-wrap container" idiom) — fine when the flex
            container has an unambiguous width, but `.opts`'s own width
            bottoms out in `TerminalModal.tsx`'s `width:"fit-content"` panel,
            several `width:"100%"` layers up. A flex-basis percentage
            resolved against an ancestor that's ITSELF sized by its
            children's content is circular, and this browser resolved that
            circularity by blowing the whole modal out to (apparently)
            viewport width the instant `termLiveOn`'s div started rendering
            — confirmed via two screenshots (live typing off vs on): the
            dark terminal box barely changed size, but the white modal panel
            around it more than doubled in width, all empty space to the
            right. `hint` (the scrolled-up notice, just above `.opts`) was
            already a plain sibling block for the same reason — these three
            get the same treatment instead of being flex children. */}
        {masked && (
          <div className="warn-banner" style={{ width: "100%", boxSizing: "border-box" }}>
            {t.termMaskedHint}
          </div>
        )}
        {liveInput && (
          <div className="opts-hint" style={{ width: "100%", boxSizing: "border-box" }}>
            {t.termLiveOn}
          </div>
        )}
        {ctrlArmed && (
          <div className="opts-hint" style={{ width: "100%", boxSizing: "border-box" }}>
            {t.termCtrlOn}
          </div>
        )}
        {liveMsg && (
          <div className="warn-banner" style={{ width: "100%", boxSizing: "border-box" }}>
            {liveMsg}
          </div>
        )}
        <div className="opts" style={{ width: "100%", boxSizing: "border-box" }}>
          <div className="term-input-row">
            {masked ? (
              // Masked panes keep the plain <input type="password"> — a
              // <textarea> CANNOT mask its content, and this box is exactly
              // where the 2026-09-08 password leak happened (DONE.md
              // "2026-09-08 (2)"). Multi-line is irrelevant for a password
              // prompt anyway, so the security path stays byte-for-byte what
              // it was.
              <input
                type="password"
                autoFocus
                placeholder={t.termMaskedPlaceholder}
                style={{ flex: 1, minWidth: "200px" }}
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") handleSend();
                }}
              />
            ) : (
              // Multi-line prompts (TODO #67): Enter still sends — the box's
              // whole point — and Shift+Enter inserts a newline. The backend
              // needed NOTHING for this: tmux_send_keys()'s `send-keys -l`
              // carries embedded newlines to the CLI as ONE turn (verified
              // live 2026-09-04 with a 1204-char multi-line message, DONE.md
              // "2026-09-04 (4)"), which is why this is a pure frontend change.
              <textarea
                placeholder={t.termPlaceholder}
                rows={2}
                style={{ flex: 1, minWidth: "200px", resize: "vertical", fontFamily: "inherit" }}
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                onKeyDown={(e) => {
                  // isComposing: an IME (or Android's suggestion bar) uses
                  // Enter to accept a candidate — sending there would cut the
                  // word in half and fire a half-typed message.
                  if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    handleSend();
                  }
                }}
              />
            )}
            <button type="button" className="go" onClick={handleSend} disabled={sendBusy}>
              {t.termSend}
            </button>
          </div>
          {sendErr && (
            <div className="opts-hint" role="alert">
              {sendErr}
            </div>
          )}
        </div>
      </div>
      <div hidden={infoHidden} style={{ width: "100%" }}>
        <UrlBanner rawText={rawText} urls={bannerLists?.urls} paths={bannerLists?.paths} name={name} host={host} onView={onView} />
        <div className="opts" style={{ marginTop: ".4rem", width: "100%", boxSizing: "border-box" }}>
          {cliOpts.cyclable_modes.length > 0 && (
            <label title={t.termModeHint}>
              {t.termModeLabel}
              <select
                disabled={modeBusy}
                // Controlled by what the pane actually shows: after a successful
                // switch the next poll moves it on its own, and while a switch is
                // in flight it falls back to the placeholder ("applying…").
                value={!modeBusy && paneMode && cliOpts.cyclable_modes.includes(paneMode) ? paneMode : ""}
                onChange={(e) => {
                  if (e.target.value) void handleSetMode(e.target.value as TermSetModePayload["mode"]);
                }}
              >
                <option value="" disabled>
                  {modeBusy ? t.termModeApplying : t.termModePick}
                </option>
                {cliOpts.cyclable_modes.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          )}
          {modelOptions.length > 0 && (
            <label title={t.termModelHint}>
              {t.termModelLabel}
              <select
                value={modelValue}
                onChange={(e) => {
                  if (!e.target.value) return;
                  setPickedModel({ value: e.target.value, forKey: modelPickKey });
                  handleSetModel(e.target.value);
                }}
              >
                {!modelValue && (
                  <option value="" disabled>
                    {t.termModelPick}
                  </option>
                )}
                {modelOptions.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          )}
          {(liveEffort || session?.live_effort) && (
            <span className="opts-hint" title={t.termEffortHint}>
              {t.termEffortLabel}: {liveEffort || session?.live_effort}
            </span>
          )}
          {session?.usage && <UsageBadge usage={session.usage} />}
          {session?.phase && <PhaseBadge phase={session.phase} />}
          {modeMsg && <span className="opts-hint">{modeMsg}</span>}
        </div>
        <div
          className="opts"
          style={{ marginTop: ".4rem", width: "100%", boxSizing: "border-box", flexDirection: "column", alignItems: "flex-start" }}
        >
          <span>
            <button type="button" title={t.contextHint} disabled={contextState.kind === "loading"} onClick={() => void handleCheckContext()}>
              {contextState.kind === "loading" ? t.contextChecking : t.contextBtn}
            </button>
          </span>
          {contextState.kind === "ok" &&
            contextState.entries.map((e, i) => (
              <div key={i} style={{ width: "100%" }}>
                {e.label}: <b>{e.percent}%</b>
                {e.detail && <span className="opts-hint"> · {e.detail}</span>}
              </div>
            ))}
          {contextState.kind === "unavailable" && (
            <span className="opts-hint">
              {contextState.reason === "busy"
                ? t.contextBusy
                : contextState.reason === "masked"
                  ? t.contextMasked
                  : contextState.reason === "mask_unknown"
                    ? t.contextMaskUnknown
                    : contextState.reason === "no_tmux"
                      ? t.contextNoTmux
                      : contextState.reason === "send_failed"
                        ? t.contextSendFailed
                        : contextState.reason === "unsupported"
                          ? t.contextUnsupported
                          : t.contextParseFailed}
            </span>
          )}
          {contextState.kind === "error" && <span className="opts-hint">{contextState.message}</span>}
        </div>
      </div>
    </>
  );
}
