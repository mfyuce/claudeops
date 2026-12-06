//! `cops usage` (CLI-1): oturum başına kümülatif token harcaması, YALNIZ varsayılan kip (Python `commands/usage.py` `run`,
//! `--day`/`--account` Python'da kalır). Tarama `cops-procscan`, toplamlar `cops_procscan::usage` (session_usage.py paritesi).
//!
//! Python'a devir (hiçbir şey yazılmaz): tanınmayan/belirsiz argüman biçimi; claude oturumunda `sid` yok (Python cwd'deki en yeni
//! transkripte tahminle düşer, Rust düşmez); `--json`da birden çok model ailesi (Python aile sırası dosyadaki ilk görünüş,
//! Rust'ta sıralı) ve şüpheli tarama ([`crate::list::delegate_reason`]).

use cops_procscan::usage::{fmt_tokens, Usage};
use cops_procscan::Session;

/// Ayrıştırılmış argümanlar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageArgs {
    pub names: Vec<String>,
    pub json: bool,
    pub top: i64,
}

/// Python `split_names`: virgülle ayır, kırp, boşu ve tekrarı at.
fn split_names(items: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for it in items {
        for n in it.split(',') {
            let n = n.trim();
            if !n.is_empty() && !out.iter().any(|o| o == n) {
                out.push(n.to_string());
            }
        }
    }
    out
}

/// `None` = Python'a (yardım, hata, `--day`/`--account`, kısaltma, `--top=5`, ayrı konumsal bloklar ...).
pub fn parse(args: &[String]) -> Option<UsageArgs> {
    let (mut json, mut top) = (false, 15i64);
    let mut raw: Vec<String> = Vec::new();
    // konumsallar TEK bitişik blok olmalı (argparse `*` araya giren seçenekten sonra yeni konumsalı kabul etmez)
    let (mut block_closed, mut i) = (false, 0);
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--json" => {
                json = true;
                block_closed = !raw.is_empty() || block_closed;
            }
            "--top" => {
                let v = args.get(i + 1)?;
                let digits = v.strip_prefix('-').unwrap_or(v);
                if digits.is_empty()
                    || digits.len() > 9
                    || !digits.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                top = v.parse().ok()?;
                block_closed = !raw.is_empty() || block_closed;
                i += 1;
            }
            _ if a.starts_with('-') || a.is_empty() => return None,
            _ => {
                if block_closed {
                    return None;
                }
                raw.push(a.to_string());
            }
        }
        i += 1;
    }
    Some(UsageArgs {
        names: split_names(&raw),
        json,
        top,
    })
}

fn weight(u: &Usage) -> u64 {
    let (m, s) = (&u.main, &u.subagents.totals);
    [
        m.input,
        m.output,
        m.cache_write,
        m.cache_read,
        s.input,
        s.output,
        s.cache_write,
        s.cache_read,
    ]
    .iter()
    .fold(0u64, |a, b| a.saturating_add(*b))
}

fn render(rows: &[(String, Usage)]) -> String {
    let head = format!(
        "{:<18}{:>9}{:>9}{:>9}{:>9}{:>7}{:>5}{:>15}{:>9}",
        "AD", "IN", "OUT", "CW", "CR", "TUR", "ALT", "ALT-IN+OUT+CW", "ALT-CR"
    );
    let mut out = vec![head.clone(), "-".repeat(head.chars().count())];
    for (name, u) in rows {
        let (m, s) = (&u.main, &u.subagents);
        let short: String = name.chars().take(17).collect();
        let sub_total = s.totals.input + s.totals.output + s.totals.cache_write;
        out.push(format!(
            "{:<18}{:>9}{:>9}{:>9}{:>9}{:>7}{:>5}{:>15}{:>9}",
            short,
            fmt_tokens(m.input),
            fmt_tokens(m.output),
            fmt_tokens(m.cache_write),
            fmt_tokens(m.cache_read),
            m.turns,
            s.n,
            fmt_tokens(sub_total),
            fmt_tokens(s.totals.cache_read)
        ));
    }
    format!(
        "{}\n\n  {} oturum (yalnız claude; diğer CLI'ların kullanımı bilinmiyor)\n",
        out.join("\n"),
        rows.len()
    )
}

