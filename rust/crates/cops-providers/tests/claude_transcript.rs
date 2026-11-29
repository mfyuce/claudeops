//! claude transkripti okuyucularının parite dışında kalan sözleşmesi: pencere sınırı, tarama sırasında büyüyen/kısalan
//! dosya, okuma hatası, bozuk girdide panik olmaması ve önbellek adaylarının seçimi. Sahte, bellek içi `Probe`.

use cops_providers::bg_work::Clock;
use cops_providers::claude_transcript::{FIRST_WINDOW_BYTES, MAX_WINDOW_BYTES};
use cops_providers::ucli_opts::Toolchain;
use cops_providers::{
    Cli, FileStat, Live, LiveProbe, McpRegisterError, Paths, Probe, Settings, SqlCell,
};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
struct Mem {
    files: HashMap<String, Vec<u8>>,
    /// `file_size`in bildirdiği boyut (dosyanın okuma anındaki içeriğinden farklı olabilir).
    stale_size: Option<u64>,
    /// Bu sıradaki (0 tabanlı) okumadan itibaren hata.
    fail_from_read: Option<usize>,
    /// `sessions/42.json`ın yerine geçen gövde.
    record: Option<String>,
    /// (başlangıç, uzunluk)
    reads: RefCell<Vec<(u64, u64)>>,
}

