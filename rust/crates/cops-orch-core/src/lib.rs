//! `py/claudeops/orchestration.py` saf çekirdeği: protokol işaretleri, istem kurucuları, `parse_verdict`/`parse_brief`,
//! `normalize_verdict`, `resolve_outcome`. tmux/HTTP/iş parçacığı yok. Bağ yok, kimse çağırmıyor.

use cops_state::pycompat::{is_space, prefix_chars, strip};
use cops_state::{Json, Map};
use pyfold::{casefold, splitlines};

mod pyfold;

pub const VERDICT_MARKER: &str = "COPS-VERDICT:";
pub const END_MARKER: &str = "COPS-END";
pub const BRIEF_END_MARKER: &str = "COPS-BRIEF-END";
const STRIP_PREFIXES: [&str; 6] = ["the ", "sonuç:", "sonuc:", "answer:", "cevap:", "verdict:"];
const MAX_VERDICT_CHARS: usize = 200;

pub fn verdict_contract() -> String {
    format!("Finish your reply with these two lines, exactly:\n{VERDICT_MARKER} <your answer in one line, max {MAX_VERDICT_CHARS} chars>\n{END_MARKER}")
}

pub fn brief_contract() -> String {
    format!("Finish your reply with a line containing exactly: {BRIEF_END_MARKER}")
}

fn hint_block(hint: &str) -> String {
    let h = strip(hint);
    if h.is_empty() {
        String::new()
    } else {
        format!("\n\nVerdict format hint: {h}")
    }
}

pub fn build_worker_prompt(task: &str, verdict_hint: &str) -> String {
    format!(
        "{}{}\n\n{}",
        strip(task),
        hint_block(verdict_hint),
        verdict_contract()
    )
}

pub fn build_brief_prompt(task: &str) -> String {
    format!(
        "{}\n\nYou are the controller for a team task (the text above). Write a complete, clear brief for the workers who will actually do the task — add any context/clarification they would need, keep the original intent, resolve ambiguity if you can. Do not solve the task yourself, just write the brief they will receive verbatim.\n\n{}",
        strip(task),
        brief_contract()
    )
}