/// Python `json.dumps(indent=2)` ile aynı düzen, anahtar sırası KORUNUR (serde_json bu derlemede sıralıdır).
fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn totals_lines(t: &cops_procscan::usage::Totals, ind: &str, n: Option<u64>) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(n) = n {
        v.push(format!("{ind}\"n\": {n}"));
    }
    v.push(format!("{ind}\"in\": {}", t.input));
    v.push(format!("{ind}\"out\": {}", t.output));
    v.push(format!("{ind}\"cache_write\": {}", t.cache_write));
    v.push(format!("{ind}\"cache_read\": {}", t.cache_read));
    v.push(format!("{ind}\"turns\": {}", t.turns));
    v
}

/// Python `usage_for_path` sözlüğü, iç içelik düzeyi 1 (`    ` girinti). Birden çok aile: `None` (sıra Rust'ta farklı).
fn usage_json(u: &Usage) -> Option<String> {
    if u.by_family.len() > 1 {
        return None;
    }
    let mut lines = totals_lines(&u.main, "    ", None);
    lines.push(format!(
        "    \"subagents\": {{\n{}\n    }}",
        totals_lines(&u.subagents.totals, "      ", Some(u.subagents.n)).join(",\n")
    ));
    let fams = match u.by_family.iter().next() {
        None => "{}".to_string(),
        Some((k, t)) => format!(
            "{{\n      {}: {{\n{}\n      }}\n    }}",
            jstr(k),
            totals_lines(t, "        ", None).join(",\n")
        ),
    };
    lines.push(format!("    \"by_family\": {fams}"));
    Some(format!("{{\n{}\n  }}", lines.join(",\n")))
}