impl Probe for Mem {
    fn is_file(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }
    fn file_size(&self, path: &str) -> Option<u64> {
        let real = self.files.get(path)?.len() as u64;
        Some(self.stale_size.unwrap_or(real))
    }
    fn is_dir(&self, _: &str) -> bool {
        unreachable!()
    }
    fn exists(&self, _: &str) -> bool {
        unreachable!()
    }
    fn is_symlink(&self, _: &str) -> bool {
        unreachable!()
    }
    fn is_executable_file(&self, _: &str) -> bool {
        unreachable!()
    }
    fn read_text(&self, _: &str) -> Option<String> {
        unreachable!()
    }
    fn realpath(&self, _: &str) -> String {
        unreachable!()
    }
    fn which(&self, _: &str) -> Option<String> {
        unreachable!()
    }
    fn env_var(&self, _: &str) -> Option<String> {
        unreachable!()
    }
    fn claude_help(&self, _: &str) -> String {
        unreachable!()
    }
    fn ucli_chat_help(&self, _: &str) -> String {
        unreachable!()
    }
    fn path_executables(&self) -> Vec<String> {
        unreachable!()
    }
    fn rust_toolchain(&self) -> Result<Toolchain, String> {
        unreachable!()
    }
    fn searxng_url(&self, _: &str, _: bool) -> Option<String> {
        unreachable!()
    }
    fn checks_registry(&self, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn claude_cost_gate(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
        unreachable!()
    }
    fn ucli_child_caps(&self, _: &str) -> Option<cops_providers::pyjson::Py> {
        None
    }
    fn issue_agent_token(&self, _: &str) -> Result<String, String> {
        unreachable!()
    }
    fn panel_port(&self) -> Option<u16> {
        unreachable!()
    }
    fn apply_now(
        &self,
        _: &cops_providers::Effect,
    ) -> Result<(), cops_providers::real::effects::EffectError> {
        unimplemented!()
    }
    fn spawn_env_token(&self) -> String {
        unimplemented!()
    }
    fn register_mcp(&self, _: &str, _: &str, _: &[String]) -> Result<bool, McpRegisterError> {
        unreachable!()
    }
}

impl LiveProbe for Mem {
    fn read_range(&self, path: &str, start: u64, len: u64) -> Option<Vec<u8>> {
        let nth = self.reads.borrow().len();
        self.reads.borrow_mut().push((start, len));
        if self.fail_from_read.is_some_and(|f| nth >= f) {
            return None;
        }
        let data = self.files.get(path)?;
        let from = (start as usize).min(data.len());
        let to = from.saturating_add(len as usize).min(data.len());
        Some(data[from..to].to_vec())
    }
    fn proc_stat(&self, pid: i64) -> Option<Vec<u8>> {
        let after = "S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0";
        (pid == 42).then(|| format!("42 (claude (x)) {after}").into_bytes())
    }
    fn stat(&self, _: &str) -> Option<FileStat> {
        None
    }
    fn current_dir(&self) -> String {
        "/".into()
    }
    fn agy_sids_doc(&self) -> Option<cops_providers::pyjson::Py> {
        unreachable!()
    }
    fn claude_project_dir(&self, _: &str) -> String {
        "/p".into()
    }
    fn read_bytes(&self, path: &str, _: u64) -> Option<Vec<u8>> {
        // `sessions/42.json`: pid'den kimlik
        (path == "/h/.claude/sessions/42.json").then(|| {
            let default = r#"{"pid":42,"sessionId":"from-pid","procStart":"777"}"#;
            self.record
                .as_deref()
                .unwrap_or(default)
                .as_bytes()
                .to_vec()
        })
    }
    fn read_tail(&self, _: &str, _: u64) -> Option<Vec<u8>> {
        unreachable!()
    }
    fn list_dir(&self, _: &str) -> Option<Vec<String>> {
        None
    }
    fn sqlite_cell(&self, _: &str, _: &str, _: &str) -> Option<SqlCell> {
        unreachable!()
    }
    fn sqlite_rows(
        &self,
        _: &str,
        _: &str,
        _: &[SqlCell],
        _: &mut dyn FnMut(Vec<SqlCell>) -> bool,
    ) -> bool {
        unreachable!()
    }
}

fn with<T>(mem: &Mem, f: impl FnOnce(&Live<'_>) -> T) -> T {
    let settings = Settings::default();
    let paths = Paths {
        claudeops_dir: "/s".into(),
        home: "/h".into(),
        repo_dir: "/r".into(),
    };
    f(&Live {
        settings: &settings,
        paths: &paths,
        probe: mem,
        clock: Clock {
            now: 0.0,
            zone: cops_providers::bg_work::Zone::Fixed(0),
        },
    })
}

fn one(data: impl Into<Vec<u8>>) -> Mem {
    Mem {
        files: HashMap::from([("/p/s.jsonl".to_string(), data.into())]),
        ..Default::default()
    }
}

fn row(second: u32, model: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2027-01-15T08:00:{second:02}Z","effort":"high","message":{{"model":"{model}","usage":{{"input_tokens":1}}}}}}"#
    )
}

/// `row` + dolgu; satır başı dosya sonundan `distance` bayt geride.
fn behind(distance: u64) -> Vec<u8> {
    let mut data = b"{}\n".to_vec();
    data.extend(format!("{}\n", row(1, "hedef")).into_bytes());
    data.resize(3 + distance as usize, b' ');
    data
}

fn model(mem: &Mem) -> Option<String> {
    with(mem, |l| l.last_assistant_model("/p/s.jsonl", None))
}

#[test]
fn window_grows_four_times_and_stops_at_the_limit() {
    let inside = one(behind(FIRST_WINDOW_BYTES));
    assert_eq!(model(&inside).as_deref(), Some("hedef"));
    assert_eq!(inside.reads.borrow().len(), 1);
    let outside = one(behind(FIRST_WINDOW_BYTES + 1));
    assert_eq!(model(&outside).as_deref(), Some("hedef"));
    assert_eq!(outside.reads.borrow().len(), 2);
    let last = one(behind(MAX_WINDOW_BYTES));
    assert_eq!(model(&last).as_deref(), Some("hedef"));
    let gone = one(behind(MAX_WINDOW_BYTES + 1));
    assert_eq!(model(&gone), None);
    // 64K, 256K, 1M, 4M: dördüncüden sonra büyümez; hiçbir okuma tavanı aşmaz
    let lengths: Vec<u64> = gone.reads.borrow().iter().map(|r| r.1).collect();
    assert_eq!(
        lengths,
        [FIRST_WINDOW_BYTES, 262_144, 1_048_576, MAX_WINDOW_BYTES]
    );
    let huge = one(vec![b'x'; 3 * MAX_WINDOW_BYTES as usize]);
    assert_eq!(model(&huge), None);
    assert!(huge.reads.borrow().iter().all(|r| r.1 <= MAX_WINDOW_BYTES));
}

#[test]
fn since_stops_the_scan_without_reading_further() {
    let mut data = vec![b' '; 200_000];
    data.extend(format!("\n{}\n", row(1, "eski")).into_bytes());
    let mem = one(data);
    // 2027-01-15T08:00:30Z
    assert_eq!(
        with(&mem, |l| l
            .last_assistant_model("/p/s.jsonl", Some(1_800_000_030.0))),
        None
    );
    assert_eq!(mem.reads.borrow().len(), 1);
}

#[test]
fn rows_appended_after_the_size_was_read_are_not_seen() {
    let old = format!("{}\n", row(1, "eski"));
    let mut mem = one(format!("{old}{}\n", row(2, "yeni")));
    mem.stale_size = Some(old.len() as u64);
    assert_eq!(model(&mem).as_deref(), Some("eski"));
}

#[test]
fn truncated_file_and_read_errors_mean_unknown() {
    let mut mem = one("{}\n");
    mem.stale_size = Some(10 * MAX_WINDOW_BYTES);
    assert_eq!(model(&mem), None);
    let mut mem = one(behind(FIRST_WINDOW_BYTES + 1));
    mem.fail_from_read = Some(1); // ikinci pencere okunamaz
    assert_eq!(model(&mem), None);
    assert_eq!(model(&Mem::default()), None);
}

#[test]
fn truncated_and_mutated_input_never_panics() {
    let base = format!("{}\n{}\n", row(1, "a"), row(2, "claude-sonnet-5")).into_bytes();
    let read = |data: Vec<u8>| {
        let mem = one(data);
        with(&mem, |l| {
            let _ = l.last_assistant_model("/p/s.jsonl", Some(1.0));
            let _ = l.last_assistant_effort("/p/s.jsonl", None);
            let _ = l.last_real_request_epoch("/p/s.jsonl");
        });
    };
    let mut state = 0x9e37_79b9_u64;
    let mut next = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for cut in 0..=base.len() {
        read(base[..cut].to_vec());
        read(base[cut..].to_vec());
    }
    for _ in 0..5000 {
        let mut data = base.clone();
        for _ in 0..1 + next(4) {
            let at = next(data.len());
            data[at] = next(256) as u8;
        }
        read(data);
    }
    read(vec![b'['; 1_000_000]);
    for model in [
        "claude-",
        "claude-sonnet-5-",
        &"claude-sonnet-5-".repeat(100_000),
        "İ🙂",
    ] {
        let _ = Cli::Claude.effort_switch_keeps_cache(Some(model));
    }
}

#[test]
fn cache_candidates_are_exact_files_and_newest_wins() {
    let files = [
        ("/p/cmd.jsonl", row(1, "m")),
        ("/p/from-pid.jsonl", row(9, "m")),
        ("/p/sibling.jsonl", row(50, "m")),
    ];
    let mem = Mem {
        files: files
            .into_iter()
            .map(|(p, r)| (p.to_string(), r.into_bytes()))
            .collect(),
        ..Default::default()
    };
    let at = |cli, sid, pid| with(&mem, |l| l.last_request_epoch(cli, "/w", sid, pid));
    assert_eq!(at(Cli::Claude, Some("cmd"), None), Some(1_800_000_001.0));
    assert_eq!(
        at(Cli::Claude, Some("cmd"), Some(42)),
        Some(1_800_000_009.0)
    );
    assert_eq!(at(Cli::Claude, None, Some(42)), Some(1_800_000_009.0));
    assert_eq!(at(Cli::Claude, None, Some(7)), None);
    assert_eq!(at(Cli::Claude, Some("missing"), None), None);
    for cli in Cli::ALL.into_iter().filter(|c| *c != Cli::Claude) {
        assert_eq!(at(cli, Some("cmd"), Some(42)), None);
        assert_eq!(cli.prompt_cache_ttl_seconds(), None);
        assert!(cli.effort_switch_keeps_cache(Some("claude-sonnet-5")));
    }
    assert_eq!(Cli::Claude.prompt_cache_ttl_seconds(), Some(3600));
}

#[test]
fn synthetic_and_unexpected_rows_do_not_hide_the_real_model() {
    let data = format!(
        "{}\n{}\n5\n{}\n{}\n",
        row(1, "gercek"),
        r#"{"type":"assistant","message":{"model":"<synthetic>"}}"#,
        r#"{"type":"assistant","message":null}"#,
        r#"{"type":"assistant","message":{"model":["x"]}}"#
    );
    let mem = one(data);
    assert_eq!(
        with(&mem, |l| l.live_or_spawn_model(
            "claude",
            "/w",
            Some("s"),
            "spawn",
            None
        )),
        "gercek"
    );
    assert_eq!(
        with(&mem, |l| l.live_or_spawn_effort(
            "claude",
            "/w",
            Some("s"),
            "spawn",
            None
        )),
        "high"
    );
    assert_eq!(
        with(&mem, |l| l.live_or_spawn_model(
            "bogus",
            "/w",
            Some("s"),
            "spawn",
            None
        )),
        "spawn"
    );
    assert_eq!(
        with(&mem, |l| l
            .live_or_spawn_model("claude", "/w", None, "spawn", None)),
        "spawn"
    );
}

/// sid bilinmiyorsa kimlik YALNIZ sürecin kendi kaydından; doğrulanamayan kayıt açılış değeri demektir.
#[test]
fn sidless_live_values_come_only_from_the_processes_own_record() {
    let own = |cwd: &str| {
        format!(
            "{{\"type\":\"user\",\"cwd\":\"{cwd}\"}}\n{}\n",
            row(1, "kendi")
        )
    };
    let mem = |record: Option<&str>, file_cwd: &str| Mem {
        files: HashMap::from([
            ("/p/from-pid.jsonl".to_string(), own(file_cwd).into_bytes()),
            ("/p/other.jsonl".to_string(), row(9, "baska").into_bytes()),
        ]),
        record: record.map(String::from),
        ..Default::default()
    };
    let read = |m: &Mem, sid, pid| {
        with(m, |l| {
            (
                l.live_or_spawn_model("claude", "/w", sid, "spawn", pid),
                l.live_or_spawn_effort("claude", "/w", sid, "spawn", pid),
            )
        })
    };
    let pair = |m: &str, e: &str| (m.to_string(), e.to_string());
    let spawn = pair("spawn", "spawn");
    let good = mem(None, "/w");
    assert_eq!(read(&good, None, Some(42)), pair("kendi", "high"));
    assert_eq!(read(&good, Some(""), Some(42)), pair("kendi", "high"));
    assert_eq!(read(&good, Some("other"), Some(42)), pair("baska", "high"));
    assert_eq!(read(&good, Some("missing"), Some(42)), spawn);
    assert_eq!(read(&good, None, None), spawn);
    assert_eq!(read(&good, None, Some(7)), spawn);
    assert_eq!(read(&mem(None, "/baska"), None, Some(42)), spawn);
    for record in [
        r#"{"pid":43,"sessionId":"from-pid","procStart":"777"}"#,
        r#"{"pid":42,"sessionId":"from-pid","procStart":"1"}"#,
        r#"{"pid":42,"sessionId":"from-pid"}"#,
        r#"{"pid":42,"sessionId":"from-pid","procStart":"777","cwd":"/baska"}"#,
        r#"{"pid":42,"sessionId":"missing","procStart":"777"}"#,
        r#"{"pid":42,"sessionId":"../p/from-pid","procStart":"777"}"#,
    ] {
        assert_eq!(
            read(&mem(Some(record), "/w"), None, Some(42)),
            spawn,
            "{record}"
        );
    }
    let same = r#"{"pid":42,"sessionId":"from-pid","procStart":"777","cwd":"/w/"}"#;
    assert_eq!(
        read(&mem(Some(same), "/w"), None, Some(42)),
        pair("kendi", "high")
    );
}

/// Effort yalnız son yanıt satırıyla AYNI modele ait satırlardan; model değiştiyse "bilinmiyor".
#[test]
fn effort_never_outlives_its_model() {
    let turn = |model: &str, effort: &str| {
        format!(r#"{{"type":"assistant","message":{{"model":"{model}"}},"effort":"{effort}"}}"#)
    };
    let bare = |model: &str| format!(r#"{{"type":"assistant","message":{{"model":"{model}"}}}}"#);
    let effort = |rows: &[String]| {
        let mem = one(rows.join("\n"));
        with(&mem, |l| l.last_assistant_effort("/p/s.jsonl", None))
    };
    let max = Some("max".to_string());
    assert_eq!(effort(&[turn("a", "max"), bare("b")]), None);
    assert_eq!(
        effort(&[turn("b", "low"), turn("a", "max"), bare("a")]),
        max
    );
    assert_eq!(
        effort(&[turn("a", "max"), turn("b", "low"), bare("a")]),
        None
    );
    let skipped = [
        r#"{"type":"assistant","effort":"low"}"#.to_string(),
        turn("<synthetic>", "low"),
        turn("b", "low").replacen('{', r#"{"isSidechain":true,"#, 1),
        turn("", "low"),
    ];
    let mut rows = vec![turn("a", "max")];
    rows.extend(skipped);
    assert_eq!(effort(&rows), max);
    assert_eq!(
        effort(&[r#"{"type":"assistant","effort":"low"}"#.into()]),
        None
    );
    // pencere büyürken de aynı kural
    let pad = format!(r#"{{"type":"user","pad":"{}"}}"#, "x".repeat(1000));
    let far = |last: String| {
        let mut rows = vec![turn("a", "max")];
        rows.extend(vec![pad.clone(); 100]);
        rows.push(last);
        effort(&rows)
    };
    assert_eq!(far(bare("b")), None);
    assert_eq!(far(bare("a")), max);
}

#[test]
fn token_counts_beyond_i128_saturate_instead_of_wrapping() {
    let huge = format!("1{}", "0".repeat(60));
    let request = |a: &str, b: &str| {
        let line = format!(
            r#"{{"type":"assistant","timestamp":"2027-01-15T08:00:00Z","message":{{"model":"m","usage":{{"input_tokens":{a},"cache_read_input_tokens":{b}}}}}}}"#
        );
        with(&one(line), |l| l.last_real_request_epoch("/p/s.jsonl"))
    };
    // iki dev sayaç sarmadan pozitif kalır
    assert_eq!(request(&huge, &huge), Some(1_800_000_000.0));
    // birbirini götüren dev sayaçlar doygun toplamda negatife düşer: istek sayılmaz (Python da 0 ile saymaz)
    assert_eq!(request(&huge, &format!("-{huge}")), None);
}
