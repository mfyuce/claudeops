/**
 * i18n strings — 1:1 port of the `const T = { tr: {...}, en: {...} }` object
 * embedded in the original `web.py`'s `PAGE_HTML` (client-side JS blob).
 *
 * React rewrite plan (dynamic-crunching-lemon.md), Sequencing step 4.
 * Dependency-free by design (no i18next) — both languages are known at
 * build time and the `Strings` interface below is the whole point: any
 * language object that's missing a key, has a key with the wrong function
 * arity, or is referenced with a typo'd key at a call site now fails
 * `tsc`, none of which were caught before this port.
 *
 * Porting note (why this isn't a naive copy-paste of web.py's source
 * text): `PAGE_HTML` is a non-raw Python triple-quoted string, so Python's
 * own string-literal parsing already consumed one layer of backslash
 * escaping before this JS ever reached a browser — e.g. the file text
 * `\\n` inside a JS template literal becomes the real 2-character JS
 * escape `\n` only *after* Python de-escapes it once. (This exact
 * class of bug bit this codebase before — see the project's own
 * `web-embedded-js-escaping-trap` note.) Porting the raw file bytes
 * verbatim into this standalone .ts file — which has no Python layer
 * above it — would double the escaping and turn intended newlines into
 * literal backslash-n text. To avoid transcribing that by hand across
 * 130 keys, the values below were extracted by parsing web.py's real
 * `PAGE_HTML` string via Python's `ast` module (i.e. the exact bytes a
 * browser used to receive), then re-serialized here with each plain
 * string run through `JSON.stringify` (correct, single-layer escaping)
 * and each of the 13 function values taken from its own
 * `Function.prototype.toString()` (exact source text, escape sequences
 * preserved as source syntax) — then verified key-for-key against the
 * original (130 keys, exact match in both languages, 13 function-valued
 * keys in both, matching arities). Only two keys actually contained an
 * escape needing this correction: `bulkConfirm` and `diagTestFailStderr`
 * (both `\\n` -> `\n`, tr and en).
 *
 * The 13 function-valued keys' parameter types below are NOT guessed —
 * each was resolved by reading its actual call site(s) in web.py's JS
 * (e.g. `fallbackAlertMsg(d.diag.recent_fallback_count,
 * d.diag.fallback_alert_window_minutes)` -> both numbers per
 * `DiagInfo`; `diagWindowless(windowless.join(', '))` -> the caller
 * already joins the array, so the param is `string`, not `string[]`;
 * `diagRestartDone(d.result)` -> backend `_diag_restart_gt()` returns
 * `kill_session()`'s `KillResult`, a string).
 */

export type Lang = "tr" | "en";

/** The `SessionInfo.phase` fields the phase strings read (structural, so this file stays dependency-free). */
export interface PhaseArg {
  name: string;
  elapsed?: number | null;
  idle?: number | null;
  attempt?: number;
  max_attempts?: number;
  wait_secs?: number;
  detail?: string;
  streamed_bytes?: number;
  warn?: number;
}

export interface Strings {
  title: string;
  colName: string;
  colStatus: string;
  colKind: string;
  serverUnreachable: string;
  authError: string;
  authErrorShort: string;
  unexpectedResponse: (code: number) => string;
  runningWord: string;
  configWord: string;
  /** Renders `StatusPayload.config_code`/`config_detail` (backend returns a
   * language-neutral code — same "backend returns raw data, this file
   * localizes it" pattern as `fallbackAlertMsg` etc). */
  configMsg: (code: string, detail: string) => string;
  dupWarn: string;
  fallbackAlertMsg: (n: number, mins: number) => string;
  fallbackAlertBtn: string;
  pidWord: string;
  busyHint: string;
  idleHint: string;
  stoppedWord: string;
  cwdHint: string;
  requestFailed: string;
  empty: string;
  emptyHint: string;
  cancelBtn: string;
  tabRunning: string;
  tabRegistered: string;
  tabTools: string;
  tabUcli: string;
  tabDisabled: string;
  tabRetired: string;
  tabHistory: string;
  tabDesktop: string;
  tabSnapshots: string;
  tabReadlist: string;
  extLoading: string;
  extLoadFailed: string;
  extIncompatible: string;
  readlistTitle: string;
  readlistUnread: (unread: number, total: number) => string;
  readlistHideRead: string;
  readlistShowRead: string;
  readlistRefresh: string;
  readlistOpen: string;
  readlistListen: string;
  readlistRaw: string;
  readlistNote: string;
  readlistMarkRead: string;
  readlistRead: string;
  readlistEmpty: string;
  readlistNoProject: string;
  readlistReaderOff: string;
  readlistTabDocs: string;
  readlistTabFable: string;
  readlistNoteFable: string;
  readlistMarkReadFable: string;
  readlistFiltered: (shown: number, total: number) => string;
  tabDiag: string;
  tabMetrics: string;
  tabSettings: string;
  desktopDesc: string;
  desktopStartBtn: string;
  desktopStopBtn: string;
  audioOnBtn: string;
  audioOffBtn: string;
  audioHint: string;
  audioError: string;
  desktopStarting: string;
  desktopStopping: string;
  desktopConnecting: string;
  desktopWaitingFrame: string;
  desktopControlOnBtn: string;
  desktopControlOffBtn: string;
  desktopControlHint: string;
  desktopCursorToggle: string;
  selWord: string;
  selectNeedsHo: string;
  selectAttention: string;
  selectWindowless: string;
  mirrorAllBtn: string;
  mirrorAllHint: string;
  mirrorAllNone: string;
  mirrorAllConfirm: (names: string[]) => string;
  closeRemoteBtn: (host: string) => string;
  closeRemoteHint: string;
  closeRemoteConfirm: (host: string, names: string[], skipped: string[]) => string;
  closeRemoteNone: string;
  windowlessSelectHint: string;
  windowlessUnknown: string;
  windowlessNone: string;
  attentionHint: string;
  hoCol: string;
  hoHint: string;
  hoUnknown: string;
  stopBtn: string;
  forceStopBtn: string;
  legendForceStop: string;
  stopFailHint: string;
  stopWaiting: (n: number, total: number) => string;
  stopStatusLost: string;
  stopStatusTimeout: string;
  disableBtn: string;
  retireBtn: string;
  resetBtn: string;
  bulkStartBtn: string;
  handoverBtn: string;
  compactBtn: string;
  legendStop: string;
  legendDisable: string;
  legendRetire: string;
  legendReset: string;
  legendRestart: string;
  legendNewchatBulk: string;
  legendBulkStart: string;
  legendHandover: string;
  legendCompact: string;
  bulkConfirm: (label: string, expl: string, names: string[]) => string;
  bulkSkippedUnreg: string;
  bulkSkippedInside: (names: string) => string;
  bulkSkippedInsideStop: (names: string, closeBtn: string) => string;
  bulkDone: (ok: number, fail: number) => string;
  optionsBtn: string;
  startBtn: string;
  terminalBtn: string;
  remoteTerminalHint: string;
  termPlaceholder: string;
  termMaskedPlaceholder: string;
  termMaskedHint: string;
  termSend: string;
  termSendFailed: string;
  termLiveLabel: string;
  termLiveHint: string;
  termLiveOn: string;
  termCtrlLabel: string;
  termCtrlHint: string;
  termCtrlOn: string;
  termCtrlNeedsLive: string;
  termGone: (err: string) => string;
  termScrolledHint: string;
  termHistoryBtn: string;
  termHistoryBtnHint: string;
  termHistoryLoading: string;
  termLiveBtn: string;
  termLiveBtnHint: string;
  termHistorySize: (size: number, limit: number) => string;
  termHistorySizeHint: string;
  termCopyBtn: string;
  termCopied: string;
  termCopyHint: string;
  termModeLabel: string;
  termModeHint: string;
  termModePick: string;
  termModeApplying: string;
  termModelLabel: string;
  termModelHint: string;
  termModelPick: string;
  termEffortLabel: string;
  termEffortHint: string;
  termOpen: string;
  tabTermView: string;
  tabChatView: string;
  chatModeLast: string;
  chatModeFull: string;
  chatYou: string;
  chatAssistant: string;
  chatEmpty: string;
  chatCompacted: string;
  chatSummary: string;
  chatUnsupported: string;
  chatLoadError: string;
  tabFilesView: string;
  tabInfoView: string;
  viewBtn: string;
  readOnlySessionHint: string;
  filesEmpty: string;
  filesLoadError: string;
  filesUp: string;
  filesDownload: string;
  filesView: string;
  filesReaderRead: string;
  filesReaderListen: string;
  filesRootLabel: string;
  filesOpenVscode: string;
  filesOpenVscodeHint: string;
  filesUpload: string;
  filesUploadHint: string;
  filesUploadError: string;
  filesUploadConfirmOverwrite: string;
  filesNewFolder: string;
  filesNewFolderPrompt: string;
  filesDelete: string;
  filesDeleteConfirm: string;
  filesDeleteConfirmFolder: string;
  filesRename: string;
  filesRenamePrompt: string;
  filesEdit: string;
  filesSave: string;
  filesSaveError: string;
  filesActionError: string;
  nothingRunning: string;
  nothingRunningAction: string;
  unregBadge: string;
  unregHint: string;
  adoptBtn: string;
  adoptWarn: (name: string) => string;
  adoptNameLabel: string;
  adopting: string;
  adopted: string;
  noneRegistered: string;
  registerTitle: string;
  registerDesc: string;
  registerNameLabel: string;
  registerCwdLabel: string;
  registerSave: string;
  registerSuccess: (name: string) => string;
  registerSaving: string;
  editBtn: string;
  editTitle: string;
  editSave: string;
  editCancel: string;
  reactivateBtn: string;
  historyDesc: string;
  historyCount: (count: number) => string;
  historyResumeBtn: string;
  historyForgetBtn: string;
  historyForgetConfirm: (name: string) => string;
  historyNoBlueprint: string;
  historyHostError: (host: string, msg: string) => string;
  instanceBadgeHint: (blueprint: string) => string;
  modeResume: string;
  modeReset: string;
  modeNewchat: string;
  modeRestart: string;
  modeChoiceNewchatOnly: string;
  modeChoiceResume: string;
  modeChoiceReset: string;
  modeChoiceNewchat: string;
  modeChoiceRestart: string;
  runningNote: (name: string) => string;
  pmLabel: string;
  effortLabel: string;
  modelLabel: string;
  cliLabel: string;
  autoNameHint: (name: string, date: string) => string;
  starting: string;
  newChatStarted: string;
  restartRolledBack: (name: string) => string;
  restartRollbackFailed: (name: string) => string;
  layoutDesc: string;
  layoutMissingPrefix: string;
  layoutMissingSuffix: string;
  layoutPinLabel: string;
  layoutGroupsLabel: string;
  layoutClaudeOnly: string;
  layoutDryRun: string;
  layoutApply: string;
  layoutApplying: string;
  windowsWord: string;
  skippedWord: string;
  diagDesc: string;
  diagWebUptime: string;
  diagGtUptime: string;
  diagUptimeUnknown: string;
  diagGtNotFound: string;
  diagTestBtn: string;
  diagTesting: string;
  diagTestOk: string;
  diagTestFailWindow: string;
  diagTestFailStderr: (e: string) => string;
  diagRestartBtn: string;
  diagRestartConfirm: (n: number) => string;
  diagRestarting: string;
  diagRestartDone: (r: string) => string;
  diagRefreshHint: string;
  diagWindowless: (names: string) => string;
  diagOrphanWatch: (items: string) => string;
  diagCpuHog: (items: string) => string;
  diagOrphans: (list: string) => string;
  regSubList: string;
  snapSubNow: string;
  snapSubHistory: string;
  orchSubRun: string;
  regSubNew: string;
  windowlessBadge: string;
  insideBadge: (session: string) => string;
  insideHint: (session: string) => string;
  noTerminalBadge: string;
  noTerminalHint: string;
  idleSpinBadge: string;
  idleSpinHint: string;
  waitingBadge: string;
  waitingHint: (what: string, minutes: number | null) => string;
  windowlessHint: string;
  usageBadge: (tokens: string, requests: number, floor: boolean, quota?: string) => string;
  usageHint: (u: {
    requests: number;
    reported: number;
    prompt_tokens: number;
    cached_tokens: number;
    completion_tokens: number;
    reasoning_tokens: number;
    unmetered: number;
    quota_tokens?: number;
    warn?: number;
  }) => string;
  cacheDur: (minutes: number) => string;
  cacheBadge: (state: "warm" | "expiring" | "cold", dur: string) => string;
  cacheHint: (state: "warm" | "expiring" | "cold", age: string, left: string) => string;
  ctxBadgeHint: (tokens: number, warn: number) => string;
  usageTotalHint: (main: string, subs: string, nSubs: number) => string;
  modelUsageLabel: (minutes: number, calls: number, read: string, fresh: string) => string;
  modelUsageHint: (minutes: number) => string;
  failedTurnsBadge: (n: number) => string;
  failedTurnsHint: (n: number, err: string) => string;
  phaseBadge: (p: PhaseArg) => string;
  phaseHint: (p: PhaseArg) => string;
  pmAllowCreateHint: string;
  openWindowBtn: string;
  openingWindow: string;
  mirrorBtn: string;
  mirrorBtnHint: (host: string) => string;
  mirrorStateOpen: string;
  mirrorStateClosed: string;
  openingMirror: string;
  mirrorOpened: (label: string) => string;
  mirrorAlreadyOpen: (label: string, focused: boolean) => string;
  diagAskCliLabel: string;
  diagAskQuestionLabel: string;
  diagAskQuestionPlaceholder: string;
  diagAskBtn: string;
  diagAsking: string;
  diagAskStarted: (name: string) => string;
  /** `IoAskPanel`'in "backend ham veri döner, React yerelleştirir" katmanı —
   * `io_providers/base.py::FormField.key`'e göre gerçek TR/EN label/
   * placeholder. Tanımadığı bir key (ileride başka bir provider'dan)
   * backend'in kendi (İngilizce/teknik) `label`/`placeholder`'ına düşer. */
  ioFieldMeta: Record<string, { label: string; placeholder?: string }>;
  diagUcliHint: string;
  diagUcliCwdLabel: string;
  diagUcliCwdPlaceholder: string;
  diagUcliNewSession: string;
  diagUcliNewSessionNameLabel: string;
  diagUcliPromptLabel: string;
  diagUcliPromptPlaceholder: string;
  diagUcliModelLabel: string;
  diagUcliEndpointLabel: string;
  diagUcliEndpointPlaceholder: string;
  diagUcliApiKeyLabel: string;
  diagUcliSessionLabel: string;
  diagUcliSessionPlaceholder: string;
  diagUcliBtn: string;
  diagUcliAsking: string;
  diagUcliResult: (answer: string, rounds: number, calls: number) => string;
  diagLogTitle: string;
  diagLogLoading: string;
  diagRunAfterFail: string;
  handoverMsgTitle: string;
  handoverMsgHint: string;
  protectedBadge: string;
  protectedHint: string;
  hostBadgeHint: (host: string) => string;
  hostProbeTitle: string;
  hostProbeActive: string;
  hostProbeStats: (ms: number | null, avg: number | null, fails: number, total: number) => string;
  hostProbeScore: (score: number | null, med: number | null, p90: number | null, failRate: number, n: number, warm: boolean) => string;
  ownerBadgeHint: (uid: string) => string;
  modelLiveDiffersHint: (registered: string) => string;
  hostsUnreachableMsg: (names: string[]) => string;
  hostsTitle: string;
  hostsDesc: string;
  hostNameLabel: string;
  hostBaseUrlLabel: string;
  hostTokenLabel: string;
  hostExtraUrlsLabel: string;
  hostExtraUrlsHint: string;
  hostAddBtn: string;
  hostAdding: string;
  hostSaveBtn: string;
  hostSaving: string;
  hostEditBtn: string;
  hostCancelEdit: string;
  hostTokenKeepHint: string;
  hostRemoveBtn: string;
  hostRemoveConfirm: (name: string) => string;
  hostTestBtn: string;
  hostTesting: string;
  hostNone: string;
  cliInstallLabel: string;
  cliInstallDesc: string;
  cliInstallBtn: string;
  cliInstalling: string;
  cliUpdateBtn: string;
  cliManagedByUs: string;
  cliFoundElsewhere: string;
  cliManualOnly: string;
  cliInstallHostLabel: string;
  cliInstallHostUnreachable: string;
  cliInstallHostOutdated: string;
  hostConnected: string;
  hostUnreachable: string;
  hostLocalLabel: string;
  tunnelInfoLabel: string;
  tunnelNoneMsg: string;
  settingsDesc: string;
  settingsSingleUserWarning: string;
  settingsAuto: string;
  settingsAutoModel: (model: string) => string;
  themeLabel: string;
  themeSystem: string;
  themeLight: string;
  themeDark: string;
  handoverEffortLabel: string;
  handoverEffortHint: string;
  historyWarnLabel: string;
  historyWarnHint: string;
  layoutGridLabel: string;
  layoutGridHint: string;
  layoutReserveLabel: string;
  layoutReserveHint: string;
  spawnDesktopLabel: string;
  spawnDesktopHint: string;
  spawnDesktopOff: string;
  fleetSortLabel: string;
  fleetSortHint: string;
  fleetSortByName: string;
  fleetSortByCwd: string;
  snapshotLabel: string;
  snapshotDesc: string;
  snapshotNone: string;
  snapshotInfo: (count: number, when: string, kind: "manual" | "closing") => string;
  snapshotSaveBtn: string;
  snapshotSaving: string;
  snapshotResumeBtn: string;
  snapshotResuming: string;
  snapshotHiddenLabel: string;
  snapshotResultSummary: (started: number, alreadyRunning: number, failed: number) => string;
  snapshotMirrorsSuffix: (mirrors: number) => string;
  snapshotRemoteNote: (local: number, remote: number) => string;
  snapshotMirrorResult: (opened: number, alreadyOpen: number, failed: number, skipped: number) => string;
  snapshotKindManual: string;
  snapshotKindClosing: string;
  snapshotHistoryLabel: string;
  snapshotHistoryEmpty: string;
  snapshotHistoryRow: (count: number, when: string) => string;
  snapshotHistoryResumeBtn: string;
  defaultModelLabel: string;
  providerBinLabel: string;
  providerBinDesc: string;
  providerBinPlaceholder: string;
  byokSetPlaceholder: string;
  byokEmptyPlaceholder: string;
  byokClearBtn: string;
  ucliLimitsLabel: string;
  ucliLimitsDesc: string;
  ucliLimitsMaxStepsLabel: string;
  ucliLimitsMaxContextKibLabel: string;
  ucliLimitsMaxToolCallsLabel: string;
  ucliLimitsMaxOutputTokensLabel: string;
  ucliLimitsRequestTimeoutLabel: string;
  uzakgozSettingsTitle: string;
  uzakgozDirLabel: string;
  uzakgozBinLabel: string;
  uzakgozPortLabel: string;
  uzakgozPlaceholderAuto: string;
  uzakgozSettingsHint: string;
  ucliKeysTitle: string;
  ucliKeysDesc: string;
  ucliSectionRun: string;
  ucliSectionStart: string;
  ucliSectionGlobal: string;
  ucliSectionMetrics: string;
  ucliSectionCompare: string;
  ucliTabNoCli: string;
  mixedCliBadgeHint: (cli: string) => string;
  ucliLimitsPlaceholderAuto: string;
  ucliLimitsReasoningLabel: string;
  ucliLimitsReasoningHint: string;
  ucliLimitsReasoningAuto: string;
  ucliLimitsReasoningOff: string;
  ucliLimitsStreamLabel: string;
  ucliLimitsStreamHint: string;
  ucliLimitsStreamOff: string;
  ucliLimitsStreamOn: string;
  ucliLimitsShowReasoningLabel: string;
  ucliLimitsShowReasoningHint: string;
  ucliLimitsShowReasoningOn: string;
  ucliLimitsShowReasoningOff: string;
  ucliUsageWarnLabel: string;
  ucliUsageWarnDesc: string;
  ucliUsageWarnAmberLabel: string;
  ucliUsageWarnRedLabel: string;
  ucliUsageWarnPlaceholder: (def: string) => string;
  tunnelWatchLabel: string;
  tunnelWatchHint: string;
  tunnelWatchOn: string;
  tunnelWatchOff: string;
  tunnelProtocolLabel: string;
  tunnelProtocolHint: string;
  tunnelProtocolKeep: string;
  sessionAutoLabel: string;
  sessionAutoHint: string;
  sessionAutoOn: string;
  sessionAutoOff: string;
  gfxTitle: string;
  gfxYours: string;
  gfxOther: (user: string) => string;
  gfxNone: string;
  gfxLocked: string;
  gfxLock: string;
  gfxUnlock: string;
  gfxLockConfirm: string;
  gfxUnlockConfirm: string;
  gfxLockDone: string;
  gfxUnlockDone: string;
  gfxBring: string;
  gfxBringing: string;
  gfxConfirm: (user: string) => string;
  gfxConfirmYes: string;
  gfxCancel: string;
  gfxFailed: (err: string) => string;
  gfxNoSession: string;
  defaultEffortLabel: string;
  routingGuidanceLabel: string;
  routingGuidanceDesc: string;
  routingGuidancePlaceholder: string;
  ucliEndpointLabel: string;
  ucliEndpointPlaceholder: string;
  ucliEndpointHint: string;
  ucliWebLabel: string;
  ucliWebDesc: string;
  ucliWebSearchUrlLabel: string;
  ucliWebSearchUrlPlaceholder: string;
  ucliWebSearchUrlHint: string;
  ucliWebDockerLabel: string;
  ucliWebDockerHint: string;
  ucliWebDockerAuto: string;
  ucliWebDockerOff: string;
  ucliWebFetchLabel: string;
  ucliWebFetchPlaceholder: string;
  ucliWebFetchHint: string;
  ucliWebStateUrl: (url: string) => string;
  ucliWebStateUrlInvalid: string;
  ucliWebStateAuto: string;
  ucliWebStateOff: string;
  ucliWebFetchOn: string;
  ucliWebFetchOff: string;
  ucliScriptLabel: string;
  ucliScriptDesc: string;
  ucliScriptModeLabel: string;
  ucliScriptModeHint: string;
  ucliScriptOff: string;
  ucliScriptRead: string;
  ucliScriptFull: string;
  ucliAgentsLabel: string;
  ucliAgentsDesc: string;
  ucliAgentsEnabledLabel: string;
  ucliAgentsOn: string;
  ucliAgentsOff: string;
  ucliSessionCostLabel: string;
  ucliSessionCostPlaceholder: string;
  ucliAgentsAskLabel: string;
  ucliAgentsAskEditLabel: string;
  ucliAgentsCostLabel: string;
  ucliAgentsCostPlaceholder: string;
  tabHintToggle: string;
  tabSettingsGeneral: string;
  tabSettingsModels: string;
  tabSettingsFleet: string;
  tabSettingsLayout: string;
  tabSettingsUsage: string;
  tabDiagStatus: string;
  tabDiagAsk: string;
  tabDiagLog: string;
  hostPickLabel: string;
  hostOutdated: string;
  usageWarning: string;
  usageCheckBtn: string;
  usageRefreshBtn: string;
  usageAge: (secs: number | null | undefined) => string;
  usageNoState: string;
  usageChecking: string;
  usageNotSupported: string;
  usageNoSession: string;
  usageAllBusy: string;
  usageSendFailed: string;
  usageParseFailed: string;
  usageNoEndpoint: string;
  usageNoAccount: string;
  usageAuthFailed: string;
  usageNotInstalled: string;
  usageAuthRequired: string;
  usageReadFailed: string;
  usageRequestFailed: string;
  usageCheckedVia: (name: string) => string;
  contextBtn: string;
  contextChecking: string;
  contextHint: string;
  contextUnsupported: string;
  contextNoTmux: string;
  contextBusy: string;
  contextMasked: string;
  contextMaskUnknown: string;
  contextSendFailed: string;
  contextParseFailed: string;
  pagePrev: string;
  pageSizeLabel: string;
  pageNext: string;
  pageOf: (page: number, total: number) => string;
  groupRunningBadge: string;
  collapseAllBtn: string;
  expandAllBtn: string;
  searchPlaceholder: string;
  searchClear: string;
  loadingFirst: string;
  noSearchMatches: string;
  tabTeam: string;
  tabSteward: string;
  stewardDesc: string;
  stewardOff: string;
  stewardMode: (mode: string) => string;
  stewardLastTick: (ago: string) => string;
  stewardNoTick: string;
  stewardBrain: string;
  stewardTickBtn: string;
  stewardCtlEnable: string;
  stewardCtlDisable: string;
  stewardCtlBrainStart: string;
  stewardCtlBrainStop: string;
  stewardCtlTour: string;
  stewardCtlShutdown: string;
  stewardCtlShutdownConfirm: string;
  stewardShutdownKeepHint: string;
  stewardShutdownKeepLabel: string;
  stewardShutdownGo: string;
  stewardShutdownCancel: string;
  stewardIdTitle: string;
  stewardDigestDaily: string;
  stewardDigestTours: string;
  stewardDigestNone: string;
  stewardDigestTruncated: string;
  stewardIdCreateHint: string;
  stewardIdNewPlaceholder: string;
  stewardIdLabelPlaceholder: string;
  stewardIdCreate: string;
  stewardIdRole: string;
  stewardProjAddPlaceholder: string;
  stewardProjAdd: string;
  stewardProjRemove: string;
  stewardProjPause: string;
  stewardProjRun: string;
  stewardProjResume: string;
  stewardProjCloseOne: string;
  stewardProjCloseOneConfirm: (n: string) => string;
  stewardProjRemoveConfirm: (name: string) => string;
  stewardIdRemove: string;
  stewardIdRemoveConfirm: string;
  stewardIdDefaultKeep: string;
  stewardIdTransfer: string;
  stewardIdTransferHint: string;
  stewardIdProject: string;
  stewardIdTo: string;
  stewardIdDone: string;
  stewardSvcTitle: string;
  stewardSvcHint: string;
  stewardSvcNone: string;
  stewardSvcName: string;
  stewardSvcUrl: string;
  stewardSvcTokenFile: string;
  stewardSvcAdd: string;
  stewardSvcRm: string;
  stewardSvcRmConfirm: string;
  stewardSvcOpenJobs: string;
  stewardSvcNoToken: string;
  stewardJobsTitle: string;
  stewardDirTitle: string;
  stewardDirNone: string;
  stewardDirTodoOpen: string;
  stewardDirTodoClosed: string;
  stewardDirTodoMissing: string;
  stewardDirTodoHint: string;
  stewardJobsNone: string;
  stewardJobsAll: string;
  stewardJobsOpen: string;
  stewardJobsPoll: string;
  stewardJobsAck: string;
  stewardJobsAwaiting: string;
  stewardJobsSubmit: string;
  stewardJobsKind: string;
  stewardJobsFiles: string;
  stewardJobsParams: string;
  stewardJobsNote: string;
  stewardJobsSubmitted: string;
  stewardJobsBadJson: string;
  stewardActTitle: string;
  stewardActHint: string;
  stewardActDirective: string;
  stewardActHandover: string;
  stewardActRestart: string;
  stewardActStop: string;
  stewardActText: string;
  stewardActConfirm: string;
  stewardActDone: string;
  stewardLogTitle: string;
  stewardLogRefresh: string;
  stewardLogNone: string;
  stewardSdRunning: string;
  stewardCtlUp: string;
  stewardCtlUpHint: string;
  stewardCtlDrainOn: string;
  stewardCtlDrainOff: string;
  stewardDrainBanner: string;
  stewardSdDone: string;
  stewardSdLeftPaused: string;
  stewardSdCancelled: string;
  stewardSettingsTitle: string;
  stewardSetTick: string;
  stewardSetTour: string;
  stewardSetTourRetry: string;
  stewardSetIdle: string;
  stewardSetReview: string;
  stewardSetMaxActive: string;
  stewardPendingTitle: string;
  stewardSubOps: string;
  stewardSubJobs: string;
  stewardNoPending: string;
  stewardColCadence: string;
  stewardOnlyTask: string;
  stewardOnlyTaskTitle: string;
  stewardOpenTerminal: string;
  stewardSaved: string;
  stewardStatQuestions: string;
  stewardStatIdeas: string;
  stewardStatPending: string;
  stewardApiErrors: string;
  stewardStatProjects: string;
  stewardQuestionsTitle: string;
  stewardNoQuestions: string;
  stewardClosedQuestionsBadge: (n: number) => string;
  stewardClosedQuestionsHint: string;
  stewardClosedQuestionsShort: string;
  stewardAnswerPlaceholder: string;
  stewardAnswerBtn: string;
  stewardAnswered: string;
  stewardAskTitle: string;
  stewardAskPlaceholder: string;
  stewardAskOptionsPlaceholder: string;
  stewardAskBtn: string;
  stewardProjectsTitle: string;
  stewardNoProjects: string;
  stewardColProject: string;
  stewardColPhase: string;
  stewardColPriority: string;
  stewardColNext: string;
  stewardColVisit: string;
  stewardNever: string;
  stewardDetailBtn: string;
  stewardIdeasTitle: string;
  stewardNoIdeas: string;
  stewardIdeaPlaceholder: string;
  stewardIdeaProjectAuto: string;
  stewardIdeaProjectTitle: string;
  stewardIdeaAddBtn: string;
  stewardIdeaLater: string;
  stewardIdeaDrop: string;
  stewardIdeaToTodo: string;
  stewardIdeaToTbd: string;
  stewardIdeaToTodoTitle: string;
  stewardIdeaToTbdTitle: string;
  stewardIdeaExported: string;
  stewardExportTarget: string;
  stewardExportProject: string;
  stewardExportAll: string;
  stewardRecentTitle: string;
  stewardDry: string;
  stewardHostDown: string;
  stewardHostBackoff: string;
  stewardPick: string;
  rvTitle: string;
  hReviewBadge: string;
  hStewardBadge: string;
  hBrain: string;
  hReviewGroup: string;
  hInstancesGroup: string;
  hChatTool: string;
  hChatSystem: string;
  hReviewHint: string;
  rvWatchBtn: string;
  rvWatchTitle: string;
  rvTabChat: string;
  rvTabRaw: string;
  hOpenBtn: string;
  rvDesc: string;
  rvOff: string;
  rvProject: string;
  rvEnabled: string;
  rvComplete: string;
  rvNever: string;
  rvPoolAdd: string;
  rvSubBoard: string;
  rvSubSettings: string;
  rvWhereTitle: string;
  rvWhereLocalPath: string;
  rvWhereApply: string;
  rvLessons: string;
  rvLessonsDesc: string;
  rvLessonsNone: string;
  rvLessonPending: string;
  rvLessonSent: string;
  rvLessonStale: string;
  rvLessonFailed: string;
  rvLessonDone: string;
  rvLessonResend: string;
  rvLessonResent: string;
  rvWhereAsk: string;
  rvWhereLocal: string;
  rvWhereRemote: string;
  rvWhereOff: string;
  rvAddBtn: string;
  rvOnly: string;
  rvOnlyTip: string;
  rvSummary: (on: number, total: number, running: number, targets: number) => string;
  rvRemove: string;
  rvRunTitle: string;
  rvRunning: string;
  rvNoRunning: string;
  rvCancel: string;
  rvCancelAll: string;
  rvNoPool: string;
  rvNoTargets: string;
  rvOpenFile: string;
  rvChat: string;
  rvFileClose: string;
  rvTruncated: string;
  rvFindings: string;
  rvAllStates: string;
  rvAllProjects: string;
  rvNoFindings: string;
  rvVerify: string;
  rvApprove: string;
  rvReject: string;
  rvExportTodo: string;
  rvExportTbd: string;
  rvRefutedHint: string;
  rvDone: string;
  rvExported: string;
  rvSkippedSensitive: string;
  rvVerifySent: string;
  rvApproveAll: string;
  rvApproveAllDone: string;
  rvAutoVerify: string;
  rvAutoApprove: string;
  rvAutoApproveOff: string;
  rvAutoApproveP3: string;
  rvAutoApproveP2: string;
  rvAutoApproveAll: string;
  rvAutoApproveHint: string;
  rvAutoHint: string;
  rvAutoExport: string;
  rvAutoExportHint: string;
  rvManualExport: string;
  rvEvrenTitle: string;
  rvEvrenHint: string;
  rvEvrenScript: string;
  rvEvrenToolCalls: string;
  rvEvrenContextKib: string;
  rvEvrenReadKib: string;
  rvSlotsTitle: string;
  rvSlotsHint: string;
  rvSlots: string;
  rvEvrenAuto: string;
  rvEvrenAutoHint: string;
  rvEvrenQuotaDaily: string;
  rvCopilotQuota: string;
  rvCopilotBlockedUntil: string;
  rvEvrenQuotaSlots: string;
  rvEvrenQuotaBackoff: string;
  rvEvrenQuotaNone: string;
  rvAgyModels: string;
  rvEvrenModels: string;
  rvClaudeAuth: string;
  rvClaudeAuthApi: string;
  rvClaudeAuthSub: string;
  rvClaudeModels: string;
  rvModelsAll: string;
  rvVerifierTitle: string;
  rvVerifierHint: string;
  rvVerifyMode: string;
  rvVerifyModeSelf: string;
  rvVerifyModeSession: string;
  rvVerifyProvider: string;
  rvVerifyModel: string;
  rvVerifyModelDefault: string;
  stewardRowStat: (projects: number, questions: number) => string;
  stewardOn: string;
  stewardOffShort: string;
  orchDesc: string;
  orchLineupTitle: string;
  orchAddSelectedBtn: string;
  orchAddSelectedHint: string;
  orchNoSelectionMsg: string;
  orchSkippedIneligible: (names: string) => string;
  orchLineupEmpty: string;
  orchRemoveBtn: string;
  orchRoleLabel: (role: string) => string;
  orchNeedsWorkerMsg: string;
  orchBriefLabel: string;
  orchHandoffLabel: string;
  orchTaskLabel: string;
  orchTaskPlaceholder: string;
  orchVerdictHintLabel: string;
  orchVerdictHintPlaceholder: string;
  orchTimeoutLabel: string;
  orchRunBtn: string;
  orchStarting: string;
  orchRunConfirm: (names: string[], task: string) => string;
  orchCancelRunBtn: string;
  orchCancelRunConfirm: string;
  orchBackBtn: string;
  orchStatusLabel: (status: string) => string;
  orchResultStatusLabel: (status: string) => string;
  orchOutcomeMethodLabel: (method: string) => string;
  orchFinalLabel: string;
  orchTallyLabel: string;
  orchAbstainedLabel: string;
  orchHistoryTitle: string;
  orchHistoryEmpty: string;
  orchShowMoreBtn: string;
  orchViewBtn: string;
}