/// Karar: `Ok(metin)` ya da `Err(())` = Python'a devret.
///
/// `sessions`: tarama sonucu (tümü); `load(oturum)`: transkript yolu çözülmüş toplam (`None` = transkript yok/okunamadı).
pub fn run(
    args: &UsageArgs,
    sessions: &[Session],
    mut load: impl FnMut(&Session) -> Option<Usage>,
) -> Result<String, &'static str> {
    let mut rows: Vec<(String, Usage)> = Vec::new();
    for s in sessions {
        if s.cli != "claude" || (!args.names.is_empty() && !args.names.contains(&s.name)) {
            continue;
        }
        if s.sid.is_none() {
            return Err("claude oturumunda sid yok (Python transkripti tahmin eder)");
        }
        if let Some(u) = load(s) {
            rows.push((s.name.clone(), u));
        }
    }
    // Python `sorted(key=-weight)`: kararlı
    rows.sort_by_key(|r| std::cmp::Reverse(weight(&r.1)));
    if args.names.is_empty() {
        rows.truncate(usize::try_from(args.top.max(1)).unwrap_or(1));
    }
    if !args.json {
        return Ok(render(&rows));
    }
    // `{ad: kullanım}`: yinelenen ad ilk konumunu korur, değeri sonraki ezer
    let mut obj: Vec<(String, String)> = Vec::new();
    for (name, u) in &rows {
        let v = usage_json(u).ok_or("birden çok model ailesi (aile sırası farklı)")?;
        match obj.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = v,
            None => obj.push((name.clone(), v)),
        }
    }
    if obj.is_empty() {
        return Ok("{}\n".into());
    }
    let body: Vec<String> = obj
        .iter()
        .map(|(k, v)| format!("  {}: {v}", jstr(k)))
        .collect();
    Ok(format!("{{\n{}\n}}\n", body.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_procscan::usage::{Subagents, Totals};

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parsing_accepts_only_known_forms() {
        let p = parse(&a(&["x,y", "z", "--json", "--top", "3"])).unwrap();
        assert_eq!(
            p,
            UsageArgs {
                names: a(&["x", "y", "z"]),
                json: true,
                top: 3
            }
        );
        assert_eq!(parse(&a(&[])).unwrap().top, 15);
        assert_eq!(parse(&a(&["--top", "-4"])).unwrap().top, -4);
        for bad in [
            &["-h"][..],
            &["--day"],
            &["--account"],
            &["--top"],
            &["--top", "x"],
            &["--top=3"],
            &["--js"],
            &["--", "a"],
            &["a", "--json", "b"],
            &["--top", "+3"],
            &["--top", "1_0"],
        ] {
            assert_eq!(parse(&a(bad)), None, "{bad:?}");
        }
        // konumsal bloktan sonra seçenek serbest
        assert!(parse(&a(&["a", "--json"])).is_some());
        assert!(parse(&a(&["--json", "a", "b"])).is_some());
    }

    fn usage(inp: u64, sub_in: u64) -> Usage {
        Usage {
            main: Totals {
                input: inp,
                output: 2,
                cache_write: 3,
                cache_read: 4,
                turns: 5,
            },
            subagents: Subagents {
                n: 1,
                totals: Totals {
                    input: sub_in,
                    ..Default::default()
                },
            },
            ..Default::default()
        }
    }

    fn sess(name: &str, cli: &str, sid: Option<&str>) -> Session {
        Session {
            name: name.into(),
            cli: cli.into(),
            sid: sid.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn sorted_by_weight_filtered_to_claude_and_topped() {
        let ss = [
            sess("light", "claude", Some("1")),
            sess("heavy", "claude", Some("2")),
            sess("codex1", "codex", Some("3")),
            sess("mid", "claude", Some("4")),
        ];
        let load = |s: &Session| {
            Some(match s.name.as_str() {
                "heavy" => usage(5000, 0),
                "mid" => usage(100, 1500),
                _ => usage(1, 0),
            })
        };
        let args = UsageArgs {
            names: vec![],
            json: false,
            top: 2,
        };
        let t = run(&args, &ss, load).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        assert!(lines[2].starts_with("heavy"), "{t}");
        assert!(lines[3].starts_with("mid"), "{t}");
        assert!(t.contains("\n\n  2 oturum (yalnız claude"), "{t}");
        // isim verilince --top uygulanmaz
        let args = UsageArgs {
            names: a(&["light", "heavy"]),
            json: false,
            top: 1,
        };
        assert!(run(&args, &ss, load).unwrap().contains("2 oturum"));
    }

    #[test]
    fn doubts_are_delegated() {
        let args = UsageArgs {
            names: vec![],
            json: false,
            top: 15,
        };
        assert!(run(&args, &[sess("x", "claude", None)], |_| None).is_err());
        // claude olmayan sid'siz oturum önemsiz
        assert!(run(&args, &[sess("x", "codex", None)], |_| None).is_ok());
        let mut u = usage(1, 0);
        u.by_family.insert("opus", Totals::default());
        u.by_family.insert("sonnet", Totals::default());
        let j = UsageArgs {
            names: vec![],
            json: true,
            top: 15,
        };
        assert!(run(&j, &[sess("x", "claude", Some("s"))], |_| Some(u.clone())).is_err());
        assert!(run(&args, &[sess("x", "claude", Some("s"))], |_| Some(
            u.clone()
        ))
        .is_ok());
    }

    #[test]
    fn json_matches_python_layout() {
        let j = UsageArgs {
            names: vec![],
            json: true,
            top: 15,
        };
        let t = run(&j, &[sess("a", "claude", Some("s"))], |_| Some(usage(1, 7))).unwrap();
        assert!(
            t.starts_with("{\n  \"a\": {\n    \"in\": 1,\n    \"out\": 2,"),
            "{t}"
        );
        assert!(
            t.contains("\"subagents\": {\n      \"n\": 1,\n      \"in\": 7,"),
            "{t}"
        );
        assert!(t.trim_end().ends_with("\"by_family\": {}\n  }\n}"), "{t}");
        assert_eq!(run(&j, &[], |_| None).unwrap(), "{}\n");
    }
}
