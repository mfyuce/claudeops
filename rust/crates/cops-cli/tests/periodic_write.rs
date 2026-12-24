//! `periodic add|set|rm` (CLI-2 dilim C, YAZAN) ↔ Python `py/cops periodic`: iki ayrı yalıtık dünyada (önce Python, sonra Rust)
//! stdout/stderr/çıkış kodu VE `periodic.json` baytları eşit; dosya izni 0600. Rust'un bildiği biçimlerde `COPS_PY` geçersiz
//! (devir olsaydı kırılırdı); devredilen biçimlerde `COPS_PY` gerçek.
mod common;
use common::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Output;

fn rust_only(sb: &Sandbox, args: &[&str]) -> Output {
    sb.cmd(&bin())
        .env("COPS_PY", "/nonexistent/cops-py")
        .args(args)
        .output()
        .unwrap()
}

fn file(sb: &Sandbox) -> Option<Vec<u8>> {
    std::fs::read(sb.state().join("periodic.json")).ok()
}

/// Her adım iki dünyada; `strict` = Rust Python'suz işler.
fn chain(init: Option<&str>, steps: &[&[&str]], strict: bool) {
    let (a, b) = (Sandbox::new(), Sandbox::new());
    for sb in [&a, &b] {
        if let Some(t) = init {
            std::fs::write(sb.state().join("periodic.json"), t).unwrap();
        }
    }
    for st in steps {
        let mut args = vec!["periodic"];
        args.extend_from_slice(st);
        let p = a.run(&py_cops(), &args);
        let r = if strict {
            rust_only(&b, &args)
        } else {
            b.run(&bin(), &args)
        };
        same(&p, &r, &format!("{st:?}"));
        assert_eq!(file(&a), file(&b), "periodic.json bayt: {st:?}");
        if file(&b).is_some() {
            let m = std::fs::metadata(b.state().join("periodic.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(m, 0o600, "izin {st:?}");
        }
    }
}

#[test]
fn add_set_rm_chain_strict() {
    chain(
        None,
        &[
            &["add", "yedek", "command=du -sh x", "schedule=0 9 * * *"],
            &[
                "add",
                "ozet",
                "command=echo",
                "prompt=Dünkü özet",
                "cwd=~/w",
                "interval_hours=6",
            ],
            &[
                "add",
                "yarim",
                "command=ls",
                "interval_hours=1.5",
                "timeout_s=30",
            ],
            &["add", "yedek", "command=x"],
            &["add", "chat_backup", "command=x"],
            &["add", "A", "command=x"],
            &["add", "x", "command=x"],
            &["add", "bos"],
            &["add", "bos2", "--kind", "prompt"],
            &["add", "bos3", "command=   "],
            &["add", "bil", "command=x", "yok=1"],
            &["add", "bil2", "command=x", "yok=1", "daha=2"],
            &["add", "eksik", "command"],
            &["add", "neg", "command=x", "interval_hours=-3"],
            &["add", "sifir", "command=x", "timeout_s=0"],
            &["add", "kind2", "command=x", "kind=prompt"],
            &["add", "dup", "command=x", "command=y", "name=Ad"],
            &["add", "enab", "command=x", "enabled=on"],
            &["set", "yedek", "enabled=on"],
            &[
                "set",
                "yedek",
                "enabled=on",
                "interval_hours=2",
                "schedule=",
            ],
            &[
                "set",
                "ozet",
                "interval_hours=2.5",
                "cli=claude",
                "effort=high",
            ],
            &["set", "yedek", "interval_hours=0"],
            &["set", "yedek", "interval_hours=-1"],
            &["set", "yedek", "timeout_s=007"],
            &["set", "yedek", "yok=1"],
            &["set", "yok_is", "enabled=on"],
            &["set", "yedek", "enabled"],
            &["set", "chat_backup", "enabled=on", "schedule=30 3 * * *"],
            &["set", "chat_backup", "max_file_mb=60", "retry_hours=2"],
            &["set", "chat_backup", "max_file_mb=200"],
            &["set", "chat_backup", "remote_tgz_keep=3"],
            &["set", "chat_backup", "remote_tgz_keep=2.5"],
            &["set", "chat_backup", "schedule=bozuk cron"],
            &["set", "chat_backup", "schedule="],
            &["set", "orphan_watch", "enabled=off"],
            &["rm", "yedek"],
            &["rm", "yedek"],
            &["rm", "chat_backup"],
            &["rm", "olmayan"],
            &["rm", "ozet"],
            &["rm", "yarim"],
            &["rm", "kind2"],
        ],
        true,
    );
}

#[test]
fn existing_file_variants_strict() {
    for init in [
        r#"{"jobs":{"host_probe":{"interval_hours":1}},"custom":{"eski":{"kind":"command","command":"ls"}},"diger":[1,2]}"#,
        "{}",
        r#"{"custom":{"Bad":{"command":"x"},"ok":{"command":"x","bilinmeyen":1}}}"#,
    ] {
        chain(
            Some(init),
            &[
                &["add", "yeni", "command=echo hi"],
                &["set", "yeni", "enabled=on"],
                &["set", "host_probe", "interval_hours=3"],
                &["rm", "yeni"],
                &["rm", "eski"],
            ],
            true,
        );
    }
}

#[test]
fn delegated_forms_match_python() {
    // Rust'un kesin bilmediği / Python'a devrettiği biçimler: sonuç yine bayt eşit (devir Python'u koşar).
    chain(
        None,
        &[
            &["add", "j1", "command=x", "interval_hours=1e3"],
            &["add", "j2", "command=x", "interval_hours= 5 "],
            &["add", "j3", "command=x", "interval_hours=abc"],
            &["add", "j4", "command=x", "interval_hours=5."],
            &[
                "add",
                "j5",
                "command=x",
                "interval_hours=99999999999999999999",
            ],
            &["add", "j6", "command=[\"ls\",\"-l\"]"],
            &["add", "j7", "command={\"a\":1}"],
            &["add", "j8", "command=[1,"],
            &["add", "j9", "command=[NaN]"],
            &["add", "j10", "command=[1e999]"],
            &["add", "j11", "command=[\"\\ud800\"]"],
            &["add", "j12", "--kind=prompt", "prompt=x"],
            &["add", "j13", "command=x", "--kind", "prompt"],
            &["add", "j14", "--kind", "bogus"],
            &["add", "j15", "prompt=Soru", "--kind", "prompt"],
            &["add", "j16", "--kind", "prompt", "prompt=Soru"],
            &["add", "-x"],
            &["set", "j1", "-x=1"],
            &["set", "j1"],
            &["rm"],
            &["rm", "a", "b"],
            &["ru", "j1"],
            &["run", "nope"],
            &["-h"],
        ],
        false,
    );
}

/// Bozuk/okunamayan ayar: ne Rust ne Python üstüne yazar (hata metnini Python verir; metin dizin yolu içerdiğinden bayt karşılaştırılmaz).
#[test]
fn broken_config_is_refused_and_kept() {
    for init in ["{bozuk", "[1]", "", r#"{"custom":"x","jobs":5}"#] {
        let sb = Sandbox::new();
        let f = sb.state().join("periodic.json");
        std::fs::write(&f, init).unwrap();
        for args in [
            &["periodic", "add", "yeni", "command=x"][..],
            &["periodic", "rm", "yeni"],
            &["periodic", "set", "chat_backup", "enabled=on"],
            &["periodic"],
        ] {
            let o = sb.run(&bin(), args);
            assert_eq!(o.status.code(), Some(1), "{init:?} {args:?} {o:?}");
            assert!(
                String::from_utf8_lossy(&o.stdout).starts_with("hata: periyodik iş ayarı"),
                "{init:?} {args:?} {o:?}"
            );
            assert_eq!(std::fs::read_to_string(&f).unwrap(), init, "{args:?}");
        }
    }
}

#[test]
fn owned_job_set_is_delegated() {
    let (a, b) = (Sandbox::new(), Sandbox::new());
    // Rust devir kaydı: yalnız Rust'ın yazdığı periodic.db (dünya B); Python tarafı dosyayı kendi yolundan yazar.
    std::fs::write(b.state().join("front_periodic_exec"), "").unwrap();
    let h = b.run(&bin(), ["periodic", "handover", "orphan_watch"]);
    assert_eq!(h.status.code(), Some(0), "{h:?}");
    // Sahipli dünyada `set` Rust'ta yapılmaz: COPS_PY geçersizken devir başarısız olur (Rust dosyaya yazmadan devretti).
    let before = file(&b);
    let r = rust_only(&b, &["periodic", "set", "orphan_watch", "enabled=on"]);
    assert_ne!(r.status.code(), Some(0));
    assert_eq!(file(&b), before, "devredilen yolda dosyaya dokunulmadı");
    let _ = a;
}

#[test]
fn concurrent_with_python_loses_nothing() {
    let sb = Sandbox::new();
    let n = 10;
    std::thread::scope(|s| {
        s.spawn(|| {
            for i in 0..n {
                let o = sb.run(
                    &py_cops(),
                    ["periodic", "add", &format!("py{i}"), "command=ls"],
                );
                assert_eq!(o.status.code(), Some(0), "{o:?}");
            }
        });
        s.spawn(|| {
            for i in 0..n {
                let o = rust_only(&sb, &["periodic", "add", &format!("rs{i}"), "command=ls"]);
                assert_eq!(o.status.code(), Some(0), "{o:?}");
            }
        });
        s.spawn(|| {
            for i in 0..n {
                let o = rust_only(&sb, &["periodic", "add", &format!("rt{i}"), "command=ls"]);
                assert_eq!(o.status.code(), Some(0), "{o:?}");
            }
        });
    });
    let txt = String::from_utf8(file(&sb).unwrap()).unwrap();
    for pre in ["py", "rs", "rt"] {
        for i in 0..n {
            assert!(
                txt.contains(&format!("\"{pre}{i}\"")),
                "kayıp: {pre}{i}\n{txt}"
            );
        }
    }
    // Python ile eşzamanlı sil: hepsi gider.
    std::thread::scope(|s| {
        s.spawn(|| {
            for i in 0..n {
                sb.run(&py_cops(), ["periodic", "rm", &format!("py{i}")]);
            }
        });
        s.spawn(|| {
            for i in 0..n {
                rust_only(&sb, &["periodic", "rm", &format!("rs{i}")]);
            }
        });
    });
    let txt = String::from_utf8(file(&sb).unwrap()).unwrap();
    assert!(!txt.contains("\"py") && !txt.contains("\"rs"), "{txt}");
    assert!(txt.contains("\"rt9\""), "{txt}");
}

#[test]
fn json_values_match_python() {
    chain(
        None,
        &[
            &[
                "set",
                "chat_backup",
                "remote_pull={\"node_b\":\"shell_node_b\",\"u\":\"é\"}",
            ],
            &["set", "chat_backup", "remote_pull={}"],
            &["set", "chat_backup", "enabled=on", "schedule=[]"],
        ],
        true,
    );
    // `str(liste)` Fail::Pass: Python'a devir, sonuç yine bayt eşit.
    chain(
        None,
        &[
            &["add", "jj", "command=[\"ls\",\"-l\"]"],
            &[
                "add",
                "jk",
                "command={\"a\":1.5,\"b\":[true,null]}",
                "command=x",
            ],
        ],
        false,
    );
}