pub fn parse_brief(reply: &str) -> Option<String> {
    if reply.is_empty() || !reply.contains(BRIEF_END_MARKER) {
        return None;
    }
    let brief = strip(reply.split(BRIEF_END_MARKER).next().unwrap_or(""));
    (!brief.is_empty()).then(|| brief.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
    pub seq: i64,
    pub kind: String,
    pub role: String,
    pub host: String,
    pub name: String,
    pub cli: String,
    pub created_at: f64,
    pub status: String,
    pub verdict: String,
    pub verdict_key: String,
    pub text: String,
    pub elapsed: f64,
}

impl RunResult {
    /// `dataclasses.asdict` sırası.
    pub fn to_json(&self) -> Json {
        let mut m = Map::new();
        m.insert("seq".into(), Json::from(self.seq));
        for (k, v) in [
            ("kind", &self.kind),
            ("role", &self.role),
            ("host", &self.host),
            ("name", &self.name),
            ("cli", &self.cli),
        ] {
            m.insert(k.into(), Json::from(v.as_str()));
        }
        m.insert("created_at".into(), Json::Float(self.created_at));
        for (k, v) in [
            ("status", &self.status),
            ("verdict", &self.verdict),
            ("verdict_key", &self.verdict_key),
            ("text", &self.text),
        ] {
            m.insert(k.into(), Json::from(v.as_str()));
        }
        m.insert("elapsed".into(), Json::Float(self.elapsed));
        Json::Object(m)
    }
}

pub fn format_worker_bundle(results: &[RunResult]) -> String {
    results
        .iter()
        .map(|r| {
            if r.status == "ok" {
                format!("- {} ({}): {}", r.name, r.cli, strip(&r.text))
            } else {
                format!("- {} ({}): [{}]", r.name, r.cli, r.status)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn build_decider_prompt(task: &str, verdict_hint: &str, worker_bundle: &str) -> String {
    format!(
        "You are the decider for a team task. Task given to the workers:\n{}{}\n\nWorker answers:\n{}\n\nRead them and decide the single best final answer.\n\n{}",
        strip(task),
        hint_block(verdict_hint),
        worker_bundle,
        verdict_contract()
    )
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tally {
    pub verdict_key: String,
    pub votes: usize,
    pub voters: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    pub method: String,
    pub final_: String,
    /// `{host, name, cli}`.
    pub by: Option<(String, String, String)>,
    pub tally: Vec<Tally>,
    /// `{name, status}`.
    pub abstained: Vec<(String, String)>,
    pub note: String,
}

impl Outcome {
    /// `dataclasses.asdict` sırası: method, final, by, tally, abstained, note.
    pub fn to_json(&self) -> Json {
        let mut m = Map::new();
        m.insert("method".into(), Json::from(self.method.as_str()));
        m.insert("final".into(), Json::from(self.final_.as_str()));
        m.insert(
            "by".into(),
            match &self.by {
                None => Json::Null,
                Some((h, n, c)) => {
                    let mut b = Map::new();
                    b.insert("host".into(), Json::from(h.as_str()));
                    b.insert("name".into(), Json::from(n.as_str()));
                    b.insert("cli".into(), Json::from(c.as_str()));
                    Json::Object(b)
                }
            },
        );
        m.insert(
            "tally".into(),
            Json::Array(
                self.tally
                    .iter()
                    .map(|t| {
                        let mut o = Map::new();
                        o.insert("verdict_key".into(), Json::from(t.verdict_key.as_str()));
                        o.insert("votes".into(), Json::from(t.votes as i64));
                        o.insert(
                            "voters".into(),
                            Json::Array(t.voters.iter().map(|v| Json::from(v.as_str())).collect()),
                        );
                        Json::Object(o)
                    })
                    .collect(),
            ),
        );
        m.insert(
            "abstained".into(),
            Json::Array(
                self.abstained
                    .iter()
                    .map(|(n, s)| {
                        let mut o = Map::new();
                        o.insert("name".into(), Json::from(n.as_str()));
                        o.insert("status".into(), Json::from(s.as_str()));
                        Json::Object(o)
                    })
                    .collect(),
            ),
        );
        m.insert("note".into(), Json::from(self.note.as_str()));
        Json::Object(m)
    }
}

pub fn build_handoff_message(task: &str, outcome: &Outcome) -> String {
    let mut lines = vec![
        format!("Team task finished. Task: {}", strip(task)),
        format!("Outcome: {}", outcome.method),
    ];
    if !outcome.final_.is_empty() {
        lines.push(format!("Final answer: {}", outcome.final_));
    }
    if !outcome.note.is_empty() {
        lines.push(outcome.note.clone());
    }
    lines.join("\n")
}

/// `re.compile(re.escape(VERDICT_MARKER) + r"\s*(.*)").match(line)`: satır başında işaret, sonra `\s*`, kalan.
fn verdict_line(line: &str) -> Option<&str> {
    let rest = line.strip_prefix(VERDICT_MARKER)?;
    Some(rest.trim_start_matches(is_space))
}

pub fn parse_verdict(reply: &str) -> Option<String> {
    if reply.is_empty() || !reply.contains(END_MARKER) || !reply.contains(VERDICT_MARKER) {
        return None;
    }
    let mut verdict: Option<&str> = None;
    for line in splitlines(reply) {
        if let Some(rest) = verdict_line(strip(line)) {
            verdict = Some(strip(rest));
        }
    }
    verdict.map(|v| prefix_chars(v, MAX_VERDICT_CHARS).to_string())
}

pub fn normalize_verdict(raw: &str) -> String {
    let mut collapsed = String::new();
    let mut in_ws = false;
    for c in strip(raw).chars() {
        if is_space(c) {
            if !in_ws {
                collapsed.push(' ');
            }
            in_ws = true;
        } else {
            collapsed.push(c);
            in_ws = false;
        }
    }
    let folded = casefold(&collapsed);
    let mut s: &str = &folded;
    for p in STRIP_PREFIXES {
        if let Some(rest) = s.strip_prefix(p) {
            s = strip(rest);
            break;
        }
    }
    s.trim_matches([' ', '\t', '"', '\'', '`', '.', ',', ';', ':'])
        .to_string()
}

/// `resolve_outcome`. `has_decider = true` kasıtlı kısa devre (Python no-op dalı).
pub fn resolve_outcome(results: &[RunResult], has_decider: bool) -> Outcome {
    let abstained_of = |responders: &[&RunResult]| -> Vec<(String, String)> {
        results
            .iter()
            // aynı ad başka host'ta ayrı katılımcı
            .filter(|r| {
                !responders
                    .iter()
                    .any(|x| x.host == r.host && x.name == r.name)
            })
            .map(|r| (r.name.clone(), r.status.clone()))
            .collect()
    };
    if has_decider {
        return Outcome {
            method: "decider".into(),
            note: "decider path not implemented in Phase 1".into(),
            abstained: results
                .iter()
                .filter(|r| r.status != "ok")
                .map(|r| (r.name.clone(), r.status.clone()))
                .collect(),
            ..Outcome::default()
        };
    }
    let responders: Vec<&RunResult> = results
        .iter()
        .filter(|r| r.status == "ok" && !r.verdict_key.is_empty())
        .collect();
    let abstained = abstained_of(&responders);
    if responders.is_empty() {
        return Outcome {
            method: "none".into(),
            abstained,
            note: "no worker produced a parseable verdict".into(),
            ..Outcome::default()
        };
    }
    if responders.len() == 1 {
        let r = responders[0];
        return Outcome {
            method: "single_worker".into(),
            final_: r.verdict.clone(),
            by: Some((r.host.clone(), r.name.clone(), r.cli.clone())),
            tally: vec![Tally {
                verdict_key: r.verdict_key.clone(),
                votes: 1,
                voters: vec![r.name.clone()],
            }],
            abstained,
            note: "only one worker responded".into(),
        };
    }
    let mut groups: Vec<(String, Vec<&RunResult>)> = Vec::new();
    for r in &responders {
        match groups.iter_mut().find(|(k, _)| *k == r.verdict_key) {
            Some((_, v)) => v.push(r),
            None => groups.push((r.verdict_key.clone(), vec![r])),
        }
    }
    let mut tally: Vec<Tally> = groups
        .iter()
        .map(|(k, v)| Tally {
            verdict_key: k.clone(),
            votes: v.len(),
            voters: v.iter().map(|x| x.name.clone()).collect(),
        })
        .collect();
    tally.sort_by_key(|t| std::cmp::Reverse(t.votes)); // kararlı, Python `sort(key=-votes)` gibi
    let top_group = &groups
        .iter()
        .find(|(k, _)| *k == tally[0].verdict_key)
        .map(|(_, v)| v)
        .cloned()
        .unwrap_or_default();
    if top_group.len() * 2 > responders.len() {
        let method = if top_group.len() == responders.len() {
            "unanimous"
        } else {
            "majority"
        };
        let abst_note = if abstained.is_empty() {
            String::new()
        } else {
            format!(", {} abstained", abstained.len())
        };
        return Outcome {
            method: method.into(),
            final_: top_group[0].verdict.clone(),
            by: None,
            note: format!(
                "{}/{} worker aynı verdiği verdi{abst_note}",
                top_group.len(),
                responders.len()
            ),
            tally,
            abstained,
        };
    }
    Outcome {
        method: "no_consensus".into(),
        tally,
        abstained,
        note: "no verdict group reached a majority among responders".into(),
        ..Outcome::default()
    }
}