/** The phase badge's durations: whole seconds in (the server's clock), "45 sn" / "4 dk" / "1 sa 5 dk". */
function phaseDurTr(s: number): string {
  if (s < 60) return `${s} sn`;
  if (s < 3600) return `${Math.floor(s / 60)} dk`;
  return `${Math.floor(s / 3600)} sa ${Math.floor((s % 3600) / 60)} dk`;
}
function phaseDurEn(s: number): string {
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
}

export const STRINGS: Record<Lang, Strings> = {
  tr: {
    title: "claudeops — filo kontrolü",
    colName: "isim",
    colStatus: "durum",
    colKind: "tür",
    serverUnreachable: "sunucuya ulaşılamadı: ",
    authError: "401 — token eksik/yanlış (URL'ye doğru ?token=... ekleyin)",
    authErrorShort: "401 — token eksik/yanlış",
    unexpectedResponse: (code) => `beklenmeyen yanıt (http ${code}) — bu tünel/URL artık geçerli olmayabilir, güncel linki kontrol edin`,
    runningWord: "çalışıyor",
    configWord: "config",
    configMsg: (code, detail) => code === "valid" ? "~/.claude.json geçerli" : code === "not_found" ? "~/.claude.json bulunamadı" : code === "corrupt" ? `~/.claude.json BOZUK (${detail}) — ~/.claude/backups/'tan geri yükle` : `~/.claude.json okunamadı: ${detail}`,
    dupWarn: "⚠ DUP: ",
    fallbackAlertMsg: (n, mins) => `⚠ son ${mins} dakikada ${n} kez pencere açma tüm denemelere (retry dahil) rağmen başarısız oldu (CLI'lar yine de çalışıyor, sadece penceresiz) — gnome-terminal-server gerçekten sorunlu olabilir.`,
    fallbackAlertBtn: "Tanı sekmesine git",
    pidWord: "pid ",
    busyHint: "çalışıyor (bir turu işliyor)",
    idleHint: "boşta (prompt'ta bekliyor)",
    stoppedWord: "durdu",
    cwdHint: "tıkla: tam yolu göster/gizle",
    requestFailed: "istek başarısız: ",
    empty: "Boş.",
    emptyHint: "Boş. Yeni bir oturum başlatınca burada görünür; farklı bir sekmede arıyor olabilirsin.",
    cancelBtn: "vazgeç",
    tabRunning: "Çalışanlar",
    tabRegistered: "Kayıtlı",
    tabUcli: "ucli",
    tabDisabled: "Devre dışı",
    tabRetired: "Emekli",
    tabHistory: "Geçmiş",
    tabDesktop: "Uzak Masaüstü",
    tabTools: "Araçlar",
    tabSnapshots: "Snapshotlar",
    tabReadlist: "Okuma listesi",
    extLoading: "Eklenti yükleniyor…",
    extLoadFailed: "Eklenti sekmesi yüklenemedi",
    extIncompatible: "Eklenti sürümü bu panelle uyumsuz",
    readlistTitle: "Okuma listesi",
    readlistUnread: (u: number, n: number) => `${u} okunmamış / ${n} madde`,
    readlistHideRead: "Okunanları gizle",
    readlistShowRead: "Okunanları göster",
    readlistRefresh: "Yenile",
    readlistOpen: "Reader ile aç",
    readlistListen: "Sesli aç",
    readlistRaw: "Ham dosya",
    readlistNote: "Not (projenin oturumuna iletilir)",
    readlistMarkRead: "Okundu, notu ilet",
    readlistRead: "Okundu",
    readlistEmpty: "Gösterilecek madde yok.",
    readlistNoProject: "(projesiz)",
    readlistReaderOff: "Reader kapalı (settings.reader.dir): ham dosya açılır.",
    readlistTabDocs: "Okuma belgeleri",
    readlistTabFable: "Review raporları",
    readlistNoteFable: "Not (yalnız kaydedilir, projeye iletilmez)",
    readlistMarkReadFable: "Okundu, notu kaydet",
    readlistFiltered: (m: number, n: number) => `arama: ${m} / ${n} eşleşti`,
    tabDiag: "Tanı",
    tabMetrics: "Metrikler",
    tabSettings: "Ayarlar",
    desktopDesc: "Makinenin ekran görüntüsünü canlı izle (2 fps). Kapatmayı unutma, açıkken sürekli ekran yakalıyor.",
    desktopStartBtn: "Başlat",
    desktopStopBtn: "Durdur",
    audioOnBtn: "Sesi aç",
    audioOffBtn: "Sesi kapat",
    audioHint: "Bilgisayarın çıkış sesi (kulaklık/hoparlör) canlı akar; gecikme 1-3 sn. Kapatınca akış durur.",
    audioError: "Ses akışı açılamadı (araç eksik, çıkış yok ya da çok dinleyici).",
    desktopStarting: "başlatılıyor… (ilk seferde derleme birkaç saniye sürebilir)",
    desktopStopping: "durduruluyor…",
    desktopConnecting: "bağlanıyor…",
    desktopWaitingFrame: "ilk görüntü bekleniyor…",
    desktopControlOnBtn: "Kontrolü Al",
    desktopControlOffBtn: "Kontrolü Bırak",
    desktopControlHint: "Kontrol açık: tıklama/scroll/yazı makineye gerçek zamanlı gidiyor — GERÇEK fare/klavyeyle aynı, biri fiziksel olarak kullanıyorsa çakışabilir. Kısayol tuşları (Ctrl/Alt/⌘ kombinasyonları) henüz desteklenmiyor.",
    desktopCursorToggle: "İmleci göster",
    selWord: "seçili",
    selectNeedsHo: "needs-ho seç",
    selectAttention: "dikkat gerekenleri seç",
    selectWindowless: "penceresizleri seç",
    mirrorAllBtn: "uzak pencereleri aç",
    mirrorAllHint:
      "Uzak host'lardaki çalışan oturumların yerel masaüstü (mirror) pencerelerini açar. Seçim varsa yalnız seçilenler, yoksa penceresi açık olmayan tümü. 4'lü gruplarla açılır; zaten açık olanlar tekrar açılmaz.",
    mirrorAllNone: "Açılacak uzak oturum yok (hepsinin penceresi açık ya da uzakta çalışan tmux oturumu yok).",
    mirrorAllConfirm: (names) => `${names.length} uzak oturumun masaüstü penceresi açılsın mı?\n\n${names.join(", ")}`,
    closeRemoteBtn: (host) => `${host}: tüm CLI'ları kapat`,
    closeRemoteHint:
      "Bu host'taki çalışan oturumların HEPSİNİ devir + kapat ile kapatır (her biri önce devir alır, devir alınamazsa kapatılmaz). shell_*, cops* ve rvw_* oturumları hariç tutulur.",
    closeRemoteConfirm: (host, names, skipped) =>
      `${host} üzerindeki ${names.length} oturum devir + kapat ile kapatılsın mı?\n\n${names.join(", ")}` +
      (skipped.length ? `\n\nHariç tutulan (shell_*, cops*, rvw_*): ${skipped.join(", ")}` : ""),
    closeRemoteNone: "Kapatılacak uzak oturum yok (hepsi hariç tutulan türde ya da çalışan yok).",
    windowlessSelectHint:
      "Ekranda penceresi olmayan (tmux'ta arkada koşan) yerel oturumları seçer. Hiçbir şey durdurmaz: işi bitenleri 'durdur' ile sen kapatırsın. Uzak host'lar dahil değil.",
    windowlessUnknown: "Penceresiz listesi şu an bilinmiyor (tmux yanıt vermedi); hiçbir şey seçilmedi.",
    windowlessNone: "Penceresiz çalışan yerel oturum yok.",
    attentionHint: "boşta olan (meşgul değil) VE AYRICA satır uyarı eşiğine (Ayarlar) ulaşmış olanları seçer — ikisi birden gerekir",
    hoCol: "ho?",
    hoHint: "handover gerekli mi? (repo kirli / untracked / baseline'dan beri commit / RFH yok — sinyallerden biri)",
    hoUnknown: "?",
    stopBtn: "devir + kapat",
    forceStopBtn: "kapat",
    legendForceStop: "DEVİRSİZ kapatır (force): kayıtlı proje oturumunda devir alınmaz, konuşma bağlamı devredilmeden gider; onay sorar",
    stopWaiting: (n, total) => `devir bekleniyor: ${n}/${total} oturum`,
    stopStatusLost: "durum alınamadı (servis yeniden başlamış olabilir); oturum KAPATILMAMIŞ olabilir, kontrol edin ya da \"kapat\" kullanın",
    stopStatusTimeout: "devir durumu zamanında alınamadı; oturumun durumunu kontrol edin",
    stopFailHint: "Devir hata verdiyse ya da takıldıysa \"kapat\" (devirsiz) düğmesini kullanabilirsiniz.",
    disableBtn: "devre dışı bırak",
    retireBtn: "emekli et",
    resetBtn: "durdur + sıfırdan başlat",
    bulkStartBtn: "başlat",
    handoverBtn: "handover",
    compactBtn: "compact",
    legendStop: "önce devir alır, sonra kapatır (kayıtlı proje oturumu); değnekçi kapalı/kayıtsız oturumda doğrudan kapatır. Sadece process/pencereyi kapatır — kayıt AKTİF kalır, \"Kayıtlı\" sekmesinden devam ettirilir; instance (↳) ise \"Geçmiş\" sekmesine düşer",
    legendDisable: "durdurur + otomasyon (guard) bir daha AÇMAZ — \"Devre dışı\" sekmesine taşınır, oradan geri alınır; instance'ta (↳) sadece durdurur",
    legendRetire: "durdurur + arşive kaldırır — \"Emekli\" sekmesine taşınır, \"tekrar işe al\" ile döner; instance'ta (↳) sadece durdurur",
    legendReset: "durdurur + roster/varsayılan ayarlarla sıfırdan (--new) yeniden başlatır (elle seçilmiş tek-seferlik bir model/effort korunmaz) — eski konuşma/context atılır, kayıt aktif kalır",
    legendRestart: "çalışıyorsa durdurur, sonra AYNI blueprint'ten YENİ isimle taze bir kayıt başlatır — eski kayıt durur ama konuşması kaybolmaz (Kayıtlı/Geçmiş'te kalır); en sık ihtiyaç duyulan, varsayılan aksiyon",
    legendNewchatBulk: "mevcut kaydı hiç durdurmadan AYNI blueprint'ten AYRI, ek bir yeni chat açar — ikisi birden aynı anda çalışmaya devam eder",
    legendBulkStart: "seçili kayıtlı (durdurulmuş) oturumları varsayılan parametrelerle (kayıtlı/varsayılan model, permission=auto, en yüksek effort, resume — fresh değil) tek tek başlatır",
    legendHandover: "wrap-up mesajı gönderip AYNI geçmişle yeniden açar (kapat+devam) — commit/push + not düşme için",
    legendCompact: "konuşmayı sıkıştırıp (context özetlenir) AYNI geçmişle yeniden açar — sadece claude CLI, birkaç dakika sürebilir",
    bulkConfirm: (label, expl, names) => `${label} — ${expl}\n\nseçili (${names.length}): ${names.join(', ')}\n\nDevam edilsin mi?`,
    bulkSkippedUnreg: "kayıtsız olduğu için atlanacak: ",
    bulkSkippedInside: (names) => `shell içinde elle açıldığı için atlanacak (terminalden elle yapın): ${names}`,
    bulkSkippedInsideStop: (names, closeBtn) => `shell içinde elle açıldığı için devir alınamaz, ATLANACAK: ${names}. "${closeBtn}" düğmesi yalnız claude'u durdurur (kabuk kalır).`,
    bulkDone: (ok, fail) => `bitti — ${ok} tamam` + (fail ? `, ${fail} hata` : ''),
    optionsBtn: "seçenekler ▾",
    startBtn: "başlat ▾",
    terminalBtn: "terminal",
    remoteTerminalHint: "uzak host terminali henüz desteklenmiyor — bu sürümde sadece local session'lar için çalışır",
    termPlaceholder: "komut yaz — Enter/Gönder yollar, Shift+Enter yeni satır…",
    termMaskedPlaceholder: "gizli girdi (parola?)…",
    termMaskedHint: "🔒 bu pane şu an gizli bir girdi bekliyor (ör. parola) — yazdığınız burada gizlenir",
    termSend: "gönder",
    termSendFailed: "Gönderilemedi, metin kutuya geri konuldu",
    termLiveLabel: "canlı yazma",
    termLiveHint: "açıkken siyah terminal alanına tıklayıp doğrudan yazabilirsiniz — her tuş (ok tuşları, ctrl-c, Enter dahil) anında CLI'a gider, alttaki kutuya gerek kalmaz. Kapalıyken terminal salt-okunur bir aynadır. Tercih bu tarayıcıda hatırlanır.",
    termLiveOn: "⌨ canlı yazma açık — terminale tıklayıp yazın; tuşlar doğrudan CLI'a gider (yazdıklarınız ~200ms'lik ekran yenilemesinde görünür)",
    termCtrlLabel: "ctrl",
    termCtrlHint: "işaretliyken canlı yazmada bastığınız her harf Ctrl+harf olarak gider (ör. x → Ctrl-X) — fiziksel Ctrl tuşu olmayan dokunmatik klavyeler için. Check/uncheck gibi çalışır: siz kaldırana kadar işaretli kalır (tek basışta kendi kendine kapanmaz). Art arda birden fazla Ctrl+harf göndermek için (ör. Ctrl-X sonra Ctrl-S) işaretli bırakıp ikisini de yazın; aralarına düz bir harf (ör. Ctrl-X sonra düz v) sokmak için harften önce işareti kaldırın.",
    termCtrlNeedsLive: "Ctrl+harf terminale gitmedi: canlı yazmayı açın ya da alttaki ctrl-c / ctrl-d düğmesini kullanın.",
    termCtrlOn: "⎈ ctrl işaretli — bastığınız harfler Ctrl+harf olarak gider, siz kaldırana kadar",
    termGone: (err) => `✗ ${err}`,
    termScrolledHint: "⏸ yukarı kaydırdınız — canlı akış duraklatıldı, dibe dönünce devam eder",
    termHistoryBtn: "⇡ geçmiş",
    termHistoryBtnHint: "Önceki çıktıyı (scrollback) yükler; bu sırada canlı akış duraklar. Yukarı kaydırmak da aynısını yapar.",
    termHistoryLoading: "⏳ geçmiş yükleniyor…",
    termLiveBtn: "⇣ canlı",
    termLiveBtnHint: "Geçmişi kapatıp canlı görünüme dön",
    termHistorySize: (size, limit) => `${size}/${limit} satır`,
    termHistorySizeHint: "bu pane'in tmux scrollback'i — limite ulaşınca tmux en eski satırları siler; buraya yaklaşması genelde bir handover için iyi bir işarettir",
    termCopyBtn: "kopyala",
    termCopied: "✓ kopyalandı",
    termCopyHint: "görünen çıktıyı panoya kopyala (mobilde dokunarak seçim güvenilir değil)",
    termModeLabel: "mod",
    termModeHint: "izin modu — seçili görünen, pane'in durum çubuğundan OKUNAN gerçek moddur; değiştirmek CLI'nin Shift+Tab döngüsünü kullanır (birkaç saniye sürebilir). Döngüde olmayan bir mod seçilirse tam tur atılıp başlangıç moduna dönülür, hiçbir şey değişmez; bypassPermissions/dontAsk sadece başlatırken ayarlanabilir",
    termModePick: "mod seç…",
    termModeApplying: "uygulanıyor…",
    termModelLabel: "model",
    termModelHint: "/model komutunu gönderir — CLI kabul etmezse terminalde açılan seçiciden elle seçin. Seçili görünen değer session'ın BAŞLATILDIĞI model (canlı /model değişikliği claude'da geri okunamıyor, sadece siz buradan değiştirirseniz güncellenir).",
    termModelPick: "model seç…",
    termEffortLabel: "effort",
    termEffortHint: "session'ın başlatıldığı effort değeri (komut satırından okundu) — canlı değiştirilemiyor, değiştirmek için session'ı o effort'la yeniden başlatın",
    termOpen: "aç",
    tabTermView: "terminal",
    tabChatView: "sohbet",
    chatModeLast: "son mesaj",
    chatModeFull: "tüm session",
    chatYou: "Sen",
    chatAssistant: "Asistan",
    chatEmpty: "(boş)",
    chatCompacted: "Bağlam sıkıştırıldı (compaction)",
    chatSummary: "Sıkıştırma özeti (aç/kapat)",
    chatUnsupported: "bu CLI için sohbet görünümü henüz yok — terminal sekmesini kullanın",
    chatLoadError: "yüklenemedi: ",
    tabFilesView: "dosyalar",
    tabInfoView: "bilgi",
    viewBtn: "görüntüle",
    readOnlySessionHint: "Bu session çalışmıyor — burada son sohbet ve dosyalar salt-okunur gösteriliyor, terminal yok.",
    filesEmpty: "(boş klasör)",
    filesLoadError: "yüklenemedi: ",
    filesUp: "⬆ yukarı",
    filesDownload: "indir",
    filesView: "görüntüle",
    filesReaderRead: "Reader'da oku",
    filesReaderListen: "Sesli oku",
    filesRootLabel: "kök:",
    filesOpenVscode: "VS Code'da Aç",
    filesOpenVscodeHint: "Yeni bir VS Code penceresi açar — sadece fiziksel olarak makinenin başındaysan (veya Uzak Masaüstü'yle görüyorsan) işe yarar, panelden görüntülenemez.",
    filesUpload: "⬆ yükle",
    filesUploadHint: "veya dosyaları buraya sürükleyin",
    filesUploadError: "yükleme başarısız: ",
    filesUploadConfirmOverwrite: "'{name}' zaten var, üzerine yazılsın mı?",
    filesNewFolder: "+ 📁 yeni klasör",
    filesNewFolderPrompt: "yeni klasör adı:",
    filesDelete: "🗑",
    filesDeleteConfirm: "'{name}' silinsin mi? Bu geri alınamaz.",
    filesDeleteConfirmFolder: "'{name}' klasörü İÇİNDEKİ HER ŞEYLE birlikte silinsin mi? Bu geri alınamaz.",
    filesRename: "✏️",
    filesRenamePrompt: "yeni ad:",
    filesEdit: "📝",
    filesSave: "kaydet",
    filesSaveError: "kaydedilemedi: ",
    filesActionError: "işlem başarısız: ",
    nothingRunning: "Hiçbir şey çalışmıyor — \"Kayıtlı\" sekmesinden başlatın.",
    nothingRunningAction: "Kayıtlı sekmesine git",
    unregBadge: "kayıtsız",
    unregHint: "roster.tsv'de kayıtlı değil (proc-scan'den bulundu) — claudeops'un açmadığı bir pencere; \"devral\"a basarsanız remote-control eklenip roster'a kalıcı kaydedilir",
    adoptBtn: "devral (remote ekle)",
    adoptWarn: (name) => `⚠ ${name} claudeops'un açmadığı bir pencere (elle/başka yerden açılmış). "devral" bu pencereyi KAPATIR ve seçtiğiniz isimle AYRI, YENİ bir pencerede --remote-control ile açar (aynı geçmişle, --resume) — şu an baktığınız pencerenin kendisi değil, yeni bir pencere.`,
    adoptNameLabel: "yeni isim (remote-control adı)",
    adopting: "devralınıyor… (~10-20s)",
    adopted: "devralındı, yeni isim: ",
    noneRegistered: "Durdurulmuş kayıtlı proje yok — hepsi çalışıyor ya da liste boş.",
    registerTitle: "+ Yeni proje kaydet",
    registerDesc: "(klasörü roster'a ekler, başlatmaz — sonra yukarıdaki listeden başlatırsınız)",
    registerNameLabel: "isim (küçük harf, rakam, _)",
    registerCwdLabel: "klasör (tam yol)",
    registerSave: "kaydet",
    registerSuccess: (name) => `✓ "${name}" kaydedildi — Kayıtlı listesinde "Başlat"a basın`,
    registerSaving: "kaydediliyor…",
    editBtn: "✎ düzenle",
    editTitle: "isim/klasör/model düzenle",
    editSave: "kaydet",
    editCancel: "vazgeç",
    reactivateBtn: "tekrar işe al + başlat",
    historyDesc:
      "Durdurulmuş instance'lar: bir blueprint'ten 'yeni sohbet' ile açılıp sonra durdurulan tarihli session'lar. " +
      "'Devam ettir' aynı isimle, kaldığı konuşmadan açar; 'Unut' kaydı sadece bu listeden siler, konuşma dosyalarına dokunmaz.",
    historyCount: (count) => `${count} durdurulmuş instance`,
    historyResumeBtn: "devam ettir",
    historyForgetBtn: "unut",
    historyForgetConfirm: (name) => `${name} geçmişten silinsin mi? Konuşma dosyalarına dokunulmaz.`,
    historyNoBlueprint: "(blueprint yok)",
    historyHostError: (host, msg) => `${host}: geçmiş alınamadı (${msg})`,
    instanceBadgeHint: (bp) => `instance: "${bp}" blueprint'inden açıldı`,
    modeResume: "devam ettir",
    modeReset: "sıfırla ve başlat",
    modeNewchat: "yeni chat aç",
    modeRestart: "durdur + yeni isimle başlat",
    modeChoiceNewchatOnly: "Ayrı yeni chat aç (mevcuduna dokunmaz)",
    modeChoiceResume: "Devam ettir (kaldığı yerden)",
    modeChoiceReset: "Bu ismi SIFIRLA (--new, geçmiş bir daha görünmez — nadiren gereken bir seçenek)",
    modeChoiceNewchat: "Ayrı yeni chat aç (yeni isimle, mevcuduna dokunmaz)",
    modeChoiceRestart: "Durdur + YENİ isimle taze başlat (bu kayıt durur ama konuşması kaybolmaz)",
    runningNote: (name) => `⚠ ${name} şu an ÇALIŞIYOR — "Durdur + yeni isimle başlat" onu durdurup YENİ isimle taze bir kayıt açar (bu kayıt durur, konuşması kaybolmaz); "Yeni chat aç" ${name}'a hiç dokunmadan AYRI, ek bir chat açar; "Sıfırla" ise onu durdurup AYNI isimle sıfırdan başlatır (mevcut konuşma bir daha görünmez — nadiren gerekir).`,
    pmLabel: "permission-mode",
    effortLabel: "effort",
    modelLabel: "model",
    cliLabel: "CLI",
    autoNameHint: (name, date) => `isim otomatik: ${name}${date} (çakışırsa _1, _2…)`,
    starting: "başlıyor…",
    newChatStarted: "yeni chat başlatıldı: ",
    restartRolledBack: (name) => `${name}: yeni chat açılamadı, eski oturum aynı ayarlarla geri başlatıldı`,
    restartRollbackFailed: (name) => `${name}: yeni chat açılamadı ve eski oturum geri başlatılamadı (oturumsuz kaldı, elle Başlat'a bas)`,
    layoutDesc: "X11 masaüstü — Wayland'da/kilitli ekranda çalışmaz",
    layoutMissingPrefix: "⚠ eksik: ",
    layoutMissingSuffix: " — kurmak için: sudo apt install -y ",
    layoutPinLabel: "pin (ws0'a sabit, virgülle)",
    layoutGroupsLabel: "group'lar ( | ile ayrılmış birden fazla grup, her grup virgüllü)",
    layoutClaudeOnly: "sadece claude pencereleri",
    layoutDryRun: "sadece planı göster (uygulama)",
    layoutApply: "layout uygula",
    layoutApplying: "uygulanıyor…",
    windowsWord: "pencere",
    skippedWord: "atlandı",
    diagDesc: "Fleet'in tüm \"start\"ları sessizce başarısız olabiliyor — iki bağımsız, birbirinden ayrı sebepten (web sunucu ya da gnome-terminal-server'ın kendi uzun çalışma süresi). Aşağıda ikisinin durumu + tek-tıkla test/fix.",
    diagWebUptime: "web sunucu (bu panel)",
    diagGtUptime: "gnome-terminal-server",
    diagUptimeUnknown: "bilinmiyor",
    diagGtNotFound: "çalışmıyor (henüz hiç pencere açılmamış olabilir — sorun değil)",
    diagTestBtn: "spawn sağlık testi",
    diagTesting: "test ediliyor… (~2s, kısa bir pencere açılıp kendi kendine kapanacak)",
    diagTestOk: "✓ gnome-terminal sağlıklı — test penceresi başarıyla açıldı ve doğrulandı",
    diagTestFailWindow: "✗ pencere açılmadı/doğrulanamadı",
    diagTestFailStderr: (e) => `✗ gnome-terminal hata verdi:\n${e}`,
    diagRestartBtn: "gnome-terminal-server'ı yeniden başlat",
    diagRestartConfirm: (n) => `Açık TÜM gnome-terminal pencereleri kapanacak (fleet'in ${n} çalışan penceresi dahil, varsa filoyla ilgisiz başka terminal pencereleri de) — tmux session'lar/claude process'leri ETKİLENMEZ, sadece görünür pencereler kaybolur. Bir sonraki pencere açma isteğinde otomatik yeniden doğar. Devam edilsin mi?`,
    diagRestarting: "yeniden başlatılıyor…",
    diagRestartDone: (r) => `✓ kapatıldı (${r}) — bir sonraki spawn'da otomatik yeniden doğacak`,
    diagRefreshHint: "çalışma süreleri her 4s otomatik güncellenir",
    regSubList: "Kayıtlı",
    snapSubNow: "Şimdiki",
    snapSubHistory: "Geçmiş",
    orchSubRun: "Çalıştır",
    regSubNew: "Yeni kayıt",
    diagOrphans: (list) => `⚠ terminalsiz süreçler (pty yok, tmux yok): ${list} — "boşa" = 10 dk boyunca >=%50 CPU; Çalışan sekmesinden Durdur ile kapatılır`,
    diagCpuHog: (items) => `⚠ yüksek CPU (tek süreç ortalama %300 üstü, panel yavaşlayabilir; öldürülmez): ${items}`,
    diagOrphanWatch: (items) => `⚠ sahipsiz kaynak (cops'un tanımadığı, 1 saatten eski; otomatik öldürülmez): ${items}`,
    diagWindowless: (names) => `⚠ penceresiz çalışıyor (gnome-terminal fallback, tmux-only): ${names} — panelde görünmezler, sadece "terminal" butonuyla erişilir`,
    windowlessBadge: "penceresiz",
    insideBadge: (session) => `${session} içinde`,
    insideHint: (session) => `${session} oturumunun içinde elle açılmış: terminal ve girdi o pencereye gider, Durdur yalnız bu süreci kapatır (kabuk kalır). Devir, compact, rc, devral ve yeniden başlatma bu satırda çalışmaz.`,
    noTerminalBadge: "terminali yok",
    noTerminalHint: "Terminali yok (pty silinmiş, tmux yok): süreç sahipsiz kalmış. Panelden Durdur ile kapatabilirsin (takılırsa 10 sn sonra zorla).",
    idleSpinBadge: "boşa dönüyor?",
    idleSpinHint: "Terminalsiz ve CPU yüksek: takılı döngüde olabilir. Durdur zorlamalı kapatır.",
    waitingBadge: "cevap bekliyor",
    waitingHint: (what, minutes) =>
      `Oturum onay/girdi kutusunda bekliyor (${what})${minutes != null ? `, ${minutes} dk'dır` : ""}. Değnekçi bu sırada kapatmaz ve yeniden açmaz; terminali açıp cevaplayın.`,
    windowlessHint: "gnome-terminal penceresi yok (tmux-only fallback) — CLI çalışıyor, sadece görünür pencere yok. \"pencere aç\" ile CLI yeniden başlamadan bir pencere bağlayabilirsin.",
    usageBadge: (tokens, requests, floor, quota) =>
      `${floor ? "≥" : ""}${tokens} token · ${requests} istek${quota ? ` · kota ≈${quota}` : ""}`,
    usageHint: (u) => {
      const n = (x: number) => x.toLocaleString("tr-TR");
      const cachedPct = u.prompt_tokens > 0 ? ` (%${Math.round((100 * u.cached_tokens) / u.prompt_tokens)})` : "";
      const floor = u.unmetered > 0 || u.reported < u.requests;
      return [
        "Bu ucli sürecinin başından beri (tüm görevler, başarısız olanlar dahil):",
        `istek: ${n(u.requests)}${u.reported < u.requests ? ` (uç nokta yalnız ${n(u.reported)} tanesinin usage'ını bildirdi)` : ""}`,
        `girdi: ${n(u.prompt_tokens)} token, ${n(u.cached_tokens)} tanesi önbellekli${cachedPct}`,
        `çıktı: ${n(u.completion_tokens)} token (bunun ${n(u.reasoning_tokens)} tanesi akıl yürütme)`,
        ...(u.quota_tokens != null
          ? [`kota eşdeğeri: ≈${n(u.quota_tokens)} token (Evren önbellekli girdiyi %3 sayar; hesap kotasına yansıyan budur, ham toplam değil)`]
          : []),
        ...((u.warn ?? 0) > 0
          ? [`⚠ ${(u.warn ?? 0) >= 2 ? "kırmızı" : "amber"} uyarı eşiği aşıldı (Ayarlar > ucli kullanım uyarısı; yalnız renk, hiçbir şey durdurulmaz)`]
          : []),
        ...(u.unmetered > 0
          ? [`cevapsız deneme: ${n(u.unmetered)} (zaman aşımı ya da sunucu hatası; sunucu sayıyor ama tokeni bilinmiyor)`]
          : []),
        ...(floor ? ["≥: gerçek yakım gösterilenden fazla olabilir, az olamaz"] : []),
      ].join("\n");
    },
    pmAllowCreateHint:
      "allow-create: yalnız YENİ dosya yaratır; var olan bir dosyayı değiştiremez, silemez, taşıyamaz. 'Önce iskeleti yaz, sonra doldur' çalışmaz: ikinci yazma reddedilir, raporu tek seferde yazdır.",
    failedTurnsBadge: (n) => `${n} başarısız tur`,
    failedTurnsHint: (n, err) => `${n} tur modele ulaştıktan sonra hatayla öldü (ucli .ucli/chat/failed/ kayıtları)${err ? `. Son hata: ${err}` : ""}`,
    phaseBadge: (p) => {
      const e = p.elapsed ?? null;
      const d = e != null ? ` ${phaseDurTr(e)}` : "";
      const quiet = p.idle != null && p.idle >= 20 ? ` · ${phaseDurTr(p.idle)} sessiz` : "";
      const kib = p.streamed_bytes != null ? ` · ${Math.max(1, Math.round(p.streamed_bytes / 1024))} KiB` : "";
      const tries = p.max_attempts ? ` ${p.attempt ?? 1}/${p.max_attempts}` : "";
      const again = (p.attempt ?? 1) > 1 && p.max_attempts ? ` (${p.attempt}/${p.max_attempts})` : "";
      const left = phaseDurTr(Math.max(0, (p.wait_secs ?? 0) - (e ?? 0)));
      switch (p.name) {
        case "waiting_response":
          return `⏳ yanıt bekliyor${d}${again}`;
        case "thinking":
          return `💭 düşünüyor${d}${kib}${quiet}${again}`;
        case "writing":
          return `✍ yazıyor${d}${kib}${quiet}${again}`;
        case "retry_backoff":
          return `↻ yeniden deneme${tries}, ${left} sonra`;
        case "rate_limited":
          return `⏸ kota sınırı${tries}, ${left} bekliyor`;
        default:
          return `${p.name}${d}`;
      }
    },
    phaseHint: (p) => {
      const what: Record<string, string> = {
        waiting_response: "yanıt bekliyor: istek gönderildi, yanıt henüz gelmedi",
        thinking: "düşünüyor: model akıl yürütme parçalarını akıtıyor",
        writing: "yazıyor: model cevap metnini akıtıyor",
        retry_backoff: "yeniden deneme bekleniyor: son deneme başarısız oldu",
        rate_limited: "kota/hız sınırı (429): ucli bekleyip yeniden deneyecek",
      };
      return [
        "Şu anki model çağrısı (ucli durum dosyası):",
        what[p.name] ?? `bilinmeyen aşama: ${p.name}`,
        ...(p.elapsed != null ? [`bu aşama ${phaseDurTr(p.elapsed)} sürüyor`] : []),
        ...(p.max_attempts ? [`deneme: ${p.attempt ?? 1}/${p.max_attempts}`] : []),
        ...(p.detail ? [`son hata: ${p.detail}`] : []),
        ...(p.streamed_bytes != null ? [`alınan akış: ${Math.round(p.streamed_bytes / 1024)} KiB (ham SSE baytı, token değil)`] : []),
        ...(p.streamed_bytes != null && p.idle != null ? [`son bayt ${phaseDurTr(p.idle)} önce geldi`] : []),
        ...(p.name === "waiting_response"
          ? ["Oturum --stream olmadan çalışıyorsa yanıt tek parça gelir: düşünüyor/yazıyor ayrımı görünmez, yalnız bekleme süresi görünür."]
          : []),
        ...((p.warn ?? 0) > 0
          ? [
              p.name === "waiting_response"
                ? `⚠ ${(p.warn ?? 0) >= 2 ? "kırmızı" : "amber"}: yanıt uzun süredir gelmiyor (ucli'nin istek zaman aşımı varsayılan 600 sn); çağrı takılmış olabilir`
                : p.name === "thinking" || p.name === "writing"
                  ? `⚠ ${(p.warn ?? 0) >= 2 ? "kırmızı" : "amber"}: akış durdu, uzun süredir yeni bayt gelmiyor; bağlantı donmuş olabilir`
                  : "⚠ amber: ucli çağrıyı yeniden deniyor",
              "Yalnız bilgi: hiçbir şey durdurulmaz.",
            ]
          : []),
      ].join("\n");
    },
    cacheDur: (min) => (min <= 60 ? `${min} dk` : min < 2880 ? `${Math.round(min / 60)} sa` : `${Math.round(min / 1440)} g`),
    cacheBadge: (state, dur) => (state === "cold" ? `❄ ${dur}` : state === "expiring" ? "♨ <5 dk" : `♨ ${dur}`),
    modelUsageLabel: (min, calls, read, fresh) => `Fable son ${min} dk: ${calls} çağrı · okuma ${read} · yazma ${fresh}`,
    modelUsageHint: (min) =>
      `Son ${min} dakikanın model bazlı token kullanımı (okuma = cache okuma, yazma = girdi + cache yazma). Fable en pahalı model; altında diğer aileler ve en çok harcayan Fable oturumları/alt ajanlar.`,
    usageTotalHint: (main, subs, nSubs) =>
      `Bu oturumun şimdiye kadarki toplam token harcaması (ana oturum + alt ajanlar; aynı cevap bir kez sayılır).\nAna oturum: ${main}\nAlt ajanlar (${nSubs}): ${subs}`,
    ctxBadgeHint: (tokens, warn) =>
      `Bağlam boyutu: ${tokens.toLocaleString("tr-TR")} token (her tur tamamı yeniden okunur).` +
      (warn ? ` Değnekçi ${warn.toLocaleString("tr-TR")} token'da devir yapar.` : " Değnekçi token eşiği kapalı."),
    cacheHint: (state, age, left) =>
      [
        `İstem önbelleği (1 saatlik): son gerçek model isteği ${age} önce.`,
        state === "cold"
          ? "SOĞUK: bu oturuma yazılan ilk mesaj bağlamın tamamını yeniden yazar (okumadan çok daha pahalı)."
          : `Sıcak: yaklaşık ${left} sonra soğur; soğuyunca bir sonraki mesaj tüm bağlamı yeniden yazar.`,
        "Yalnız izleme: hiçbir şeyi değiştirmez.",
      ].join("\n"),
    openWindowBtn: "pencere aç",
    openingWindow: "pencere açılıyor…",
    mirrorBtn: "masaüstüne aç",
    mirrorBtnHint: (host) =>
      `Bu makinenin masaüstünde canlı, salt-okunur bir terminal penceresi açar ("cops watch"); session "${host}" host'unda çalışmaya devam eder. Zaten açıksa öne getirir.`,
    mirrorStateOpen: "masaüstünde AÇIK: tıklayınca mevcut pencereyi öne getirir",
    mirrorStateClosed: "masaüstünde KAPALI: tıklayınca yeni pencere açar",
    openingMirror: "açılıyor…",
    mirrorOpened: (label) => `masaüstünde açıldı: ${label}`,
    mirrorAlreadyOpen: (label, focused) =>
      focused ? `${label}: zaten açık, öne getirildi` : `${label}: zaten açık (öne getirilemedi, masaüstlerine bak)`,
    diagAskCliLabel: "CLI",
    diagAskQuestionLabel: "ek soru (opsiyonel)",
    diagAskQuestionPlaceholder: "boş bırakılırsa genel teşhis istenir",
    diagAskBtn: "bu CLI ile sor",
    diagAsking: "açılıyor… (~10-20s)",
    diagAskStarted: (name) => `✓ açıldı: ${name} — terminal'de canlı yanıt görünecek`,
    ioFieldMeta: {
      model: { label: "model", placeholder: "deepseek-v4-flash" },
      endpoint: { label: "endpoint (opsiyonel)", placeholder: "boşsa yerel Ollama" },
      api_key: { label: "API anahtarı (opsiyonel, hiçbir yere kaydedilmez)" },
      api_key_env: { label: "API key env adı (opsiyonel)", placeholder: "UCLI_API_KEY" },
    },
    diagUcliHint: "ucli (unified-cli) rust agent'ına doğrudan soru sor — fleet session AÇMAZ, tmux/Terminal yok, cevap burada görünür. TOBEDECIDED#44(b).",
    diagUcliCwdLabel: "proje dizini",
    diagUcliCwdPlaceholder: "ör. /home/fatihyuce/work/projects/...",
    diagUcliNewSession: "— yeni —",
    diagUcliNewSessionNameLabel: "yeni session adı",
    diagUcliPromptLabel: "prompt",
    diagUcliPromptPlaceholder: "ucli'ye ne sormak istiyorsun?",
    diagUcliModelLabel: "model",
    diagUcliEndpointLabel: "endpoint (opsiyonel)",
    diagUcliEndpointPlaceholder: "boşsa yerel Ollama (http://localhost:11434/v1)",
    diagUcliApiKeyLabel: "API anahtarı (opsiyonel, hiçbir yere kaydedilmez)",
    diagUcliSessionLabel: "session adı (opsiyonel)",
    diagUcliSessionPlaceholder: "verilirse turlar arası hatırlar (.ucli/chat/İSİM.jsonl)",
    diagUcliBtn: "ucli'ye sor",
    diagUcliAsking: "soruluyor…",
    diagUcliResult: (answer, rounds, calls) => `${answer}\n\n(${rounds} model turu, ${calls} araç çağrısı)`,
    diagLogTitle: "son diag-log kayıtları",
    diagLogLoading: "yükleniyor…",
    diagRunAfterFail: "Tanı sekmesine geçip spawn sağlık testi çalıştırılsın mı?",
    handoverMsgTitle: "handover metni",
    handoverMsgHint: "handover butonunun gönderdiği wrap-up mesajı, şu an seçili dilde — ayrı bir CLI açmadan kopyalayıp elle yapıştırabilirsiniz",
    protectedBadge: "dikkat",
    protectedHint: "guard'ı ayakta tutuyor — toplu seçimde/işlemde dikkatli olun",
    hostBadgeHint: (host) => `"${host}" host'unda çalışıyor (local değil)`,
    hostProbeTitle: "adres yoklaması (birkaç dk'da bir; en hızlı sağlıklı adres seçilir)",
    hostProbeActive: "aktif",
    hostProbeStats: (ms, avg, fails, total) => `${ms == null ? "erişilemedi" : `${ms} ms`} · ort. ${avg ?? "-"} ms · hata ${fails} (toplam ${total})`,
    hostProbeScore: (score, med, p90, failRate, n, warm) =>
      !warm ? `ısınıyor (${n} deneme)` : score == null ? `puan yok (hiç başarı yok, ${n} deneme)` : `puan ${score} (medyan ${med} / p90 ${p90} ms, hata %${Math.round(failRate * 100)}, ${n} deneme)`,
    ownerBadgeHint: (uid) => `oturum sahibi: ${uid}`,
    modelLiveDiffersHint: (registered) =>
      `Session şu an bu modelle çalışıyor (canlıda değiştirilmiş ya da tek seferlik açılmış). Kayıtlı/başlatma modeli: ${registered}`,
    hostsUnreachableMsg: (names) => `⚠ ${names.length} host erişilemez: ${names.join(", ")}`,
    hostsTitle: "Uzak host'lar",
    hostsDesc:
      "Başka bir makinede çalışan claudeops panelini buraya bağlayın — o makinenin oturumları yukarıdaki listelere host rozetiyle eklenir.",
    hostNameLabel: "isim",
    hostBaseUrlLabel: "tunnel URL",
    hostTokenLabel: "token",
    hostExtraUrlsLabel: "yedek URL'ler (opsiyonel)",
    hostExtraUrlsHint:
      "virgül/satırla ayrılmış — birincisi (yukarıdaki) çalışmazsa sırayla denenir, çalışan otomatik öne geçer",
    hostAddBtn: "host ekle",
    hostAdding: "ekleniyor…",
    hostSaveBtn: "kaydet",
    hostSaving: "kaydediliyor…",
    hostEditBtn: "düzenle",
    hostCancelEdit: "vazgeç",
    hostTokenKeepHint: "boş bırakırsan mevcut token korunur",
    hostRemoveBtn: "kaldır",
    hostRemoveConfirm: (name) =>
      `"${name}" host'unu kaldır? (o host'taki session'lar etkilenmez, sadece bu panelden bağlantısı kesilir)`,
    hostTestBtn: "şimdi test et",
    hostTesting: "test ediliyor…",
    hostNone: "kayıtlı uzak host yok",
    cliInstallLabel: "CLI kurulumu",
    cliInstallDesc:
      "hiçbiri zaten sistemde yoksa claudeops'un kendi bin dizinine kurar (~/.claude/claudeops/bin — claude/codex/copilot npm --prefix ile, agy resmi antigravity.google kurulum script'iyle --dir bayrağı vererek — hiçbiri gerçek global/sistem kurulumu DEĞİL, sadece bu kullanıcı).",
    cliInstallBtn: "kur",
    cliInstalling: "kuruluyor…",
    cliUpdateBtn: "güncelle",
    cliManagedByUs: "claudeops tarafından kuruldu",
    cliFoundElsewhere: "sistemde zaten var (dokunulmuyor)",
    cliManualOnly: "otomatik kurulum yok, elle:",
    cliInstallHostLabel: "makine",
    cliInstallHostUnreachable: "bu host'a şu an ulaşılamıyor",
    cliInstallHostOutdated: "bu host'un claudeops'u henüz bu özelliği desteklemiyor — orada 'git pull' + servis restart gerekiyor",
    hostConnected: "bağlı",
    hostUnreachable: "erişilemez",
    hostLocalLabel: "bu makine (local)",
    tunnelInfoLabel: "bu makinenin tüneli",
    tunnelNoneMsg: "aktif tünel yok (py/cops service install veya web --tunnel ile başlatın)",
    settingsDesc: "Bu ayarlar sunucu tarafında saklanır (~/.claude/claudeops/settings.json) — telefon dahil hangi cihaz/tarayıcıdan girerseniz girin aynı görünür. Her seçim anında kaydedilir.",
    settingsSingleUserWarning: "⚠ Bu tek-kullanıcılık bir araç: token'ını/tünel URL'ini kimseyle paylaşma — erişen herkes senin CLI session'larını (ve arkalarındaki provider hesabını) sürebilir, çoğu provider'ın kullanım şartları buna izin vermeyebilir.",
    settingsAuto: "(otomatik)",
    settingsAutoModel: (model) => `(otomatik: ${model})`,
    themeLabel: "tema",
    themeSystem: "sistem",
    themeLight: "açık",
    themeDark: "koyu",
    handoverEffortLabel: "handover varsayılan effort",
    handoverEffortHint: "handover (Faz 1/Faz 2/panelin tek-session handover butonu) ile yeniden açılan session'ların effort'u — respawn edilen session'ın BİR SONRAKİ handover'a kadarki ömrü boyunca kalıcı varsayılan olur",
    historyWarnLabel: "satır uyarı eşiği",
    historyWarnHint: "terminal scrollback bu satıra ulaşınca Terminal görünümündeki sayaç vurgulanır ve ana tablonun 'dikkat gerekenleri seç' butonu bu session'ı da seçer — tmux'un sabit 2000 satır limitine yaklaştığını gösterir (o limiti aşınca en eski satırlar silinir)",
    layoutGridLabel: "yerleşim yoğunluğu",
    layoutGridHint: "Yerleşim sekmesinin desktop başına açacağı pencere sayısı: 2 (yan yana iki yarı), 4 (2×2, varsayılan), 8 (4×2, yoğun)",
    layoutReserveLabel: "boş bırakılan yuva",
    layoutReserveHint: "Her desktop'ta SON bu kadar yuva boş kalır (2×2'de 1 = sağ alt köşe). 0 = kapalı (varsayılan).",
    spawnDesktopLabel: "yeni CLI masaüstü",
    spawnDesktopHint: "Yeni açılan CLI penceresi doğrudan bu masaüstünde açılır, baktığın masaüstü değişmez. O masaüstü yoksa 2'ye, o da yoksa 1'e düşer. Varsayılan 2.",
    spawnDesktopOff: "kapalı (baktığım masaüstü)",
    fleetSortLabel: "fleet sıralaması",
    fleetSortHint: "Running/Registered/Disabled/Retired tablolarındaki grupların birincil sıralama anahtarı — isme göre (varsayılan, ekranda gördüğün kısa isim) ya da klasör yoluna göre (projenin tam cwd'si — aynı klasördeki session'lar yan yana durur, ama isim klasör adıyla her zaman örtüşmeyebilir)",
    fleetSortByName: "isme göre",
    fleetSortByCwd: "klasör yoluna göre",
    snapshotLabel: "Fleet snapshot",
    snapshotDesc: "çalışan session'ları kaydet, sonra (ör. reboot sonrası) hepsini kayıt anındaki GERÇEK model/effort/izin-modu ile geri aç (açık mirror pencereleri de kaydedilir ve geri açılır)",
    snapshotNone: "henüz kaydedilmiş bir snapshot yok",
    snapshotInfo: (count, when, kind) =>
      `Son snapshot (${kind === "closing" ? "kapanış" : "elle"}): ${when}, ${count} session`,
    snapshotSaveBtn: "Snapshot kaydet",
    snapshotSaving: "Kaydediliyor…",
    snapshotResumeBtn: "Son snapshot'ı geri yükle",
    snapshotResuming: "Geri yükleniyor…",
    snapshotHiddenLabel: "Pencere açmadan (gizli) başlat",
    snapshotResultSummary: (started, alreadyRunning, failed) =>
      `${started} başlatıldı, ${alreadyRunning} zaten çalışıyordu, ${failed} başarısız`,
    snapshotMirrorsSuffix: (mirrors) => (mirrors > 0 ? `, ${mirrors} mirror penceresi` : ""),
    snapshotRemoteNote: (local, remote) =>
      `Şu an ${local} yerel oturum çalışıyor; snapshot yalnız yerel oturumları kaydeder. ${remote} uzak host oturumu kapsam dışı.`,
    snapshotMirrorResult: (opened, alreadyOpen, failed, skipped) =>
      `mirror pencereleri: ${opened} açıldı, ${alreadyOpen} zaten açıktı, ${failed} başarısız` +
      (skipped > 0 ? `, ${skipped} atlandı (gizli başlatma)` : ""),
    snapshotKindManual: "elle",
    snapshotKindClosing: "kapanış",
    snapshotHistoryLabel: "Geçmiş",
    snapshotHistoryEmpty: "geçmişte başka kayıt yok",
    snapshotHistoryRow: (count, when) => `${when} — ${count} session`,
    snapshotHistoryResumeBtn: "Geri yükle",
    defaultModelLabel: "yeni/resume için varsayılan model (CLI başına)",
    providerBinLabel: "CLI binary yolu override (opsiyonel)",
    providerBinDesc:
      "Bir CLI normal PATH'te bulunamıyorsa (ör. proje-yerel bir kurulum) buraya tam yolunu yazın — boş bırakılırsa normal PATH araması kullanılır. Bu makineye özeldir, paylaşımlı bir PATH konumuna dokunmaz.",
    providerBinPlaceholder: "/tam/yol/binary",
    byokSetPlaceholder: "•••• (ayarlı, değiştirmek için yaz)",
    byokEmptyPlaceholder: "henüz ayarlanmadı",
    byokClearBtn: "temizle",
    ucliLimitsLabel: "ucli effort limitleri (max-steps / max-context-kib / max-tool-calls / max-output-tokens)",
    ucliLimitsDesc:
      "ucli'nin medium/high effort preset'lerindeki sayıların üstüne binen override. Boş = preset'in kendi varsayılanı. Birim max-context-kib için KiB'dir, token DEĞİL. max-output-tokens her modele tek bir cevapta izin verilen çıktı uzunluğu — düşükse uzun görevler (ör. derin review) 'kesildi, devam et' turlarıyla adım bütçesini tüketip yarım kalabilir.",
    ucliLimitsMaxStepsLabel: "max-steps",
    ucliLimitsMaxContextKibLabel: "max-context-kib (KiB)",
    ucliLimitsMaxToolCallsLabel: "max-tool-calls",
    ucliLimitsMaxOutputTokensLabel: "max-output-tokens",
    ucliLimitsRequestTimeoutLabel: "request-timeout-secs",
    uzakgozSettingsTitle: "uzakgoz ayarları (uzak masaüstü daemon'u)",
    uzakgozDirLabel: "kaynak dizini",
    uzakgozBinLabel: "hazır ikili",
    uzakgozPortLabel: "port",
    uzakgozPlaceholderAuto: "otomatik",
    uzakgozSettingsHint: "Boş alan = varsayılan: dizin ~/work/projects/tmp/uzakgoz (yoksa claudeops içindeki eski kopya), ikili yok (dizinden derlenir; doluysa derleme atlanır), port 8877. Geçersiz değer sessizce atlanır. Yalnız bir SONRAKİ başlatmada geçerli olur.",
    ucliKeysTitle: "Model anahtarları",
    ucliKeysDesc: "Anahtar yalnız yazılır ve burada bir daha GÖSTERİLMEZ (settings.json, izin 600). Evren anahtarını yeni ucli oturumları zaten kullanır; Claude, Grok ve OpenRouter anahtarları oturum başlatmada kullanılmak üzere saklanır.",
    ucliSectionRun: "Çalıştır",
    ucliSectionStart: "Oturum başlatma",
    ucliSectionGlobal: "Global ayarlar",
    ucliSectionMetrics: "Metrikler",
    ucliSectionCompare: "Karşılaştırma",
    ucliTabNoCli: "ucli bu kurulumda etkin değil (cli_list içinde yok).",
    mixedCliBadgeHint: (c) => `Bu klasörde birden çok CLI çalışıyor; bu satırlardan bazıları ${c}`,
    ucliLimitsPlaceholderAuto: "boş = preset varsayılanı",
    ucliLimitsReasoningLabel: "akıl yürütme (--effort)",
    ucliLimitsReasoningHint:
      "ucli'ye --effort olarak geçen düzey (düşünme miktarı). Otomatik: oturumun effort'u (medium/high) aynı adla geçer. Kapalı: bayrak hiç geçmez (eski davranış). Model alanı kabul etmiyorsa (Evren yeteneklerinden okunur, ör. gemma-4-31b) hangi ayar seçilirse seçilsin geçmez. Yalnız YENİ açılan oturumlara uygulanır.",
    ucliLimitsReasoningAuto: "otomatik (oturumun effort'u)",
    ucliLimitsReasoningOff: "kapalı (bayrak yok)",
    ucliLimitsStreamLabel: "yanıt akışı (--stream)",
    ucliLimitsStreamHint:
      "Varsayılan AÇIK. Açıkken model yanıtı akışlı istenir: ucli'nin durum dosyasında ve satırdaki rozette 'düşünüyor' / 'yazıyor' aşamaları ve akan miktar görünür (akış donarsa rozet uyarır), metin terminale canlı basılır. Bedeli: (1) cevap terminalde iki kez görünür (canlı akış, sonra son çıktı); (2) akış yarıda kesilirse (ağ kesintisi) çağrı yeniden DENENMEZ ve görev hata verir, akışsız çağrıda kesinti yanıt gelmeden olursa yeniden denenir. Yalnız YENİ açılan oturumlara uygulanır.",
    ucliLimitsStreamOff: "kapalı",
    ucliLimitsStreamOn: "açık (varsayılan)",
    ucliLimitsShowReasoningLabel: "akıl yürütme dökümü (--show-reasoning)",
    ucliLimitsShowReasoningHint:
      "Varsayılan KAPALI. Açıkken modelin akıl yürütme parçaları oturum penceresine (stderr) basılır; uzun döküm çıkabilir. Yalnız yeni açılan oturumlara uygulanır; ucli ikilisi bayrağı tanımıyorsa eklenmez.",
    ucliLimitsShowReasoningOn: "açık",
    ucliLimitsShowReasoningOff: "kapalı (varsayılan)",
    ucliUsageWarnLabel: "ucli kullanım uyarısı (oturum başına kota eşdeğeri token)",
    ucliUsageWarnDesc:
      "Token rozeti bu eşiklere göre amber/kırmızıya döner. Sayı, Evren hesap kotasına yansıyan değerdir (önbellekli girdi %3 sayılır), ham toplam DEĞİL; süreç başından beri biriken oturum toplamıdır. Yalnız renk: hiçbir şey durdurulmaz. Boş = varsayılan, off ya da 0 = o kademe kapalı.",
    ucliUsageWarnAmberLabel: "amber eşiği",
    ucliUsageWarnRedLabel: "kırmızı eşiği",
    ucliUsageWarnPlaceholder: (def) => `boş = ${def}`,
    tunnelWatchLabel: "tünel sağlık bekçisi",
    tunnelWatchHint:
      "Genel tünel adresi art arda 3 dakika boyunca HTTP 530 verirse (tünel Cloudflare'den koptu ama servis 'active' görünüyor) cloudflared yeniden başlatılır: adres DEĞİŞİR ve ntfy bildirimi gider. Kapalıyken tünel kopunca elle yeniden başlatmak gerekir. Değişiklik en geç 1 dakikada, tüneli yeniden başlatmadan geçerli olur. Yalnız quick tunnel'da çalışır (named tunnel'da yok).",
    tunnelWatchOn: "açık (önerilen)",
    tunnelWatchOff: "kapalı",
    tunnelProtocolLabel: "tünel protokolü",
    tunnelProtocolHint:
      "cloudflared --protocol. UDP/QUIC'i engelleyen ağlarda (ör. eduroam) http2 seçin. Değiştirince YALNIZ tünel servisi yeniden başlar ve genel adres DEĞİŞİR (ntfy gider); panel ve oturumlar etkilenmez. 'değiştirme' = sistem ayarına dokunma.",
    tunnelProtocolKeep: "değiştirme",
    sessionAutoLabel: "grafik oturumunu otomatik öne al",
    sessionAutoHint:
      "Uzak Masaüstü sekmesi açılınca kendi hesabımızın grafik oturumu aktif değilse otomatik öne alınır (loginctl activate). Varsayılan KAPALI: başka bir kullanıcı ekrandaysa onu ekrandan alır. Ekran kilidi hiçbir zaman açılmaz.",
    sessionAutoOn: "açık",
    sessionAutoOff: "kapalı (varsayılan)",
    gfxTitle: "Grafik oturum",
    gfxYours: "Ekran bizim hesabımızda.",
    gfxOther: (user) => `Ekran şu an \u201c${user}\u201d hesabında.`,
    gfxNone: "Aktif grafik oturum görünmüyor.",
    gfxLocked: "Ekran kilitli.",
    gfxLock: "Ekranı kilitle",
    gfxUnlock: "Kilidi aç",
    gfxLockConfirm: "Bu bilgisayarın ekranı kilitlensin mi?",
    gfxUnlockConfirm: "Bu bilgisayarın kilidi PAROLA SORULMADAN açılacak (yalnız kendi oturumun). Emin misin?",
    gfxLockDone: "Ekran kilitlendi.",
    gfxUnlockDone: "Kilit açıldı.",
    gfxBring: "Oturumumu öne al",
    gfxBringing: "Öne alınıyor…",
    gfxConfirm: (user) => `\u201c${user}\u201d ekrandan alınacak. Devam edilsin mi?`,
    gfxConfirmYes: "Evet, öne al",
    gfxCancel: "Vazgeç",
    gfxFailed: (err) => `Öne alınamadı: ${err}`,
    gfxNoSession: "Bu hesabın grafik oturumu bulunamadı.",
    defaultEffortLabel: "yeni oturum için varsayılan effort (CLI başına)",
    routingGuidanceLabel: "işe göre model/effort yönergesi",
    routingGuidanceDesc:
      "Yeni açılan oturumlara 'düşük başla, işe göre alt ajan/model seç' yönergesi eklenir (claude: her açılışta sistem istemine; codex: ~/.codex/AGENTS.md, agy: ~/.gemini/GEMINI.md içinde işaretli blok). Açık oturumlar yeniden açılana kadar etkilenmez. Metni boş bırakırsan paketlenmiş varsayılan kullanılır. copilot için küresel dosya yolu henüz doğrulanamadı (hesap kotası dolu).",
    routingGuidancePlaceholder: "boş = paketlenmiş varsayılan metin (data/routing.md)",
    ucliEndpointLabel: "ucli uç noktası (OpenAI-uyumlu adres)",
    ucliEndpointPlaceholder: "boş = Evren (https://evren-llmapi.ssyz.org.tr/v1)",
    ucliEndpointHint: "Model listesi çekme ve YENİ ucli oturumlarının --endpoint'i buradan okunur; çalışan oturumlar değişmez. API key Ayarlar > model'deki BYOK alanında kalır. Geçersiz adres yok sayılır (Evren'e düşer).",
    ucliWebLabel: "ucli web araçları (arama / sayfa getirme)",
    ucliWebDesc:
      "Yalnız claudeops'tan YENİ açılan ucli oturumlarına uygulanır; çalışanlar eski ayarla sürer, panel yeniden başlatması gerekmez. Arama varsayılan AÇIK: adres boşsa claudeops'un yönettiği yerel SearXNG kullanılır (docker kapsayıcısı, yalnız bu makineden erişilir; ucli aramayı kendi içine alınca bu geçici köprü kalkacak). Sayfa getirme (fetch_url) varsayılan KAPALI; yalnız aşağıya yazılan alan adlarına açılır.",
    ucliWebSearchUrlLabel: "arama adresi (SearXNG)",
    ucliWebSearchUrlPlaceholder: "boş = otomatik yerel SearXNG",
    ucliWebSearchUrlHint:
      "SearXNG adresi, örn. http://127.0.0.1:8888/search. Dolu ise o kazanır ve docker'a dokunulmaz. Geçersiz bir adres aramayı KAPALI bırakır, başka yere yönlendirmez.",
    ucliWebDockerLabel: "otomatik yerel arama (docker)",
    ucliWebDockerHint:
      "Arama adresi boşken, ucli oturumu açılırken claudeops'un yönettiği SearXNG kapsayıcısı kurulur ya da başlatılır. Arama adresi doluysa bu seçenek kullanılmaz.",
    ucliWebDockerAuto: "açık (varsayılan)",
    ucliWebDockerOff: "kapalı",
    ucliWebFetchLabel: "sayfa getirme için izinli alan adları",
    ucliWebFetchPlaceholder: "boş = fetch_url kapalı, örn. en.wikipedia.org, docs.rs",
    ucliWebFetchHint:
      "Virgül ya da boşlukla ayrılmış TAM alan adları (joker yok). ucli yalnız bunlara giden HTTP(S) GET isteklerine izin verir.",
    ucliWebStateUrl: (url) => `Arama: ${url}`,
    ucliWebStateUrlInvalid: "Arama: adres geçersiz, KAPALI kalır (http:// ya da https:// ile başlamalı)",
    ucliWebStateAuto: "Arama: otomatik yerel SearXNG (docker)",
    ucliWebStateOff: "Arama: kapalı",
    ucliWebFetchOn: "Sayfa getirme: yazılan alan adlarına açık",
    ucliWebFetchOff: "Sayfa getirme: kapalı",
    ucliScriptLabel: "ucli betik katmanı (Lua)",
    ucliScriptDesc:
      "Model tek bir kısa Lua programı yazar; ucli bunu kendi süreci içinde çalıştırıp araçları o programdan çağırır, modele yalnız programın döndürdüğü küçük değer gider. Yalnız claudeops'tan YENİ açılan ucli oturumlarına uygulanır; çalışanlar eski ayarla sürer. Varsayılan KAPALI: token kazancı henüz kontrollü ölçümle gösterilmedi, kanıtlanmış değeri mekanik işte doğruluk (ör. harf sayma). Betik içindeki her araç çağrısı, yukarıdaki max-tool-calls bütçesine ayrı sayılır.",
    ucliScriptModeLabel: "betik modu (--allow-script)",
    ucliScriptModeHint:
      "Salt-okuma: betik yalnız salt-okuma araçlarını çağırabilir. Tam: betik, oturumun modele zaten verdiği HER şeyi çağırabilir (yazma yalnız oturum yazma izniyle açıldıysa; ayrıca fetch_url, web_search ve MCP araçları). Kapılar modelin kendi çağrılarıyla aynıdır, betik fazladan yetki kazanmaz. Kurulu ucli ikilisi bayrağı tanımıyorsa sessizce atlanır (tanılama günlüğüne yazılır).",
    ucliScriptOff: "kapalı (varsayılan)",
    ucliScriptRead: "salt-okuma (read)",
    ucliScriptFull: "tam (full)",
    ucliAgentsLabel: "ucli alt ajanları",
    ucliAgentsDesc:
      "ucli oturumlarının kendi içinden alt ajan açabilmesi. Yalnız claudeops'tan YENİ açılan oturumlara uygulanır; çalışanlar eski ayarla sürer. Her alt ajan için aşağıdaki USD tavanı geçerlidir.",
    ucliAgentsEnabledLabel: "alt ajanlar",
    ucliAgentsOn: "açık (varsayılan)",
    ucliAgentsOff: "kapalı",
    ucliSessionCostLabel: "oturum başına toplam tavan (USD)",
    ucliSessionCostPlaceholder: "boş = 8, 0 = tavan yok",
    ucliAgentsAskLabel: "alt ajan soruları panelde sahibe gelsin",
    ucliAgentsAskEditLabel: "alt ajanın her düzenlemesi sahibe sorulsun (mode edit)",
    ucliAgentsCostLabel: "alt ajan başına tavan (USD)",
    ucliAgentsCostPlaceholder: "boş = 2, 0 = tavan yok",
    tabHintToggle: "Açıklamayı göster/gizle",
    tabSettingsGeneral: "genel",
    tabSettingsModels: "model",
    tabSettingsFleet: "fleet",
    tabSettingsLayout: "layout",
    tabSettingsUsage: "kullanım",
    tabDiagStatus: "durum",
    tabDiagAsk: "sor",
    tabDiagLog: "log",
    hostPickLabel: "Makine",
    hostOutdated: "o makinedeki claudeops güncel olmayabilir",
    usageWarning:
      "⚠ Kontrol, o CLI'nin ÇALIŞAN bir session'ına gerçekten `/usage` yazıp ekranını anlık değiştirir (kimse izlemiyorsa öncelik verilir) — otomatik/sürekli çalışmaz, sadece bastığında.",
    usageCheckBtn: "Kullanımı kontrol et",
    usageRefreshBtn: "Şimdi tazele",
    usageAge: (s) => (s == null ? "yaş bilinmiyor" : s < 90 ? `${s} sn önce` : `${Math.round(s / 60)} dk önce`),
    usageNoState: "Henüz kayıtlı okuma yok; 'Şimdi tazele' ile oku.",
    usageChecking: "kontrol ediliyor…",
    usageNotSupported: "desteklenmiyor",
    usageNoSession: "çalışan session yok",
    usageAllBusy: "çalışan session'ların hepsi meşgul/parola bekliyor, şu an kontrol edilemedi",
    usageSendFailed: "komut gönderilemedi",
    usageParseFailed: "yanıt okunamadı",
    usageNoEndpoint: "kalan kota sunulmuyor (sağlayıcı bakiye uç noktası yok; hata değil)",
    usageNoAccount: "kalan kota gösterilmez (bu araçta hesap kotası okunamaz; hata değil, neden aşağıda)",
    usageAuthFailed: "anahtar reddedildi",
    usageNotInstalled: "bu makinede kurulu değil (ya da servis yolunda bulunamıyor)",
    usageAuthRequired: "bu makinede CLI girişi yapılmamış",
    usageReadFailed: "okunamadı",
    usageRequestFailed: "istek başarısız",
    usageCheckedVia: (name) => `${name} üzerinden`,
    contextBtn: "Bağlamı kontrol et",
    contextChecking: "kontrol ediliyor…",
    contextHint: "bu session'ın context-window doluluğunu görmek için /context enjekte eder (session meşgulse/parola bekliyorsa çalışmaz)",
    contextUnsupported: "bu CLI için desteklenmiyor",
    contextNoTmux: "bu session tmux üzerinde çalışmıyor",
    contextBusy: "session şu an meşgul, kontrol edilemedi",
    contextMasked: "session parola/gizli girdi bekliyor, kontrol edilemedi",
    contextMaskUnknown: "session parola bekliyor olabilir (durum anlaşılamadı), komut gönderilmedi",
    contextSendFailed: "komut gönderilemedi",
    contextParseFailed: "yanıt okunamadı",
    pagePrev: "önceki",
    pageSizeLabel: "satır/sayfa",
    pageNext: "sonraki",
    pageOf: (page, total) => `sayfa ${page}/${total}`,
    groupRunningBadge: "bu grupta çalışan var",
    collapseAllBtn: "hepsini kapat",
    expandAllBtn: "hepsini aç",
    searchPlaceholder: "isim, cwd veya label:etiket ara…",
    searchClear: "aramayı temizle",
    loadingFirst: "Yükleniyor… (ilk durum verisi bekleniyor)",
    noSearchMatches: "Aramayla eşleşen yok.",
    tabTeam: "Ekip",
    tabSteward: "Değnekçi",
    stewardDesc: "Değnekçi projeleri gezen zamanlayıcı: açık soruları buradan (ya da telefondaki /q bağlantısından) cevaplarsınız, cevap bir sonraki tick'te ilgili oturuma gider. Projeler ve fikir kutusu py/cops steward ile aynı veridir.",
    stewardOff: "Döngü kapalı (steward.enabled) — kayıtlar görülebilir, kendiliğinden tick atılmaz; \"tick\" düğmesi yine çalışır.",
    stewardMode: (mode) => (mode === "observe" ? "mod: observe (oturuma dokunan eylemler yalnız kaydedilir)" : `mod: ${mode}`),
    stewardLastTick: (ago) => `son tick ${ago}`,
    stewardNoTick: "henüz tick yok",
    stewardBrain: "beyin",
    stewardTickBtn: "tick",
    stewardCtlEnable: "Aç",
    stewardCtlDisable: "Kapat",
    stewardCtlBrainStart: "Beyni başlat",
    stewardCtlBrainStop: "Beyni durdur",
    stewardCtlTour: "Şimdi tur",
    stewardCtlShutdown: "Kontrollü kapat",
    stewardCtlShutdownConfirm: "Proje oturumları işi bitirince devir alıp durdurulur, sonra beyin kapanır. Başlatılsın mı?",
    stewardShutdownKeepHint: "Her oturum işi bitince devir alır. İşaretli oturumlar devirden sonra AÇIK kalır (yalnız durur); işaretsizler kapatılır.",
    stewardShutdownKeepLabel: "açık kalsın",
    stewardShutdownGo: "Kapatmayı başlat",
    stewardShutdownCancel: "Vazgeç",
    stewardIdTitle: "Kimlik yönetimi",
    stewardDigestDaily: "Özetler",
    stewardDigestTours: "Turlar",
    stewardDigestNone: "Kayıt yok.",
    stewardDigestTruncated: "(256 KiB üstü kısaltıldı)",
    stewardIdCreateHint: "Yeni kimlik KAPALI ve observe kipinde açılır (2-16 küçük harf).",
    stewardIdNewPlaceholder: "kimlik adı",
    stewardIdLabelPlaceholder: "etiket (isteğe bağlı)",
    stewardIdCreate: "Oluştur",
    stewardIdRole: "rol (generic: dinamik projeler, ana oturum Opus medium, üst kademe onayla)",
    stewardProjAddPlaceholder: "roster'daki proje adı",
    stewardProjAdd: "Proje ekle",
    stewardProjRemove: "Çıkar",
    stewardProjPause: "Duraklat",
    stewardProjRun: "Çalışsın",
    stewardProjResume: "Sürdür",
    stewardProjCloseOne: "İşi bitir ve kapat",
    stewardProjCloseOneConfirm: (n) => `${n}: yeni iş verilmez, elindeki iş bitince devir alınıp oturum kapatılır. Diğer projeler sürer. Devam?`,
    stewardProjRemoveConfirm: (name: string) => `'${name}' değnekçi kaydından çıkarılsın mı? (oturum, roster ve klasör kalır)`,
    stewardIdRemove: "Bu kimliği sil",
    stewardIdRemoveConfirm: "Kimlik silinsin mi? Dizini .removed/ altına taşınır; projesi ya da çalışan beyni varsa reddedilir.",
    stewardIdDefaultKeep: "'default' silinemez.",
    stewardIdTransfer: "Projeyi devret",
    stewardIdTransferHint: "Oturum çalışırken devredilmez; önce durdurun.",
    stewardIdProject: "proje",
    stewardIdTo: "hedef kimlik",
    stewardIdDone: "Tamam",
    stewardSvcTitle: "Servisler (varaka)",
    stewardSvcHint: "Makine geneli pasif servis kaydı. Token değeri girilmez, yalnız token DOSYASININ yolu.",
    stewardSvcNone: "Kayıtlı servis yok.",
    stewardSvcName: "ad",
    stewardSvcUrl: "adres (http://…)",
    stewardSvcTokenFile: "token dosyası yolu",
    stewardSvcAdd: "Servis ekle",
    stewardSvcRm: "Kaldır",
    stewardSvcRmConfirm: "Servis kaydı silinsin mi?",
    stewardSvcOpenJobs: "açık iş",
    stewardSvcNoToken: "token dosyası YOK",
    stewardJobsTitle: "İş kuyruğu",
    stewardDirTitle: "Gönderilen direktifler",
    stewardDirNone: "Henüz direktif yok.",
    stewardDirTodoOpen: "TODO'da açık",
    stewardDirTodoClosed: "TODO'da kapandı",
    stewardDirTodoMissing: "TODO'da yok",
    stewardDirTodoHint: "Hedef projenin TODO.md'sindeki 'direktif <id>' satırı",
    stewardJobsNone: "İş yok.",
    stewardJobsAll: "Hepsi",
    stewardJobsOpen: "Açık",
    stewardJobsPoll: "Şimdi yokla",
    stewardJobsAck: "İletildi say",
    stewardJobsAwaiting: "Onay varaka'da bir insan yöneticiden bekliyor; panelden onaylanmaz.",
    stewardJobsSubmit: "İş gönder",
    stewardJobsKind: "tür",
    stewardJobsFiles: "dosyalar (virgülle, proje klasörüne göre)",
    stewardJobsParams: "parametreler (JSON, isteğe bağlı)",
    stewardJobsNote: "not (isteğe bağlı)",
    stewardJobsSubmitted: "İş gönderildi",
    stewardJobsBadJson: "Parametreler geçerli JSON değil",
    stewardActTitle: "Proje eylemleri",
    stewardActHint: "Direktif oturuma yazılır; devir, durdurma ve yeniden başlatma çalışan oturumu etkiler.",
    stewardActDirective: "Direktif gönder",
    stewardActHandover: "Devir iste",
    stewardActRestart: "Yeniden başlat",
    stewardActStop: "Durdur",
    stewardActText: "direktif metni",
    stewardActConfirm: "Bu eylem çalışan oturumu etkiler. Devam edilsin mi?",
    stewardActDone: "Gönderildi",
    stewardLogTitle: "Olay günlüğü",
    stewardLogRefresh: "Yenile",
    stewardLogNone: "Kayıt yok.",
    stewardSdRunning: "Kontrollü kapatma sürüyor",
    stewardCtlUp: "Hepsini aç",
    stewardCtlUpHint: "Döngüyü açar, kapatılmış (# CLOSED) proje satırlarını geri açar, beyni başlatır.",
    stewardCtlDrainOn: "Yeni iş alma",
    stewardCtlDrainOff: "Yeni iş almayı aç",
    stewardDrainBanner: "Yeni iş alma kapalı: değnekçi oturum açmaz, beyin direktif veremez; çalışan işler, cevaplar ve devirler sürer.",
    stewardSdDone: "Kontrollü kapatma bitti",
    stewardSdLeftPaused: "paused kaldı (kısmi kapatma fazı geri yüklemez); açmak için: py/cops steward set <ad> --phase planned ya da projeler sekmesinden",
    stewardSdCancelled: "Kontrollü kapatma iptal edildi (değnekçi yeniden açıldı)",
    stewardSettingsTitle: "Ayarlar",
    stewardSetTick: "tick (sn)",
    stewardSetTour: "tur aralığı (dk)",
    stewardSetTourRetry: "tur yeniden deneme (dk)",
    stewardSetIdle: "boşta eşiği (dk)",
    stewardSetReview: "review eşiği (dk)",
    stewardSetMaxActive: "en çok aktif proje",
    stewardPendingTitle: "Bekleyen maddeler (sonraki tur)",
    stewardSubOps: "Operasyonlar",
    stewardSubJobs: "İş kuyruğu",
    stewardNoPending: "Bekleyen madde yok.",
    stewardColCadence: "cadence (dk)",
    stewardOnlyTask: "yalnız görev",
    stewardOnlyTaskTitle: "Yalnız periyodik görev: değnekçi TODO.md maddesini iş diye vermez (boşta dürtme, erken açma ve beyin direktifi yok)",
    stewardOpenTerminal: "Terminali aç",
    stewardSaved: "Kaydedildi",
    stewardStatQuestions: "açık soru",
    stewardStatIdeas: "yeni fikir",
    stewardStatPending: "bekleyen madde",
    stewardApiErrors: "API hatasında bekleyen oturum (otomatik 'devam' deneniyor)",
    stewardStatProjects: "proje",
    stewardQuestionsTitle: "Sorular",
    stewardNoQuestions: "Açık soru yok.",
    stewardClosedQuestionsBadge: (n: number) => `kapalı değnekçi: ${n} açık soru`,
    stewardClosedQuestionsHint: "Bu değnekçi kimliği KAPALI; soruları duruyor, cevapların oturuma iletilmesi için kimliğin açık olması gerekir.",
    stewardClosedQuestionsShort: "kapalı değnekçi, açık soru var",
    stewardAnswerPlaceholder: "cevap… (seçenekli soruda numara da olur)",
    stewardAnswerBtn: "Cevapla",
    stewardAnswered: "cevaplandı",
    stewardAskTitle: "Soru aç (kendine/beyne not gibi; telefona da gider)",
    stewardAskPlaceholder: "soru metni",
    stewardAskOptionsPlaceholder: "seçenekler, virgülle (isteğe bağlı): evet, hayır, sonra",
    stewardAskBtn: "Sor",
    stewardProjectsTitle: "Projeler",
    stewardNoProjects: "Değnekçi projesi yok — py/cops steward import roster'dakileri alır.",
    stewardColProject: "proje",
    stewardColPhase: "faz",
    stewardColPriority: "öncelik",
    stewardColNext: "sıradaki adım (kart)",
    stewardColVisit: "son uğrama",
    stewardNever: "hiç",
    stewardDetailBtn: "Detay",
    stewardIdeasTitle: "Fikir kutusu",
    stewardNoIdeas: "Yeni fikir yok.",
    stewardIdeaPlaceholder: "fikir…",
    stewardIdeaProjectAuto: "proje: otomatik",
    stewardIdeaProjectTitle: "Fikrin projesi; boşsa beyin atar. Aktarımda \"ilgili projeye\" bu projeye yazar.",
    stewardIdeaAddBtn: "Ekle",
    stewardIdeaLater: "sonra",
    stewardIdeaDrop: "vazgeç",
    stewardIdeaToTodo: "TODO'ya",
    stewardIdeaToTbd: "TBD'ye",
    stewardIdeaToTodoTitle: "Fikri projenin TODO.md dosyasına ekle; listeden kalkar, kaydı fikirde durur",
    stewardIdeaToTbdTitle: "Fikri projenin TOBEDECIDED.md dosyasına ekle; listeden kalkar, kaydı fikirde durur",
    stewardIdeaExported: "Eklendi.",
    stewardExportTarget: "Ekle:",
    stewardExportProject: "ilgili projeye",
    stewardExportAll: "tüm projelere",
    stewardRecentTitle: "Son eylemler",
    stewardDry: "kuru",
    stewardHostDown: "host kapalı: bu projeye eylem yapılmıyor",
    stewardHostBackoff: "host geri çekilmede: tekrar denemeden önce bekleniyor",
    stewardPick: "değnekçi",
    rvTitle: "Review panosu",
    hReviewBadge: "REVIEW",
    hStewardBadge: "DEĞNEKÇİ",
    hBrain: "beyin",
    hReviewGroup: "Review koşuları",
    hInstancesGroup: "Kayıt geçmişi",
    hChatTool: "araç",
    hChatSystem: "sistem",
    hReviewHint: "Review koşusu: sohbet olarak salt-okunur gösterilir; çalışıyorsa canlı güncellenir.",
    rvWatchBtn: "izle",
    rvWatchTitle: "Bu süreç koşan bir review'a ait: devralmadan salt-okunur izlenir (devral bu koşuyu öldürürdü)",
    rvTabChat: "sohbet",
    rvTabRaw: "ham akış",
    hOpenBtn: "Aç",
    rvDesc: "Proje x model matrisi: her hücre bir modelin projeyi son gözden geçirişi. Etkin kutusu projeyi havuza alır/çıkarır.",
    rvOff: "Bu reviewer kapalı: yeni review başlamaz.",
    rvProject: "Proje",
    rvEnabled: "Etkin",
    rvComplete: "30 gün tamam",
    rvNever: "hiç",
    rvPoolAdd: "Projeyi havuza ekle",
    rvSubBoard: "Review panosu",
    rvSubSettings: "Ayarlar",
    rvWhereTitle: "Uzak projelerde review yeri",
    rvWhereLocalPath: "yerel kopya yolu (mutlak, git)",
    rvWhereApply: "Uygula",
    rvLessons: "Dersler",
    rvLessonsDesc: "Reviewer'ın ucli ile bitiremediği çiftlerden çıkan dersler. Bekliyor: henüz gitmedi; iletildi: oturuma gitti, onay yok; onay yok: 24 saattir yanıt gelmedi; işlendi: oturum STEWARD-LESSON ile onayladı.",
    rvLessonsNone: "Ders yok.",
    rvLessonPending: "bekliyor",
    rvLessonSent: "iletildi",
    rvLessonStale: "onay yok",
    rvLessonFailed: "iletilemedi",
    rvLessonDone: "işlendi",
    rvLessonResend: "Yeniden ilet",
    rvLessonResent: "Sonraki turda yeniden iletilecek",
    rvWhereAsk: "sorulacak",
    rvWhereLocal: "yerel kopya",
    rvWhereRemote: "uzakta",
    rvWhereOff: "kapalı",
    rvAddBtn: "Ekle",
    rvOnly: "sadece bu",
    rvOnlyTip: "Yalnız bu projeyi açık bırak, havuzdaki diğerlerini kapat (silmez).",
    rvSummary: (on, total, running, targets) => `Havuz: ${on}/${total} proje açık · ${targets} hedef (yuva) · ${running} koşu sürüyor`,
    rvRemove: "Çıkar",
    rvRunTitle: "Elle çalıştır",
    rvRunning: "Koşan işler",
    rvNoRunning: "Koşan iş yok.",
    rvCancel: "İptal",
    rvCancelAll: "Hepsini iptal et",
    rvNoPool: "Havuz boş.",
    rvNoTargets: "Kullanılabilir model yok.",
    rvOpenFile: "Review dosyasını aç",
    rvChat: "Son koşunun sohbetini aç",
    rvFileClose: "Kapat",
    rvTruncated: "(kırpıldı)",
    rvFindings: "Bulgular",
    rvAllStates: "tüm durumlar",
    rvAllProjects: "tüm projeler",
    rvNoFindings: "Bulgu yok.",
    rvVerify: "Doğrulat",
    rvApprove: "Onayla",
    rvReject: "Reddet",
    rvExportTodo: "TODO'ya yaz",
    rvExportTbd: "TBD'ye yaz",
    rvRefutedHint: "Çürütülmüş bulgu onaylanamaz",
    rvDone: "Yapıldı.",
    rvExported: "Dışa aktarıldı",
    rvSkippedSensitive: "hassas olduğu için atlanan bulgu",
    rvVerifySent: "Doğrulama gönderildi",
    rvApproveAll: "Doğrulananların hepsini onayla",
    rvApproveAllDone: "Toplu onay",
    rvAutoVerify: "Otomatik doğrula",
    rvAutoApprove: "Otomatik onayla",
    rvAutoApproveOff: "kapalı (hepsini ben onaylarım)",
    rvAutoApproveP3: "yalnız küçük bulgular (P3)",
    rvAutoApproveP2: "önemli (P2) ve küçük (P3) bulgular",
    rvAutoApproveAll: "hepsi (P1 dahil, belirsizler de; gizli değer geçenler hariç)",
    rvAutoApproveHint: "Yalnız doğrulayıcının \"doğru\" dediği bulgular otomatik onaylanır. Kritik (P1), doğrulayıcının emin olamadığı ve parola/gizli değer geçen bulgular HİÇBİR ZAMAN otomatik onaylanmaz, sana kalır. Onay dosyaya yazmaz; aktarma ayrı adım. Bu, bir SEÇİMDİR: tek bir değer seçilir (P2 seçmek P3'ü de kapsar).",
    rvAutoHint: "Doğrulama projenin çalışan oturumuna gider (meşgulse bekler). Onay dosyaya yazmaz; P1, belirsiz ve parola/gizli geçen bulgular hep sende kalır.",
    rvAutoExport: "Onaylıları TODO.md'ye yaz",
    rvManualExport: "⚠ {n} bulgu gizli değer içerdiği için otomatik yazılmadı: elle export gerekiyor (üzerine gel)",
    rvAutoExportHint: "Açıkken onaylı bulgular yerel projenin TODO.md dosyasına, doğrulanamayan (karar gerektiren) bulgular TOBEDECIDED.md dosyasına kendiliğinden yazılır (tick başına bir proje); uzak projeler ve parola/gizli geçen bulgular atlanır.",
    rvEvrenTitle: "Evren/ucli:",
    rvEvrenHint: "Evren (ucli) inceleme bütçeleri. Bağlam ve okuma sayfası 0 = ucli modelin /models kaydından kendi türetir (önerilen). Betik açıkken model salt-okunur araçları tek turda birleştirir; ölçümde ~3 kat hızlı ve daha çok bulgu (2026-11-04), çağrı bütçesi otomatik x7 büyür. Yeni koşulara uygulanır.",
    rvEvrenScript: "Betik (salt-okunur)",
    rvEvrenToolCalls: "Araç çağrısı",
    rvEvrenContextKib: "Bağlam KiB (0=oto)",
    rvEvrenReadKib: "Okuma KiB (0=oto)",
    rvSlotsTitle: "Yuvalar ve modeller:",
    rvSlotsHint: "Mod başına eşzamanlı koşu (agy=2,evren=1; 0 = mod kapalı, boş/off = tek iş). Model listeleri virgüllü; boş = katalogdaki tümü. Enter ya da odaktan çıkınca kaydedilir.",
    rvSlots: "Yuvalar",
    rvEvrenAuto: "Evren yuvası otomatik",
    rvEvrenAutoHint: "Açıkken Evren eşzamanlı koşu sayısı hesap kotasından (/v1/quota: eşzamanlılık 8, günlük kalan) ve model başına adil paydan (glm/gemma 2) hesaplanır; 503 model_capacity_exhausted ve 429'da yarıya iner, 10 dk sessizlikte toparlanır. Kapalıyken yukarıdaki Yuvalar (evren=N) elle geçerlidir.",
    rvEvrenQuotaDaily: "Evren kalan günlük",
    rvCopilotQuota: "Copilot AI Credits kullanılan",
    rvCopilotBlockedUntil: "engel bitişi",
    rvEvrenQuotaSlots: "şu anki yuva",
    rvEvrenQuotaBackoff: "geri çekilme düzeyi",
    rvEvrenQuotaNone: "kota okunamadı (elle ayar geçerli)",
    rvAgyModels: "agy modelleri",
    rvEvrenModels: "Evren modelleri",
    rvClaudeAuth: "Claude kimliği",
    rvClaudeAuthApi: "API anahtarı",
    rvClaudeAuthSub: "Max aboneliği (kota bekçisine bağlı)",
    rvClaudeModels: "Claude modelleri (model@effort; boş + abonelik = katalogdaki Fable low/medium/high)",
    rvModelsAll: "(boş = tümü)",
    rvVerifierTitle: "Doğrulayıcı:",
    rvVerifierHint: "Bulguları kim doğrular. self = reviewer'ın kendi salt-okunur süreci (proje oturumu uyanmaz), session = projenin ana oturumu. Sağlayıcı yalnız self kipinde geçerli; Evren seçiliyse Evren review'ı koşarken doğrulama bekler. Model boş = sağlayıcı varsayılanı (claude Sonnet 5.5, diğerleri model listesinin ilki).",
    rvVerifyMode: "Kip",
    rvVerifyModeSelf: "self (kendi süreci)",
    rvVerifyModeSession: "session (proje oturumu)",
    rvVerifyProvider: "Sağlayıcı",
    rvVerifyModel: "Model",
    rvVerifyModelDefault: "(boş = varsayılan)",
    stewardRowStat: (projects, questions) => `${projects} proje · ${questions} açık soru`,
    stewardOn: "açık",
    stewardOffShort: "kapalı",
    orchDesc: "Birden fazla session'a aynı görevi verip yanıtları karşılaştırın. Opsiyonel bir kontrolcü göreve önce kendi brief'ini yazabilir; opsiyonel bir karar verici işçilerin yanıtlarını görüp son kararı verebilir — hiçbiri atanmazsa sonuç işçiler arasındaki çoğunluk oyuyla belirlenir. Bitince kontrolcüye sonuç mesajı gönderilir.",
    orchLineupTitle: "Kadro",
    orchAddSelectedBtn: "Seçilenleri ekle",
    orchAddSelectedHint: "Çalışanlar sekmesinde işaretlediğiniz session'ları (çalışan + local + konuşması olan) kadroya işçi olarak ekler",
    orchNoSelectionMsg: "Önce Çalışanlar sekmesinden en az bir session işaretleyin.",
    orchSkippedIneligible: (names) => `uygun olmadığı için atlandı: ${names}`,
    orchLineupEmpty: "Kadro boş — Çalışanlar sekmesinden session işaretleyip \"Seçilenleri ekle\"ye basın.",
    orchRemoveBtn: "kaldır",
    orchRoleLabel: (role) => {
      const m: Record<string, string> = { worker: "işçi", controller: "kontrolcü", decider: "karar verici" };
      return m[role] ?? role;
    },
    orchNeedsWorkerMsg: "en az bir \"işçi\" rolünde katılımcı gerekli",
    orchBriefLabel: "Brief (kontrolcü tarafından yazıldı, işçilere bu gönderildi)",
    orchHandoffLabel: "kontrolcüye gönderilen sonuç mesajı",
    orchTaskLabel: "Görev",
    orchTaskPlaceholder: "İşçilere ne sorulacak/ne yaptırılacak…",
    orchVerdictHintLabel: "verdict format ipucu (opsiyonel)",
    orchVerdictHintPlaceholder: "ör. sadece evet ya da hayır cevap ver",
    orchTimeoutLabel: "işçi zaman aşımı (sn)",
    orchRunBtn: "Takım olarak çalıştır",
    orchStarting: "başlatılıyor…",
    orchRunConfirm: (names, task) => `Şu session'lara mesaj gönderilecek: ${names.join(", ")}\n\nGörev: ${task}\n\nDevam edilsin mi?`,
    orchCancelRunBtn: "run'ı iptal et",
    orchCancelRunConfirm: "Run iptal edilsin mi? (zaten gönderilmiş mesajlar geri alınamaz, sadece bekleme durur)",
    orchBackBtn: "◀ geri",
    orchStatusLabel: (status) => {
      const m: Record<string, string> = {
        briefing: "brief yazılıyor", working: "çalışıyor", deciding: "karar veriliyor",
        done: "tamamlandı", needs_human: "karar gerekiyor", failed: "hata", cancelled: "iptal edildi",
      };
      return m[status] ?? status;
    },
    orchResultStatusLabel: (status) => {
      const m: Record<string, string> = { ok: "tamam", timeout: "zaman aşımı", cancelled: "iptal edildi", send_failed: "gönderilemedi", no_envelope: "format hatası", unreachable: "erişilemez", pending: "bekleniyor" };
      return m[status] ?? status;
    },
    orchOutcomeMethodLabel: (method) => {
      const m: Record<string, string> = { decider: "karar verici", unanimous: "oybirliği", majority: "çoğunluk", single_worker: "tek işçi", no_consensus: "uzlaşı yok", none: "sonuç yok" };
      return m[method] ?? method;
    },
    orchFinalLabel: "Sonuç",
    orchTallyLabel: "Oylar",
    orchAbstainedLabel: "Çekimser",
    orchHistoryTitle: "Geçmiş run'lar",
    orchHistoryEmpty: "Henüz hiç run çalıştırılmadı.",
    orchShowMoreBtn: "daha fazla göster",
    orchViewBtn: "görüntüle",
  },
  en: {
    title: "claudeops — fleet control",
    colName: "name",
    colStatus: "status",
    colKind: "kind",
    serverUnreachable: "server unreachable: ",
    authError: "401 — token missing/invalid (add ?token=... to the URL)",
    authErrorShort: "401 — token missing/invalid",
    unexpectedResponse: (code) => `unexpected response (http ${code}) — this tunnel/URL may no longer be valid, check the current link`,
    runningWord: "running",
    configWord: "config",
    configMsg: (code, detail) => code === "valid" ? "~/.claude.json is valid" : code === "not_found" ? "~/.claude.json not found" : code === "corrupt" ? `~/.claude.json CORRUPT (${detail}) — restore from ~/.claude/backups/` : `~/.claude.json unreadable: ${detail}`,
    dupWarn: "⚠ DUP: ",
    fallbackAlertMsg: (n, mins) => `⚠ in the last ${mins} minutes, opening a window failed ${n} times despite all retries (the CLIs are still running, just windowless) — gnome-terminal-server may genuinely be having trouble.`,
    fallbackAlertBtn: "go to Diagnostics tab",
    pidWord: "pid ",
    busyHint: "busy (working on a turn)",
    idleHint: "idle (waiting at the prompt)",
    stoppedWord: "stopped",
    cwdHint: "click: show/hide full path",
    requestFailed: "request failed: ",
    empty: "Empty.",
    emptyHint: "Empty. Start a new session and it will show up here; you may be looking at a different tab.",
    cancelBtn: "cancel",
    tabRunning: "Running",
    tabRegistered: "Registered",
    tabUcli: "ucli",
    tabDisabled: "Disabled",
    tabRetired: "Retired",
    tabHistory: "History",
    tabDesktop: "Remote Desktop",
    tabTools: "Tools",
    tabSnapshots: "Snapshots",
    tabReadlist: "Reading list",
    extLoading: "Loading extension…",
    extLoadFailed: "Extension tab failed to load",
    extIncompatible: "Extension version is incompatible with this panel",
    readlistTitle: "Reading list",
    readlistUnread: (u: number, n: number) => `${u} unread / ${n} items`,
    readlistHideRead: "Hide read",
    readlistShowRead: "Show read",
    readlistRefresh: "Refresh",
    readlistOpen: "Open in reader",
    readlistListen: "Listen",
    readlistRaw: "Raw file",
    readlistNote: "Note (forwarded to the project's session)",
    readlistMarkRead: "Mark read, send note",
    readlistRead: "Read",
    readlistEmpty: "Nothing to show.",
    readlistNoProject: "(no project)",
    readlistReaderOff: "Reader is off (settings.reader.dir): the raw file opens instead.",
    readlistTabDocs: "Reading documents",
    readlistTabFable: "Review reports",
    readlistNoteFable: "Note (saved only, not sent to the project)",
    readlistMarkReadFable: "Read, save note",
    readlistFiltered: (m: number, n: number) => `search: ${m} / ${n} matched`,
    tabDiag: "Diagnostics",
    tabMetrics: "Metrics",
    tabSettings: "Settings",
    desktopDesc: "Watch the machine's screen live (2 fps). Remember to stop it — it captures the screen continuously while running.",
    desktopStartBtn: "Start",
    desktopStopBtn: "Stop",
    audioOnBtn: "Sound on",
    audioOffBtn: "Sound off",
    audioHint: "The computer's output audio (headset/speakers) streams live; 1-3 s delay. Turning it off stops the stream.",
    audioError: "Could not open the audio stream (missing tool, no output, or too many listeners).",
    desktopStarting: "starting… (first run may take a few seconds to compile)",
    desktopStopping: "stopping…",
    desktopConnecting: "connecting…",
    desktopWaitingFrame: "waiting for first frame…",
    desktopControlOnBtn: "Take Control",
    desktopControlOffBtn: "Release Control",
    desktopControlHint: "Control is on: clicks/scroll/typing go to the machine in real time — this is the SAME mouse/keyboard as the physical one, it can collide if someone's using it in person. Keyboard shortcuts (Ctrl/Alt/⌘ combos) aren't supported yet.",
    desktopCursorToggle: "Show cursor",
    selWord: "selected",
    selectNeedsHo: "select needs-ho",
    selectAttention: "select needs attention",
    selectWindowless: "select windowless",
    mirrorAllBtn: "open remote windows",
    mirrorAllHint:
      "Opens local desktop (mirror) windows for the running sessions on remote hosts. Only the selected ones if any are selected, otherwise every one without an open window. Opened in groups of 4; already-open windows are not opened again.",
    mirrorAllNone: "Nothing to open (every remote session already has a window, or no remote tmux session is running).",
    mirrorAllConfirm: (names) => `Open desktop windows for ${names.length} remote sessions?\n\n${names.join(", ")}`,
    closeRemoteBtn: (host) => `${host}: close all CLIs`,
    closeRemoteHint:
      "Closes EVERY running session on this host with handover + close (each takes a handover first and is not closed if the handover fails). shell_*, cops* and rvw_* sessions are excluded.",
    closeRemoteConfirm: (host, names, skipped) =>
      `Close ${names.length} sessions on ${host} with handover + close?\n\n${names.join(", ")}` +
      (skipped.length ? `\n\nExcluded (shell_*, cops*, rvw_*): ${skipped.join(", ")}` : ""),
    closeRemoteNone: "No remote session to close (all are of an excluded kind, or none is running).",
    windowlessSelectHint:
      "Selects local sessions with no screen window (running in the background in tmux). Stops nothing: close the finished ones with 'stop' yourself. Remote hosts are not included.",
    windowlessUnknown: "The windowless list is unknown right now (tmux did not answer); nothing was selected.",
    windowlessNone: "No local session is running windowless.",
    attentionHint: "selects sessions that are idle (not busy) AND have reached the line warn threshold (Settings) — both required",
    hoCol: "ho?",
    hoHint: "needs handover? (dirty repo / untracked / commits since baseline / no RFH — any one signal)",
    hoUnknown: "?",
    stopBtn: "handover + close",
    forceStopBtn: "close",
    legendForceStop: "closes WITHOUT handover (force): a registered project session is not handed over, its context is lost; asks to confirm",
    stopWaiting: (n, total) => `waiting for handover: ${n}/${total} sessions`,
    stopStatusLost: "status unavailable (the service may have restarted); the session may NOT have been closed, check it or use \"close\"",
    stopStatusTimeout: "handover status not received in time; check the session",
    stopFailHint: "If the handover failed or got stuck, use the \"close\" button (no handover).",
    disableBtn: "disable",
    retireBtn: "retire",
    resetBtn: "stop + restart fresh",
    bulkStartBtn: "start",
    handoverBtn: "handover",
    compactBtn: "compact",
    legendStop: "takes a handover first, then closes (registered project session); closes directly when the steward is off or the session is unregistered. Kills only the process/window — stays REGISTERED, resume it from the \"Registered\" tab; an instance (↳) goes to the \"History\" tab",
    legendDisable: "stop + automation (guard) will NOT reopen it — moves to the \"Disabled\" tab, reversible there; on an instance (↳) it just stops it",
    legendRetire: "stop + archive — moves to the \"Retired\" tab, comes back via \"reactivate\"; on an instance (↳) it just stops it",
    legendReset: "stops it, then restarts it fresh (--new) with the roster/default settings (a one-off manually-picked model/effort is NOT preserved) — drops the old conversation/context, keeps the registration active",
    legendRestart: "stops it if running, then starts a fresh record under a NEW name from the same blueprint — the old record stops but its conversation isn't lost (stays in Registered/History); the most commonly needed, default action",
    legendNewchatBulk: "opens a separate, additional new chat from the same blueprint WITHOUT stopping the existing record — both keep running at once",
    legendBulkStart: "starts each selected registered (stopped) session one by one with default parameters (roster/default model, permission=auto, highest effort, resume — not fresh)",
    legendHandover: "sends a wrap-up prompt and reopens with the SAME history (close+continue) — for commit/push + notes",
    legendCompact: "compacts the conversation (summarizes context) and reopens with the SAME history — claude CLI only, can take a few minutes",
    bulkConfirm: (label, expl, names) => `${label} — ${expl}\n\nselected (${names.length}): ${names.join(', ')}\n\nProceed?`,
    bulkSkippedUnreg: "skipped (unregistered): ",
    bulkSkippedInside: (names) => `skipped, started by hand inside a shell (do it from the terminal): ${names}`,
    bulkSkippedInsideStop: (names, closeBtn) => `cannot hand over, started by hand inside a shell, will be SKIPPED: ${names}. The "${closeBtn}" button stops only claude (the shell stays).`,
    bulkDone: (ok, fail) => `done — ${ok} ok` + (fail ? `, ${fail} failed` : ''),
    optionsBtn: "options ▾",
    startBtn: "start ▾",
    terminalBtn: "terminal",
    remoteTerminalHint: "remote host terminal not supported yet — this build only works for local sessions",
    termPlaceholder: "type a command — Enter/Send submits, Shift+Enter adds a newline…",
    termMaskedPlaceholder: "hidden input (password?)…",
    termMaskedHint: "🔒 this pane is currently waiting for hidden input (e.g. a password) — what you type here is masked",
    termSend: "send",
    termSendFailed: "Not sent, your text was put back in the box",
    termLiveLabel: "live typing",
    termLiveHint: "when on, click the black terminal area and type straight into it — every key (arrows, ctrl-c, Enter included) goes to the CLI immediately, no need for the box below. When off, the terminal is a read-only mirror. The choice is remembered in this browser.",
    termLiveOn: "⌨ live typing on — click the terminal and type; keys go straight to the CLI (what you type shows up on the next ~200ms screen refresh)",
    termCtrlLabel: "ctrl",
    termCtrlHint: "while checked, every letter key you press in live typing is sent as Ctrl+letter (e.g. x → Ctrl-X) — for touch keyboards with no physical Ctrl key. It works like a check/uncheck toggle: it stays checked until YOU uncheck it (it does not auto-release after one key). To send several Ctrl+letters in a row (e.g. Ctrl-X then Ctrl-S), leave it checked for both; to follow with a plain letter instead (e.g. Ctrl-X then a bare v), uncheck it first.",
    termCtrlNeedsLive: "Ctrl+letter did not reach the terminal: turn on live typing or use the ctrl-c / ctrl-d buttons below.",
    termCtrlOn: "⎈ ctrl armed — letters you press go out as Ctrl+letter until you uncheck it",
    termGone: (err) => `✗ ${err}`,
    termScrolledHint: "⏸ scrolled up — live updates paused, resumes when you scroll back to bottom",
    termHistoryBtn: "⇡ history",
    termHistoryBtnHint: "Loads earlier output (scrollback); live updates pause meanwhile. Scrolling up does the same.",
    termHistoryLoading: "⏳ loading history…",
    termLiveBtn: "⇣ live",
    termLiveBtnHint: "Close the history and go back to the live view",
    termHistorySize: (size, limit) => `${size}/${limit} lines`,
    termHistorySizeHint: "this pane's tmux scrollback — once it hits the limit, tmux drops the oldest lines; getting close is usually a good sign it's time for a handover",
    termCopyBtn: "copy",
    termCopied: "✓ copied",
    termCopyHint: "copy visible output to clipboard (touch-selection is unreliable on mobile)",
    termModeLabel: "mode",
    termModeHint: "permission mode — the selected value is the real one, READ from the pane's status bar; changing it drives the CLI's own Shift+Tab cycle (can take a few seconds). A mode that isn't in this session's cycle leaves it untouched (full loop, back to where it started); bypassPermissions/dontAsk are only settable at session start",
    termModePick: "pick mode…",
    termModeApplying: "applying…",
    termModelLabel: "model",
    termModelHint: "sends the /model command — if the CLI doesn't accept the argument, finish the pick in the picker that opens in the terminal. The value shown is the model the session was STARTED with (claude gives no way to read a live /model change back; it only updates when you switch it from here).",
    termModelPick: "pick model…",
    termEffortLabel: "effort",
    termEffortHint: "the effort the session was started with (read from its command line) — not live-changeable, restart the session with a different one to change it",
    termOpen: "open",
    tabTermView: "terminal",
    tabChatView: "chat",
    chatModeLast: "last message",
    chatModeFull: "full session",
    chatYou: "You",
    chatAssistant: "Assistant",
    chatEmpty: "(empty)",
    chatCompacted: "Context compacted",
    chatSummary: "Compaction summary (toggle)",
    chatUnsupported: "chat view isn't available for this CLI yet — use the terminal tab",
    chatLoadError: "failed to load: ",
    tabFilesView: "files",
    tabInfoView: "info",
    viewBtn: "view",
    readOnlySessionHint: "This session isn't running — showing its last chat and files read-only, no terminal.",
    filesEmpty: "(empty folder)",
    filesLoadError: "failed to load: ",
    filesUp: "⬆ up",
    filesDownload: "download",
    filesView: "view",
    filesReaderRead: "Read in reader",
    filesReaderListen: "Listen",
    filesRootLabel: "root:",
    filesOpenVscode: "Open in VS Code",
    filesOpenVscodeHint: "Opens a new VS Code window — only useful physically at the machine (or viewing it via Uzak Masaüstü), can't be shown in this panel.",
    filesUpload: "⬆ upload",
    filesUploadHint: "or drag files here",
    filesUploadError: "upload failed: ",
    filesUploadConfirmOverwrite: "'{name}' already exists, overwrite?",
    filesNewFolder: "+ 📁 new folder",
    filesNewFolderPrompt: "new folder name:",
    filesDelete: "🗑",
    filesDeleteConfirm: "Delete '{name}'? This can't be undone.",
    filesDeleteConfirmFolder: "Delete the folder '{name}' AND EVERYTHING IN IT? This can't be undone.",
    filesRename: "✏️",
    filesRenamePrompt: "new name:",
    filesEdit: "📝",
    filesSave: "save",
    filesSaveError: "failed to save: ",
    filesActionError: "action failed: ",
    nothingRunning: "Nothing running — start from the \"Registered\" tab.",
    nothingRunningAction: "Go to Registered tab",
    unregBadge: "unregistered",
    unregHint: "not in roster.tsv (found via proc-scan) — a window claudeops didn't open; click \"adopt\" to attach remote-control and register it permanently",
    adoptBtn: "adopt (attach remote)",
    adoptWarn: (name) => `⚠ ${name} is a window claudeops didn't open (started by hand/elsewhere). "adopt" will CLOSE this window and open a SEPARATE, NEW window under the name you choose, with --remote-control (same history, --resume) — not this exact window, a new one.`,
    adoptNameLabel: "new name (remote-control name)",
    adopting: "adopting… (~10-20s)",
    adopted: "adopted, new name: ",
    noneRegistered: "No stopped registered projects — everything is running, or the list is empty.",
    registerTitle: "+ Register new project",
    registerDesc: "(adds the folder to the roster, does not start it — start it from the list above)",
    registerNameLabel: "name (lowercase, digits, _)",
    registerCwdLabel: "folder (full path)",
    registerSave: "save",
    registerSuccess: (name) => `✓ "${name}" registered — click "Start" on it in the Registered list`,
    registerSaving: "saving…",
    editBtn: "✎ edit",
    editTitle: "edit name/folder/model",
    editSave: "save",
    editCancel: "cancel",
    reactivateBtn: "reactivate + start",
    historyDesc:
      "Stopped instances: dated sessions opened from a blueprint via 'new chat' and later stopped. " +
      "'Resume' reopens one under the same name, continuing its conversation; 'Forget' only removes it from this list and never touches the conversation files.",
    historyCount: (count) => `${count} stopped instance${count === 1 ? "" : "s"}`,
    historyResumeBtn: "resume",
    historyForgetBtn: "forget",
    historyForgetConfirm: (name) => `Remove ${name} from history? Conversation files are not touched.`,
    historyNoBlueprint: "(no blueprint)",
    historyHostError: (host, msg) => `${host}: couldn't load history (${msg})`,
    instanceBadgeHint: (bp) => `instance: opened from blueprint "${bp}"`,
    modeResume: "resume",
    modeReset: "reset and start",
    modeNewchat: "start new chat",
    modeRestart: "stop + start under new name",
    modeChoiceNewchatOnly: "Start a separate new chat (does not touch the existing one)",
    modeChoiceResume: "Resume (from where it left off)",
    modeChoiceReset: "RESET this name (--new, previous history no longer shown — rarely what you want)",
    modeChoiceNewchat: "Start a separate new chat (new name, does not touch the existing one)",
    modeChoiceRestart: "Stop + start fresh under a NEW name (old record stops but its conversation isn't lost)",
    runningNote: (name) => `⚠ ${name} is currently RUNNING — "Stop + start under new name" stops it and opens a fresh record under a NEW name (the old record stops but its conversation isn't lost); "Start new chat" opens a SEPARATE extra chat without touching ${name}; "Reset" stops it and restarts fresh under the SAME name (its conversation won't be shown again — rarely what you want).`,
    pmLabel: "permission-mode",
    effortLabel: "effort",
    modelLabel: "model",
    cliLabel: "CLI",
    autoNameHint: (name, date) => `name auto-generated: ${name}${date} (adds _1, _2… on conflict)`,
    starting: "starting…",
    newChatStarted: "new chat started: ",
    restartRolledBack: (name) => `${name}: new chat could not start; the old session was started again with its recorded settings`,
    restartRollbackFailed: (name) => `${name}: new chat could not start and the old session could not be restarted (no session left; press Start manually)`,
    layoutDesc: "X11 desktop — does not work on Wayland/locked screen",
    layoutMissingPrefix: "⚠ missing: ",
    layoutMissingSuffix: " — install with: sudo apt install -y ",
    layoutPinLabel: "pin (fixed to ws0, comma-separated)",
    layoutGroupsLabel: "groups ( | -separated, each group comma-separated)",
    layoutClaudeOnly: "claude windows only",
    layoutDryRun: "show plan only (no changes)",
    layoutApply: "apply layout",
    layoutApplying: "applying…",
    windowsWord: "windows",
    skippedWord: "skipped",
    diagDesc: "Any/all of the fleet's \"start\"s can silently fail — from two independent causes (either the web server's or gnome-terminal-server's own long uptime). Status of both below, plus a one-click test/fix.",
    diagWebUptime: "web server (this panel)",
    diagGtUptime: "gnome-terminal-server",
    diagUptimeUnknown: "unknown",
    diagGtNotFound: "not running (may just be that no window has opened yet — not a problem)",
    diagTestBtn: "spawn health test",
    diagTesting: "testing… (~2s, a brief window will open and close itself)",
    diagTestOk: "✓ gnome-terminal is healthy — the test window opened and was verified",
    diagTestFailWindow: "✗ window did not open / could not be verified",
    diagTestFailStderr: (e) => `✗ gnome-terminal reported an error:\n${e}`,
    diagRestartBtn: "restart gnome-terminal-server",
    diagRestartConfirm: (n) => `ALL open gnome-terminal windows will close (including the fleet's ${n} running window(s), plus any unrelated terminal windows you may have open) — tmux sessions/claude processes are NOT affected, only the visible windows disappear. It respawns automatically on the next window-open request. Proceed?`,
    diagRestarting: "restarting…",
    diagRestartDone: (r) => `✓ stopped (${r}) — will respawn automatically on the next spawn`,
    diagRefreshHint: "uptimes auto-refresh every 4s",
    regSubList: "Registered",
    snapSubNow: "Current",
    snapSubHistory: "History",
    orchSubRun: "Run",
    regSubNew: "New registration",
    diagOrphans: (list) => `⚠ processes without a terminal (no pty, no tmux): ${list} — "spin" = >=50% CPU for 10 min; stop from the Running tab`,
    diagCpuHog: (items) => `⚠ high CPU (single process averaging over 300%, panel may slow down; never killed): ${items}`,
    diagOrphanWatch: (items) => `⚠ orphaned resources (not known to cops, older than 1h; never auto-killed): ${items}`,
    diagWindowless: (names) => `⚠ running windowless (gnome-terminal fallback, tmux-only): ${names} — won't show a window, only reachable via the "terminal" button`,
    windowlessBadge: "windowless",
    insideBadge: (session) => `inside ${session}`,
    insideHint: (session) => `Started by hand inside ${session}: terminal and input go to that pane, Stop closes only this process (the shell stays). Handover, compact, rc, adopt and restart do not work on this row.`,
    noTerminalBadge: "no terminal",
    noTerminalHint: "No terminal (pty deleted, no tmux): the process is orphaned. Stop closes it (force-kills after 10 s if it hangs).",
    idleSpinBadge: "spinning?",
    idleSpinHint: "No terminal and high CPU: may be stuck in a loop. Stop force-kills it.",
    waitingBadge: "needs answer",
    waitingHint: (what, minutes) =>
      `The session is waiting on a dialog (${what})${minutes != null ? ` for ${minutes} min` : ""}. The steward will not close or restart it meanwhile; open the terminal and answer.`,
    windowlessHint: "no gnome-terminal window (tmux-only fallback) — the CLI is running, it just has no visible window. \"open window\" attaches one without restarting the CLI.",
    usageBadge: (tokens, requests, floor, quota) =>
      `${floor ? "≥" : ""}${tokens} tokens · ${requests} req${quota ? ` · quota ≈${quota}` : ""}`,
    usageHint: (u) => {
      const n = (x: number) => x.toLocaleString("en-US");
      const cachedPct = u.prompt_tokens > 0 ? ` (${Math.round((100 * u.cached_tokens) / u.prompt_tokens)}%)` : "";
      const floor = u.unmetered > 0 || u.reported < u.requests;
      return [
        "Since this ucli process started (all tasks, failed ones included):",
        `requests: ${n(u.requests)}${u.reported < u.requests ? ` (the endpoint reported usage for only ${n(u.reported)})` : ""}`,
        `input: ${n(u.prompt_tokens)} tokens, ${n(u.cached_tokens)} of them cached${cachedPct}`,
        `output: ${n(u.completion_tokens)} tokens (${n(u.reasoning_tokens)} of them reasoning)`,
        ...(u.quota_tokens != null
          ? [`quota equivalent: ≈${n(u.quota_tokens)} tokens (Evren counts cached input at 3%; this is what hits the account quota, not the raw total)`]
          : []),
        ...((u.warn ?? 0) > 0
          ? [`⚠ ${(u.warn ?? 0) >= 2 ? "red" : "amber"} warning threshold exceeded (Settings > ucli usage warning; colour only, nothing is stopped)`]
          : []),
        ...(u.unmetered > 0
          ? [`unanswered attempts: ${n(u.unmetered)} (timeout or server error; the server counts them but their tokens are unknown)`]
          : []),
        ...(floor ? ["≥: the real burn may be higher than shown, never lower"] : []),
      ].join("\n");
    },
    pmAllowCreateHint:
      "allow-create: only creates NEW files; it cannot modify, delete or move an existing one. 'Write a skeleton first, fill it in later' does not work: the second write is refused, have the report written in one go.",
    failedTurnsBadge: (n) => `${n} failed ${n === 1 ? "turn" : "turns"}`,
    failedTurnsHint: (n, err) => `${n} ${n === 1 ? "turn" : "turns"} died with an error after reaching the model (ucli .ucli/chat/failed/ records)${err ? `. Last error: ${err}` : ""}`,
    phaseBadge: (p) => {
      const e = p.elapsed ?? null;
      const d = e != null ? ` ${phaseDurEn(e)}` : "";
      const quiet = p.idle != null && p.idle >= 20 ? ` · quiet ${phaseDurEn(p.idle)}` : "";
      const kib = p.streamed_bytes != null ? ` · ${Math.max(1, Math.round(p.streamed_bytes / 1024))} KiB` : "";
      const tries = p.max_attempts ? ` ${p.attempt ?? 1}/${p.max_attempts}` : "";
      const again = (p.attempt ?? 1) > 1 && p.max_attempts ? ` (${p.attempt}/${p.max_attempts})` : "";
      const left = phaseDurEn(Math.max(0, (p.wait_secs ?? 0) - (e ?? 0)));
      switch (p.name) {
        case "waiting_response":
          return `⏳ waiting for response${d}${again}`;
        case "thinking":
          return `💭 thinking${d}${kib}${quiet}${again}`;
        case "writing":
          return `✍ writing${d}${kib}${quiet}${again}`;
        case "retry_backoff":
          return `↻ retry${tries} in ${left}`;
        case "rate_limited":
          return `⏸ rate limited${tries}, waiting ${left}`;
        default:
          return `${p.name}${d}`;
      }
    },
    phaseHint: (p) => {
      const what: Record<string, string> = {
        waiting_response: "waiting for response: the request was sent, no answer yet",
        thinking: "thinking: the model is streaming reasoning chunks",
        writing: "writing: the model is streaming its answer text",
        retry_backoff: "waiting to retry: the last attempt failed",
        rate_limited: "rate limited (429): ucli will wait and retry",
      };
      return [
        "Current model call (ucli status file):",
        what[p.name] ?? `unknown phase: ${p.name}`,
        ...(p.elapsed != null ? [`this phase has lasted ${phaseDurEn(p.elapsed)}`] : []),
        ...(p.max_attempts ? [`attempt: ${p.attempt ?? 1}/${p.max_attempts}`] : []),
        ...(p.detail ? [`last error: ${p.detail}`] : []),
        ...(p.streamed_bytes != null ? [`streamed so far: ${Math.round(p.streamed_bytes / 1024)} KiB (raw SSE bytes, not tokens)`] : []),
        ...(p.streamed_bytes != null && p.idle != null ? [`last bytes arrived ${phaseDurEn(p.idle)} ago`] : []),
        ...(p.name === "waiting_response"
          ? ["A session running without --stream gets its answer in one piece: the thinking/writing split is not visible, only the wait."]
          : []),
        ...((p.warn ?? 0) > 0
          ? [
              p.name === "waiting_response"
                ? `⚠ ${(p.warn ?? 0) >= 2 ? "red" : "amber"}: no response for a long time (ucli's request timeout defaults to 600 s); the call may be stuck`
                : p.name === "thinking" || p.name === "writing"
                  ? `⚠ ${(p.warn ?? 0) >= 2 ? "red" : "amber"}: the stream stopped, no new bytes for a long time; the connection may be frozen`
                  : "⚠ amber: ucli is retrying the call",
              "Information only: nothing is stopped.",
            ]
          : []),
      ].join("\n");
    },
    cacheDur: (min) => (min <= 60 ? `${min}m` : min < 2880 ? `${Math.round(min / 60)}h` : `${Math.round(min / 1440)}d`),
    cacheBadge: (state, dur) => (state === "cold" ? `❄ ${dur}` : state === "expiring" ? "♨ <5m" : `♨ ${dur}`),
    modelUsageLabel: (min, calls, read, fresh) => `Fable last ${min} min: ${calls} calls · read ${read} · write ${fresh}`,
    modelUsageHint: (min) =>
      `Token use per model over the last ${min} minutes (read = cache read, write = input + cache write). Fable is the priciest model; below: other families and the top Fable sessions/sub-agents.`,
    usageTotalHint: (main, subs, nSubs) =>
      `Total tokens this session has spent so far (main session + sub-agents; a reply is counted once).\nMain session: ${main}\nSub-agents (${nSubs}): ${subs}`,
    ctxBadgeHint: (tokens, warn) =>
      `Context size: ${tokens.toLocaleString("en-US")} tokens (re-read in full on every turn).` +
      (warn ? ` The steward hands over at ${warn.toLocaleString("en-US")} tokens.` : " The steward token threshold is off."),
    cacheHint: (state, age, left) =>
      [
        `Prompt cache (1 hour): the last real model request was ${age} ago.`,
        state === "cold"
          ? "COLD: the first message sent to this session rewrites the whole context (far pricier than a read)."
          : `Warm: goes cold in about ${left}; once cold, the next message rewrites the whole context.`,
        "Monitoring only: it changes nothing.",
      ].join("\n"),
    openWindowBtn: "open window",
    openingWindow: "opening window…",
    mirrorBtn: "open on desktop",
    mirrorBtnHint: (host) =>
      `Opens a live, read-only terminal window on this machine's desktop ("cops watch"); the session keeps running on host "${host}". Brings it to the front if it is already open.`,
    mirrorStateOpen: "OPEN on the desktop: clicking brings the existing window to the front",
    mirrorStateClosed: "NOT open on the desktop: clicking opens a new window",
    openingMirror: "opening…",
    mirrorOpened: (label) => `opened on the desktop: ${label}`,
    mirrorAlreadyOpen: (label, focused) =>
      focused ? `${label}: already open, brought to the front` : `${label}: already open (could not raise it, check your desktops)`,
    diagAskCliLabel: "CLI",
    diagAskQuestionLabel: "extra question (optional)",
    diagAskQuestionPlaceholder: "leave empty for a general diagnosis",
    diagAskBtn: "ask with this CLI",
    diagAsking: "opening… (~10-20s)",
    diagAskStarted: (name) => `✓ opened: ${name} — the live answer will appear in the terminal`,
    ioFieldMeta: {
      model: { label: "model", placeholder: "deepseek-v4-flash" },
      endpoint: { label: "endpoint (optional)", placeholder: "empty = local Ollama" },
      api_key: { label: "API key (optional, never stored)" },
      api_key_env: { label: "API key env name (optional)", placeholder: "UCLI_API_KEY" },
    },
    diagUcliHint: "Ask the ucli (unified-cli) rust agent directly — no fleet session, no tmux/Terminal, the answer appears right here. TOBEDECIDED#44(b).",
    diagUcliCwdLabel: "project directory",
    diagUcliCwdPlaceholder: "e.g. /home/fatihyuce/work/projects/...",
    diagUcliNewSession: "— new —",
    diagUcliNewSessionNameLabel: "new session name",
    diagUcliPromptLabel: "prompt",
    diagUcliPromptPlaceholder: "what do you want to ask ucli?",
    diagUcliModelLabel: "model",
    diagUcliEndpointLabel: "endpoint (optional)",
    diagUcliEndpointPlaceholder: "leave empty for local Ollama (http://localhost:11434/v1)",
    diagUcliApiKeyLabel: "API key (optional, never stored)",
    diagUcliSessionLabel: "session name (optional)",
    diagUcliSessionPlaceholder: "if set, remembers turns across calls (.ucli/chat/NAME.jsonl)",
    diagUcliBtn: "ask ucli",
    diagUcliAsking: "asking…",
    diagUcliResult: (answer, rounds, calls) => `${answer}\n\n(${rounds} model round${rounds === 1 ? "" : "s"}, ${calls} tool call${calls === 1 ? "" : "s"})`,
    diagLogTitle: "recent diag-log entries",
    diagLogLoading: "loading…",
    diagRunAfterFail: "Switch to the Diagnostics tab and run the spawn health test?",
    handoverMsgTitle: "handover text",
    handoverMsgHint: "the wrap-up message the handover button sends, in the currently selected language — copy it and paste it by hand without opening a separate CLI",
    protectedBadge: "caution",
    protectedHint: "keeps the guard alive — be careful with bulk selection/actions on this row",
    hostBadgeHint: (host) => `running on host "${host}" (not local)`,
    hostProbeTitle: "address probe (every few minutes; the fastest healthy address is used)",
    hostProbeActive: "active",
    hostProbeStats: (ms, avg, fails, total) => `${ms == null ? "unreachable" : `${ms} ms`} · avg ${avg ?? "-"} ms · errors ${fails} (of ${total})`,
    hostProbeScore: (score, med, p90, failRate, n, warm) =>
      !warm ? `warming up (${n} attempts)` : score == null ? `no score (no success, ${n} attempts)` : `score ${score} (median ${med} / p90 ${p90} ms, ${Math.round(failRate * 100)}% failed, ${n} attempts)`,
    ownerBadgeHint: (uid) => `session owner: ${uid}`,
    modelLiveDiffersHint: (registered) =>
      `The session is running on this model right now (switched live, or launched one-off). Registered/launch model: ${registered}`,
    hostsUnreachableMsg: (names) => `⚠ ${names.length} host(s) unreachable: ${names.join(", ")}`,
    hostsTitle: "Remote hosts",
    hostsDesc:
      "Connect another machine's claudeops panel here — that machine's sessions get added to the lists above with a host badge.",
    hostNameLabel: "name",
    hostBaseUrlLabel: "tunnel URL",
    hostTokenLabel: "token",
    hostExtraUrlsLabel: "backup URLs (optional)",
    hostExtraUrlsHint:
      "comma/newline-separated — tried in order if the one above fails, a working one gets promoted automatically",
    hostAddBtn: "add host",
    hostAdding: "adding…",
    hostSaveBtn: "save",
    hostSaving: "saving…",
    hostEditBtn: "edit",
    hostCancelEdit: "cancel",
    hostTokenKeepHint: "leave blank to keep the current token",
    hostRemoveBtn: "remove",
    hostRemoveConfirm: (name) =>
      `Remove host "${name}"? (sessions on that host aren't affected, only this panel's connection to it)`,
    hostTestBtn: "test now",
    hostTesting: "testing…",
    hostNone: "no remote hosts registered",
    cliInstallLabel: "CLI install",
    cliInstallDesc:
      "if any of these aren't already on this machine, installs into claudeops's own bin dir (~/.claude/claudeops/bin — claude/codex/copilot via npm --prefix, agy via the official antigravity.google install script's --dir flag — none of these are a real global/system install, just this user).",
    cliInstallBtn: "install",
    cliInstalling: "installing…",
    cliUpdateBtn: "update",
    cliManagedByUs: "installed by claudeops",
    cliFoundElsewhere: "already present on this system (left alone)",
    cliManualOnly: "no automated install, manually:",
    cliInstallHostLabel: "machine",
    cliInstallHostUnreachable: "can't reach this host right now",
    cliInstallHostOutdated: "this host's claudeops doesn't support this feature yet — needs a git pull + service restart there",
    hostConnected: "connected",
    hostUnreachable: "unreachable",
    hostLocalLabel: "this machine (local)",
    tunnelInfoLabel: "this machine's tunnel",
    tunnelNoneMsg: "no active tunnel (start with py/cops service install or web --tunnel)",
    settingsDesc: "These settings are stored server-side (~/.claude/claudeops/settings.json) — the same on every device/browser you sign in from, phone included. Each choice saves instantly.",
    settingsSingleUserWarning: "⚠ This is a single-user tool: never share your token or tunnel URL — anyone with access can drive your CLI sessions (and whichever provider account is behind them), which most providers' terms of service may not allow.",
    settingsAuto: "(auto)",
    settingsAutoModel: (model) => `(auto: ${model})`,
    themeLabel: "theme",
    themeSystem: "system",
    themeLight: "light",
    themeDark: "dark",
    handoverEffortLabel: "handover default effort",
    handoverEffortHint: "the effort level sessions reopened by handover (Phase 1/Phase 2/the panel's single-session handover button) get — becomes the respawned session's persistent default for its whole life until the NEXT handover",
    historyWarnLabel: "line warn threshold",
    historyWarnHint: "once terminal scrollback reaches this many lines, the Terminal view's counter is highlighted and the 'select needs attention' bulk button also picks up this session — flags it as approaching tmux's fixed 2000-line cap (past which the oldest lines get dropped)",
    layoutGridLabel: "layout density",
    layoutGridHint: "how many windows the Layout tab opens per desktop: 2 (side-by-side halves), 4 (2×2, default), 8 (4×2, dense)",
    layoutReserveLabel: "empty slots",
    layoutReserveHint: "Leave the LAST this-many slots empty on every desktop (1 on 2×2 = bottom-right corner). 0 = off (default).",
    spawnDesktopLabel: "new CLI desktop",
    spawnDesktopHint: "A newly started CLI window opens directly on this desktop; the desktop you are looking at does not change. If it does not exist, falls back to 2, then 1. Default 2.",
    spawnDesktopOff: "off (current desktop)",
    fleetSortLabel: "fleet sort",
    fleetSortHint: "primary sort key for groups in the Running/Registered/Disabled/Retired tables — by name (default, the short name shown on screen) or by folder path (the project's full cwd — keeps sessions in the same folder next to each other, but the name doesn't always track the folder)",
    fleetSortByName: "by name",
    fleetSortByCwd: "by folder path",
    snapshotLabel: "Fleet snapshot",
    snapshotDesc: "save the running sessions, then (e.g. after a reboot) reopen all of them with the EXACT model/effort/permission-mode they were running with (open mirror windows are saved and reopened too)",
    snapshotNone: "no snapshot saved yet",
    snapshotInfo: (count, when, kind) =>
      `Last snapshot (${kind === "closing" ? "closing" : "manual"}): ${when}, ${count} session(s)`,
    snapshotSaveBtn: "Save snapshot",
    snapshotSaving: "Saving…",
    snapshotResumeBtn: "Resume latest snapshot",
    snapshotResuming: "Resuming…",
    snapshotHiddenLabel: "Start hidden (no window)",
    snapshotResultSummary: (started, alreadyRunning, failed) =>
      `${started} started, ${alreadyRunning} already running, ${failed} failed`,
    snapshotMirrorsSuffix: (mirrors) => (mirrors > 0 ? `, ${mirrors} mirror window(s)` : ""),
    snapshotRemoteNote: (local, remote) =>
      `${local} local session(s) running now; a snapshot saves local sessions only. ${remote} remote-host session(s) are not covered.`,
    snapshotMirrorResult: (opened, alreadyOpen, failed, skipped) =>
      `mirror windows: ${opened} opened, ${alreadyOpen} already open, ${failed} failed` +
      (skipped > 0 ? `, ${skipped} skipped (hidden start)` : ""),
    snapshotKindManual: "manual",
    snapshotKindClosing: "closing",
    snapshotHistoryLabel: "History",
    snapshotHistoryEmpty: "no other snapshots in history",
    snapshotHistoryRow: (count, when) => `${when} — ${count} session(s)`,
    snapshotHistoryResumeBtn: "Resume",
    defaultModelLabel: "default model for new/resume (per CLI)",
    providerBinLabel: "CLI binary path override (optional)",
    providerBinDesc:
      "If a CLI isn't found on the normal PATH (e.g. a project-local install), enter its full path here — leave blank to use normal PATH lookup. This is machine-local, it never touches a shared PATH location.",
    providerBinPlaceholder: "/full/path/to/binary",
    byokSetPlaceholder: "•••• (set, type to replace)",
    byokEmptyPlaceholder: "not set yet",
    byokClearBtn: "clear",
    ucliLimitsLabel: "ucli effort limits (max-steps / max-context-kib / max-tool-calls / max-output-tokens)",
    ucliLimitsDesc:
      "Override on top of ucli's medium/high effort preset numbers. Empty = the preset's own default. max-context-kib's unit is KiB, not tokens. max-output-tokens is the per-response output length cap — too low and a long task (e.g. a deep review) can burn its whole step budget on 'cut off, continue' rounds without ever finishing.",
    ucliLimitsMaxStepsLabel: "max-steps",
    ucliLimitsMaxContextKibLabel: "max-context-kib (KiB)",
    ucliLimitsMaxToolCallsLabel: "max-tool-calls",
    ucliLimitsMaxOutputTokensLabel: "max-output-tokens",
    ucliLimitsRequestTimeoutLabel: "request-timeout-secs",
    uzakgozSettingsTitle: "uzakgoz settings (remote-desktop daemon)",
    uzakgozDirLabel: "source dir",
    uzakgozBinLabel: "prebuilt binary",
    uzakgozPortLabel: "port",
    uzakgozPlaceholderAuto: "auto",
    uzakgozSettingsHint: "Empty = default: dir ~/work/projects/tmp/uzakgoz (else the old in-repo copy), no binary (built from the dir; if set the build is skipped), port 8877. An invalid value is silently skipped. Applies at the NEXT start only.",
    ucliKeysTitle: "Model keys",
    ucliKeysDesc: "A key is write-only and is never shown here again (settings.json, mode 600). New ucli sessions already use the Evren key; the Claude, Grok and OpenRouter keys are stored for use at session start.",
    ucliSectionRun: "Run",
    ucliSectionStart: "Session start",
    ucliSectionGlobal: "Global settings",
    ucliSectionMetrics: "Metrics",
    ucliSectionCompare: "Comparison",
    ucliTabNoCli: "ucli is not enabled on this install (not in cli_list).",
    mixedCliBadgeHint: (c) => `Several CLIs share this folder; some rows here are ${c}`,
    ucliLimitsPlaceholderAuto: "empty = preset default",
    ucliLimitsReasoningLabel: "reasoning (--effort)",
    ucliLimitsReasoningHint:
      "The level passed to ucli as --effort (how much the model thinks). Auto: the session's effort (medium/high) goes through under the same name. Off: the flag is never passed (the old behaviour). If the model does not accept the field (read from Evren's capabilities, e.g. gemma-4-31b) it is not passed whatever you pick. Applies only to newly opened sessions.",
    ucliLimitsReasoningAuto: "auto (the session's effort)",
    ucliLimitsReasoningOff: "off (no flag)",
    ucliLimitsStreamLabel: "response streaming (--stream)",
    ucliLimitsStreamHint:
      "On by default. When on, the model response is requested as a stream: the 'thinking' / 'writing' phases and the amount received show in ucli's status file and in the row badge (which warns when the stream freezes), and the text is printed to the terminal live. The cost: (1) the answer appears twice in the terminal (the live stream, then the final output); (2) if the stream breaks off mid-way (a network drop) the call is NOT retried and the task fails, whereas a non-streamed call that drops before any answer arrives is retried. Applies only to newly opened sessions.",
    ucliLimitsStreamOff: "off",
    ucliLimitsStreamOn: "on (default)",
    ucliLimitsShowReasoningLabel: "reasoning output (--show-reasoning)",
    ucliLimitsShowReasoningHint:
      "Off by default. When on, the model's reasoning chunks are printed to the session window (stderr); the output can be long. Applies to newly started sessions only; not added if the ucli binary does not know the flag.",
    ucliLimitsShowReasoningOn: "on",
    ucliLimitsShowReasoningOff: "off (default)",
    ucliUsageWarnLabel: "ucli usage warning (quota-equivalent tokens per session)",
    ucliUsageWarnDesc:
      "The token badge turns amber/red at these thresholds. The number is what hits the Evren account quota (cached input counts 3%), not the raw total; it is the per-session sum since the process started. Colour only: nothing is stopped. Empty = default, off or 0 = that level disabled.",
    ucliUsageWarnAmberLabel: "amber threshold",
    ucliUsageWarnRedLabel: "red threshold",
    ucliUsageWarnPlaceholder: (def) => `empty = ${def}`,
    tunnelWatchLabel: "tunnel health watch",
    tunnelWatchHint:
      "If the public tunnel address answers HTTP 530 three checks in a row (about 3 minutes: the tunnel dropped from Cloudflare but the service still looks 'active'), cloudflared is restarted: the address CHANGES and an ntfy notice goes out. When off, a dropped tunnel needs a manual restart. A change applies within a minute, without restarting the tunnel. Works for the quick tunnel only (not a named tunnel).",
    tunnelWatchOn: "on (recommended)",
    tunnelWatchOff: "off",
    tunnelProtocolLabel: "tunnel protocol",
    tunnelProtocolHint:
      "cloudflared --protocol. On networks that block UDP/QUIC (e.g. eduroam) pick http2. Changing it restarts ONLY the tunnel service and the public URL CHANGES (ntfy goes out); the panel and sessions are not affected. 'leave as is' = do not touch the system setting.",
    tunnelProtocolKeep: "leave as is",
    sessionAutoLabel: "bring graphical session forward automatically",
    sessionAutoHint:
      "When the Remote Desktop tab opens and our own account's graphical session is not active, bring it forward (loginctl activate). Default OFF: it takes the screen away from another user who is on it. The screen lock is never opened.",
    sessionAutoOn: "on",
    sessionAutoOff: "off (default)",
    gfxTitle: "Graphical session",
    gfxYours: "The screen is on our account.",
    gfxOther: (user) => `The screen is on \u201c${user}\u201d right now.`,
    gfxNone: "No active graphical session is visible.",
    gfxLocked: "The screen is locked.",
    gfxLock: "Lock screen",
    gfxUnlock: "Unlock",
    gfxLockConfirm: "Lock this computer's screen?",
    gfxUnlockConfirm: "This computer will be unlocked WITHOUT asking for the password (your own session only). Are you sure?",
    gfxLockDone: "Screen locked.",
    gfxUnlockDone: "Screen unlocked.",
    gfxBring: "Bring my session forward",
    gfxBringing: "Bringing forward…",
    gfxConfirm: (user) => `This takes the screen from \u201c${user}\u201d. Continue?`,
    gfxConfirmYes: "Yes, bring forward",
    gfxCancel: "Cancel",
    gfxFailed: (err) => `Could not bring forward: ${err}`,
    gfxNoSession: "This account has no graphical session.",
    defaultEffortLabel: "default effort for new sessions (per CLI)",
    routingGuidanceLabel: "model/effort routing guidance",
    routingGuidanceDesc:
      "Newly opened sessions get a 'start low, pick sub-agent/model per task' guidance (claude: appended to the system prompt on every launch; codex: a marked block in ~/.codex/AGENTS.md, agy: in ~/.gemini/GEMINI.md). Running sessions are unaffected until reopened. Leave the text empty to use the bundled default. The global file path for copilot is not verified yet (account quota exhausted).",
    routingGuidancePlaceholder: "empty = bundled default text (data/routing.md)",
    ucliEndpointLabel: "ucli endpoint (OpenAI-compatible URL)",
    ucliEndpointPlaceholder: "empty = Evren (https://evren-llmapi.ssyz.org.tr/v1)",
    ucliEndpointHint: "The model-list fetch and NEW ucli sessions' --endpoint read this; running sessions are unchanged. The API key stays in the BYOK field under Settings > model. An invalid address is ignored (falls back to Evren).",
    ucliWebLabel: "ucli web tools (search / page fetch)",
    ucliWebDesc:
      "Applies only to ucli sessions newly opened from claudeops; running ones keep their old settings, and the panel does not need a restart. Search is ON by default: with an empty address the local SearXNG managed by claudeops is used (a docker container reachable from this machine only; this temporary bridge goes away once ucli does search itself). Page fetch (fetch_url) is OFF by default and opens only to the domains listed below.",
    ucliWebSearchUrlLabel: "search address (SearXNG)",
    ucliWebSearchUrlPlaceholder: "empty = automatic local SearXNG",
    ucliWebSearchUrlHint:
      "SearXNG address, e.g. http://127.0.0.1:8888/search. When set it wins and docker is left alone. An invalid address leaves search OFF; it never redirects elsewhere.",
    ucliWebDockerLabel: "automatic local search (docker)",
    ucliWebDockerHint:
      "While the search address is empty, the SearXNG container managed by claudeops is set up or started when a ucli session opens. Not used when a search address is set.",
    ucliWebDockerAuto: "on (default)",
    ucliWebDockerOff: "off",
    ucliWebFetchLabel: "domains allowed for page fetch",
    ucliWebFetchPlaceholder: "empty = fetch_url off, e.g. en.wikipedia.org, docs.rs",
    ucliWebFetchHint:
      "Exact domain names separated by commas or spaces (no wildcards). ucli only allows HTTP(S) GET requests to these.",
    ucliWebStateUrl: (url) => `Search: ${url}`,
    ucliWebStateUrlInvalid: "Search: invalid address, stays OFF (must start with http:// or https://)",
    ucliWebStateAuto: "Search: automatic local SearXNG (docker)",
    ucliWebStateOff: "Search: off",
    ucliWebFetchOn: "Page fetch: open to the listed domains",
    ucliWebFetchOff: "Page fetch: off",
    ucliScriptLabel: "ucli script layer (Lua)",
    ucliScriptDesc:
      "The model writes one short Lua program; ucli runs it inside its own process and calls its tools from that program, and only the small value the program returns goes back to the model. Applies only to ucli sessions newly opened from claudeops; running ones keep their old settings. OFF by default: the token saving has not been shown by a controlled measurement yet, the proven value is accuracy on mechanical work (e.g. counting letters). Every tool call made inside a script counts separately against the max-tool-calls budget above.",
    ucliScriptModeLabel: "script mode (--allow-script)",
    ucliScriptModeHint:
      "Read-only: scripts may only call read-only tools. Full: scripts may call EVERYTHING the session already gives the model (writes only if the session was opened with write permission; also fetch_url, web_search and MCP tools). The gates are the model's own, a script gains no extra authority. If the installed ucli binary does not know the flag it is silently skipped (logged in the diagnostics log).",
    ucliScriptOff: "off (default)",
    ucliScriptRead: "read-only (read)",
    ucliScriptFull: "full",
    ucliAgentsLabel: "ucli sub-agents",
    ucliAgentsDesc:
      "Whether ucli sessions may spawn sub-agents from inside. Applies only to ucli sessions newly opened from claudeops; running ones keep their old settings. The USD cap below applies to each sub-agent.",
    ucliAgentsEnabledLabel: "sub-agents",
    ucliAgentsOn: "on (default)",
    ucliAgentsOff: "off",
    ucliSessionCostLabel: "total cap per session (USD)",
    ucliSessionCostPlaceholder: "empty = 8, 0 = no cap",
    ucliAgentsAskLabel: "sub-agent questions go to the owner in the panel",
    ucliAgentsAskEditLabel: "ask the owner before every sub-agent edit (mode edit)",
    ucliAgentsCostLabel: "cap per sub-agent (USD)",
    ucliAgentsCostPlaceholder: "empty = 2, 0 = no cap",
    tabHintToggle: "Show/hide description",
    tabSettingsGeneral: "general",
    tabSettingsModels: "models",
    tabSettingsFleet: "fleet",
    tabSettingsLayout: "layout",
    tabSettingsUsage: "usage",
    tabDiagStatus: "status",
    tabDiagAsk: "ask",
    tabDiagLog: "log",
    hostPickLabel: "Machine",
    hostOutdated: "claudeops on that machine may be out of date",
    usageWarning:
      "⚠ Checking actually sends `/usage` to a RUNNING session of that CLI, briefly changing its screen (one nobody's watching is preferred) — not automatic/continuous, only when you press it.",
    usageCheckBtn: "Check usage",
    usageRefreshBtn: "Refresh now",
    usageAge: (s) => (s == null ? "age unknown" : s < 90 ? `${s}s ago` : `${Math.round(s / 60)} min ago`),
    usageNoState: "No stored reading yet; press 'Refresh now'.",
    usageChecking: "checking…",
    usageNotSupported: "not supported",
    usageNoSession: "no running session",
    usageAllBusy: "all running sessions are busy or awaiting a password, could not check right now",
    usageSendFailed: "could not send command",
    usageParseFailed: "could not read the response",
    usageNoEndpoint: "no remaining quota offered (provider has no balance endpoint; not an error)",
    usageNoAccount: "remaining quota not shown (this tool exposes no account quota; not an error, reason below)",
    usageAuthFailed: "key was rejected",
    usageNotInstalled: "not installed on this machine (or not found on the service path)",
    usageAuthRequired: "the CLI is not signed in on this machine",
    usageReadFailed: "could not be read",
    usageRequestFailed: "request failed",
    usageCheckedVia: (name) => `via ${name}`,
    contextBtn: "Check context",
    contextChecking: "checking…",
    contextHint: "injects /context into this session to show its context-window usage (won't run if the session is busy or awaiting a password)",
    contextUnsupported: "not supported for this CLI",
    contextNoTmux: "this session isn't tmux-backed",
    contextBusy: "session is busy right now, could not check",
    contextMasked: "session is awaiting masked input (e.g. a password), could not check",
    contextMaskUnknown: "session may be awaiting a password (state unknown), command not sent",
    contextSendFailed: "could not send command",
    contextParseFailed: "could not read the response",
    pagePrev: "prev",
    pageSizeLabel: "per page",
    pageNext: "next",
    pageOf: (page, total) => `page ${page}/${total}`,
    groupRunningBadge: "something in this group is running",
    collapseAllBtn: "collapse all",
    expandAllBtn: "expand all",
    searchPlaceholder: "search name, cwd or label:name…",
    searchClear: "clear search",
    loadingFirst: "Loading… (waiting for the first status data)",
    noSearchMatches: "Nothing matches the search.",
    tabTeam: "Team",
    tabSteward: "Steward",
    stewardDesc: "The steward is the scheduler that tours your projects: answer its open questions here (or from the /q link on your phone) and the answer reaches the session on the next tick. Projects and the idea inbox are the same data as py/cops steward.",
    stewardOff: "Loop is off (steward.enabled) — records are visible, nothing ticks on its own; the \"tick\" button still works.",
    stewardMode: (mode) => (mode === "observe" ? "mode: observe (actions touching sessions are only recorded)" : `mode: ${mode}`),
    stewardLastTick: (ago) => `last tick ${ago}`,
    stewardNoTick: "no tick yet",
    stewardBrain: "brain",
    stewardTickBtn: "tick",
    stewardCtlEnable: "Enable",
    stewardCtlDisable: "Disable",
    stewardCtlBrainStart: "Start brain",
    stewardCtlBrainStop: "Stop brain",
    stewardCtlTour: "Tour now",
    stewardCtlShutdown: "Controlled shutdown",
    stewardCtlShutdownConfirm: "Project sessions hand over and stop when done, then the brain stops. Start it?",
    stewardShutdownKeepHint: "Each session hands over when its work is done. Checked sessions stay OPEN after the handover (they only pause); unchecked ones are closed.",
    stewardShutdownKeepLabel: "keep open",
    stewardShutdownGo: "Start shutdown",
    stewardShutdownCancel: "Cancel",
    stewardIdTitle: "Identity management",
    stewardDigestDaily: "Digests",
    stewardDigestTours: "Tours",
    stewardDigestNone: "Nothing yet.",
    stewardDigestTruncated: "(truncated above 256 KiB)",
    stewardIdCreateHint: "A new identity starts OFF in observe mode (2-16 lowercase letters).",
    stewardIdNewPlaceholder: "identity id",
    stewardIdLabelPlaceholder: "label (optional)",
    stewardIdCreate: "Create",
    stewardIdRole: "role (generic: dynamic projects, Opus medium main session, upper tiers need approval)",
    stewardProjAddPlaceholder: "project name from the roster",
    stewardProjAdd: "Add project",
    stewardProjRemove: "Remove",
    stewardProjPause: "Pause",
    stewardProjRun: "Run",
    stewardProjResume: "Resume",
    stewardProjCloseOne: "Finish and close",
    stewardProjCloseOneConfirm: (n) => `${n}: no new work; when the current task ends a handover is taken and the session is closed. Other projects keep running. Continue?`,
    stewardProjRemoveConfirm: (name: string) => `Remove '${name}' from this steward? (session, roster and folder stay)`,
    stewardIdRemove: "Remove this identity",
    stewardIdRemoveConfirm: "Remove this identity? Its folder moves to .removed/; refused if it has projects or a running brain.",
    stewardIdDefaultKeep: "'default' cannot be removed.",
    stewardIdTransfer: "Transfer project",
    stewardIdTransferHint: "A running session blocks a transfer; stop it first.",
    stewardIdProject: "project",
    stewardIdTo: "target identity",
    stewardIdDone: "Done",
    stewardSvcTitle: "Services (varaka)",
    stewardSvcHint: "Machine-wide passive service registry. No token value is entered, only the token FILE path.",
    stewardSvcNone: "No registered service.",
    stewardSvcName: "name",
    stewardSvcUrl: "url (http://…)",
    stewardSvcTokenFile: "token file path",
    stewardSvcAdd: "Add service",
    stewardSvcRm: "Remove",
    stewardSvcRmConfirm: "Remove this service?",
    stewardSvcOpenJobs: "open jobs",
    stewardSvcNoToken: "token file MISSING",
    stewardJobsTitle: "Job queue",
    stewardDirTitle: "Sent directives",
    stewardDirNone: "No directives yet.",
    stewardDirTodoOpen: "open in TODO",
    stewardDirTodoClosed: "closed in TODO",
    stewardDirTodoMissing: "not in TODO",
    stewardDirTodoHint: "The 'direktif <id>' line in the target project's TODO.md",
    stewardJobsNone: "No jobs.",
    stewardJobsAll: "All",
    stewardJobsOpen: "Open",
    stewardJobsPoll: "Poll now",
    stewardJobsAck: "Mark delivered",
    stewardJobsAwaiting: "Waiting for a human admin in varaka; it cannot be approved here.",
    stewardJobsSubmit: "Submit job",
    stewardJobsKind: "kind",
    stewardJobsFiles: "files (comma-separated, relative to the project)",
    stewardJobsParams: "params (JSON, optional)",
    stewardJobsNote: "note (optional)",
    stewardJobsSubmitted: "Job submitted",
    stewardJobsBadJson: "Params are not valid JSON",
    stewardActTitle: "Project actions",
    stewardActHint: "A directive is typed into the session; handover, stop and restart affect the running session.",
    stewardActDirective: "Send directive",
    stewardActHandover: "Request handover",
    stewardActRestart: "Restart",
    stewardActStop: "Stop",
    stewardActText: "directive text",
    stewardActConfirm: "This affects the running session. Continue?",
    stewardActDone: "Sent",
    stewardLogTitle: "Event log",
    stewardLogRefresh: "Refresh",
    stewardLogNone: "No entries.",
    stewardSdRunning: "Controlled shutdown in progress",
    stewardCtlUp: "Start everything",
    stewardCtlUpHint: "Enables the loop, restores closed (# CLOSED) project rows and starts the brain.",
    stewardCtlDrainOn: "Stop taking new work",
    stewardCtlDrainOff: "Resume new work",
    stewardDrainBanner: "Draining: the steward opens no sessions and the brain cannot give directives; running work, answers and handovers continue.",
    stewardSdDone: "Controlled shutdown finished",
    stewardSdLeftPaused: "left paused (a partial shutdown does not restore the phase); to reopen: py/cops steward set <name> --phase planned or the projects tab",
    stewardSdCancelled: "Controlled shutdown cancelled (steward re-enabled)",
    stewardSettingsTitle: "Settings",
    stewardSetTick: "tick (s)",
    stewardSetTour: "tour interval (min)",
    stewardSetTourRetry: "tour retry (min)",
    stewardSetIdle: "idle threshold (min)",
    stewardSetReview: "review threshold (min)",
    stewardSetMaxActive: "max active projects",
    stewardPendingTitle: "Pending items (next tour)",
    stewardSubOps: "Operations",
    stewardSubJobs: "Job queue",
    stewardNoPending: "No pending items.",
    stewardColCadence: "cadence (min)",
    stewardOnlyTask: "task only",
    stewardOnlyTaskTitle: "Periodic task only: the steward hands out no TODO.md work (no idle nudges, no early opening, no brain directives)",
    stewardOpenTerminal: "Open terminal",
    stewardSaved: "Saved",
    stewardStatQuestions: "open questions",
    stewardStatIdeas: "new ideas",
    stewardStatPending: "pending items",
    stewardApiErrors: "Sessions stuck on an API error (auto 'devam' in progress)",
    stewardStatProjects: "projects",
    stewardQuestionsTitle: "Questions",
    stewardNoQuestions: "No open questions.",
    stewardClosedQuestionsBadge: (n: number) => `steward off: ${n} open question(s)`,
    stewardClosedQuestionsHint: "This steward identity is OFF; its questions are waiting, answers are only delivered to sessions while the identity is on.",
    stewardClosedQuestionsShort: "steward off, open questions",
    stewardAnswerPlaceholder: "answer… (an option number works too)",
    stewardAnswerBtn: "Answer",
    stewardAnswered: "answered",
    stewardAskTitle: "Ask a question (a note to yourself/the brain; also pushed to your phone)",
    stewardAskPlaceholder: "question text",
    stewardAskOptionsPlaceholder: "options, comma-separated (optional): yes, no, later",
    stewardAskBtn: "Ask",
    stewardProjectsTitle: "Projects",
    stewardNoProjects: "No steward projects yet — py/cops steward import takes the roster.",
    stewardColProject: "project",
    stewardColPhase: "phase",
    stewardColPriority: "priority",
    stewardColNext: "next step (card)",
    stewardColVisit: "last visit",
    stewardNever: "never",
    stewardDetailBtn: "Details",
    stewardIdeasTitle: "Idea inbox",
    stewardNoIdeas: "No new ideas.",
    stewardIdeaPlaceholder: "idea…",
    stewardIdeaProjectAuto: "project: auto",
    stewardIdeaProjectTitle: "The idea's project; empty = brain assigns. Export to \"its project\" writes there.",
    stewardIdeaAddBtn: "Add",
    stewardIdeaLater: "later",
    stewardIdeaDrop: "drop",
    stewardIdeaToTodo: "To TODO",
    stewardIdeaToTbd: "To TBD",
    stewardIdeaToTodoTitle: "Append the idea to the project's TODO.md; it leaves the list, the record stays on the idea",
    stewardIdeaToTbdTitle: "Append the idea to the project's TOBEDECIDED.md; it leaves the list, the record stays on the idea",
    stewardIdeaExported: "Added.",
    stewardExportTarget: "Add to:",
    stewardExportProject: "its project",
    stewardExportAll: "all projects",
    stewardRecentTitle: "Recent actions",
    stewardDry: "dry",
    stewardHostDown: "host unreachable: no actions on this project",
    stewardHostBackoff: "host backing off: waiting before retrying",
    stewardPick: "steward",
    rvTitle: "Review board",
    hReviewBadge: "REVIEW",
    hStewardBadge: "STEWARD",
    hBrain: "brain",
    hReviewGroup: "Review runs",
    hInstancesGroup: "Registration history",
    hChatTool: "tool",
    hChatSystem: "system",
    hReviewHint: "Review run: shown read-only as a chat; updates live while running.",
    rvWatchBtn: "watch",
    rvWatchTitle: "This process belongs to a running review: watch it read-only without adopting (adopt would kill the run)",
    rvTabChat: "chat",
    rvTabRaw: "raw stream",
    hOpenBtn: "Open",
    rvDesc: "Project x model matrix: each cell is one model's latest review of a project. The checkbox enables/disables the project in the pool.",
    rvOff: "This reviewer is off: no new reviews start.",
    rvProject: "Project",
    rvEnabled: "On",
    rvComplete: "30d complete",
    rvNever: "never",
    rvPoolAdd: "Add project to pool",
    rvSubBoard: "Review board",
    rvSubSettings: "Settings",
    rvWhereTitle: "Where remote projects are reviewed",
    rvWhereLocalPath: "local copy path (absolute, git)",
    rvWhereApply: "Apply",
    rvLessons: "Lessons",
    rvLessonsDesc: "Lessons from pairs the reviewer could not finish with ucli. Pending: not sent yet; sent: delivered, no confirmation; no ack: 24 h without a reply; handled: the session confirmed with STEWARD-LESSON.",
    rvLessonsNone: "No lessons.",
    rvLessonPending: "pending",
    rvLessonSent: "sent",
    rvLessonStale: "no ack",
    rvLessonFailed: "undeliverable",
    rvLessonDone: "handled",
    rvLessonResend: "Resend",
    rvLessonResent: "Will be resent next tick",
    rvWhereAsk: "ask",
    rvWhereLocal: "local copy",
    rvWhereRemote: "on the host",
    rvWhereOff: "off",
    rvAddBtn: "Add",
    rvOnly: "only this",
    rvOnlyTip: "Keep only this project enabled and disable the others in the pool (nothing is removed).",
    rvSummary: (on, total, running, targets) => `Pool: ${on}/${total} projects enabled · ${targets} targets (slots) · ${running} runs in progress`,
    rvRemove: "Remove",
    rvRunTitle: "Run now",
    rvRunning: "Running jobs",
    rvNoRunning: "No running jobs.",
    rvCancel: "Cancel",
    rvCancelAll: "Cancel all",
    rvNoPool: "The pool is empty.",
    rvNoTargets: "No models available.",
    rvOpenFile: "Open review file",
    rvChat: "Open the chat of the latest run",
    rvFileClose: "Close",
    rvTruncated: "(truncated)",
    rvFindings: "Findings",
    rvAllStates: "all states",
    rvAllProjects: "all projects",
    rvNoFindings: "No findings.",
    rvVerify: "Verify",
    rvApprove: "Approve",
    rvReject: "Reject",
    rvExportTodo: "Export to TODO",
    rvExportTbd: "Export to TBD",
    rvRefutedHint: "A refuted finding cannot be approved",
    rvDone: "Done.",
    rvExported: "Exported",
    rvSkippedSensitive: "findings skipped as sensitive",
    rvVerifySent: "Verification sent",
    rvApproveAll: "Approve all verified",
    rvApproveAllDone: "Bulk approval",
    rvAutoVerify: "Auto-verify",
    rvAutoApprove: "Auto-approve",
    rvAutoApproveOff: "off (I approve everything)",
    rvAutoApproveP3: "minor findings only (P3)",
    rvAutoApproveP2: "important (P2) and minor (P3) findings",
    rvAutoApproveAll: "all (P1 too, unclear too; except ones mentioning secrets)",
    rvAutoApproveHint: "Only findings the verifier confirmed are auto-approved. Critical (P1), ones the verifier was unsure about, and any mentioning a password/secret are NEVER auto-approved and stay with you. Approving does not write files; export is a separate step. This is ONE choice (picking P2 also covers P3).",
    rvAutoHint: "Verification goes to the project's running session (waits if busy). Approval does not write files; P1, unclear and password/secret findings always stay with you.",
    rvAutoExport: "Write approved to TODO.md",
    rvManualExport: "⚠ {n} finding(s) hold a secret value and were not auto-written: manual export needed (hover)",
    rvAutoExportHint: "When on, approved findings are written to the local project's TODO.md and unverified (decision-needed) findings to TOBEDECIDED.md automatically (one project per tick); remote projects and password/secret findings are skipped.",
    rvEvrenTitle: "Evren/ucli:",
    rvEvrenHint: "Evren (ucli) review budgets. Context and read page 0 = ucli derives them from the model's /models entry (recommended). With scripts on the model batches read-only tools in one turn; measured ~3x faster with more findings (2026-11-04), the call budget grows x7 automatically. Applies to new runs.",
    rvEvrenScript: "Scripts (read-only)",
    rvEvrenToolCalls: "Tool calls",
    rvEvrenContextKib: "Context KiB (0=auto)",
    rvEvrenReadKib: "Read KiB (0=auto)",
    rvSlotsTitle: "Slots and models:",
    rvSlotsHint: "Concurrent runs per mode (agy=2,evren=1; 0 = mode off, empty/off = single job). Model lists are comma-separated; empty = whole catalog. Saved on Enter or blur.",
    rvSlots: "Slots",
    rvEvrenAuto: "Evren slots automatic",
    rvEvrenAutoHint: "When on, the number of concurrent Evren runs is computed from the account quota (/v1/quota: concurrency 8, daily remaining) and the per-model fair share (glm/gemma 2); halves on 503 model_capacity_exhausted and 429 and recovers after 10 quiet minutes. When off, the Slots above (evren=N) apply manually.",
    rvEvrenQuotaDaily: "Evren daily remaining",
    rvCopilotQuota: "Copilot AI Credits used",
    rvCopilotBlockedUntil: "blocked until",
    rvEvrenQuotaSlots: "current slots",
    rvEvrenQuotaBackoff: "backoff level",
    rvEvrenQuotaNone: "quota unreadable (manual setting applies)",
    rvAgyModels: "agy models",
    rvEvrenModels: "Evren models",
    rvClaudeAuth: "Claude auth",
    rvClaudeAuthApi: "API key",
    rvClaudeAuthSub: "Max subscription (tied to quota guard)",
    rvClaudeModels: "Claude models (model@effort; empty + subscription = catalog Fable low/medium/high)",
    rvModelsAll: "(empty = all)",
    rvVerifierTitle: "Verifier:",
    rvVerifierHint: "Who verifies findings. self = the reviewer's own read-only process (project session stays asleep), session = the project's main session. Provider applies to self mode only; with Evren, verification waits while an Evren review runs. Empty model = provider default (claude Sonnet 5.5, others the first of their model list).",
    rvVerifyMode: "Mode",
    rvVerifyModeSelf: "self (own process)",
    rvVerifyModeSession: "session (project session)",
    rvVerifyProvider: "Provider",
    rvVerifyModel: "Model",
    rvVerifyModelDefault: "(empty = default)",
    stewardRowStat: (projects, questions) => `${projects} project${projects === 1 ? "" : "s"} · ${questions} open question${questions === 1 ? "" : "s"}`,
    stewardOn: "on",
    stewardOffShort: "off",
    orchDesc: "Send the same task to several sessions and compare the answers. An optional controller can write its own brief for the task first; an optional decider can see the workers' answers and make the final call — with neither assigned, the result is decided by majority vote among the workers. The controller (if any) gets a result message once the run finishes.",
    orchLineupTitle: "Lineup",
    orchAddSelectedBtn: "Add selected",
    orchAddSelectedHint: "Adds the sessions checked in the Running tab (running + local + holding a conversation) to the lineup as workers",
    orchNoSelectionMsg: "Check at least one session in the Running tab first.",
    orchSkippedIneligible: (names) => `skipped (not eligible): ${names}`,
    orchLineupEmpty: "Lineup is empty — check sessions in the Running tab and click \"Add selected\".",
    orchRemoveBtn: "remove",
    orchRoleLabel: (role) => {
      const m: Record<string, string> = { worker: "worker", controller: "controller", decider: "decider" };
      return m[role] ?? role;
    },
    orchNeedsWorkerMsg: "at least one participant with the \"worker\" role is required",
    orchBriefLabel: "Brief (written by the controller, sent to the workers)",
    orchHandoffLabel: "result message sent to the controller",
    orchTaskLabel: "Task",
    orchTaskPlaceholder: "What should the workers do/answer…",
    orchVerdictHintLabel: "verdict format hint (optional)",
    orchVerdictHintPlaceholder: "e.g. answer with only yes or no",
    orchTimeoutLabel: "worker timeout (s)",
    orchRunBtn: "Run as team",
    orchStarting: "starting…",
    orchRunConfirm: (names, task) => `These sessions will be messaged: ${names.join(", ")}\n\nTask: ${task}\n\nProceed?`,
    orchCancelRunBtn: "cancel run",
    orchCancelRunConfirm: "Cancel this run? (messages already sent can't be recalled, this only stops waiting)",
    orchBackBtn: "◀ back",
    orchStatusLabel: (status) => {
      const m: Record<string, string> = {
        briefing: "writing brief", working: "working", deciding: "deciding",
        done: "done", needs_human: "needs a human", failed: "failed", cancelled: "cancelled",
      };
      return m[status] ?? status;
    },
    orchResultStatusLabel: (status) => {
      const m: Record<string, string> = { ok: "ok", timeout: "timed out", cancelled: "cancelled", send_failed: "send failed", no_envelope: "no verdict format", unreachable: "unreachable", pending: "pending" };
      return m[status] ?? status;
    },
    orchOutcomeMethodLabel: (method) => {
      const m: Record<string, string> = { decider: "decider", unanimous: "unanimous", majority: "majority", single_worker: "single worker", no_consensus: "no consensus", none: "no result" };
      return m[method] ?? method;
    },
    orchFinalLabel: "Result",
    orchTallyLabel: "Votes",
    orchAbstainedLabel: "Abstained",
    orchHistoryTitle: "Run history",
    orchHistoryEmpty: "No runs yet.",
    orchShowMoreBtn: "show more",
    orchViewBtn: "view",
  },
};
