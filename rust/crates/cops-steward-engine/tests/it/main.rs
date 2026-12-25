//! `cops-steward-engine` entegrasyon testlerinin TEK ikilisi (link süresi ve disk). Yeni test dosyası: `tests/it/` altına koy ve
//! aşağıya `mod` satırı ekle (eklenmeyen dosya DERLENMEZ, testleri sessizce koşmaz).
//!
//! Bütün testler aynı süreçte, iş parçacıklarında koşar. Süreç geneli durum (ortam değişkeni, `OnceLock`, tekilleştirme/geri çekilme
//! tabloları) kullanan test ilk iş [`in_own_process`] çağırır.

use std::process::Command;

mod advance_remote_parity;
mod apply_parity;
mod audit_parity;
mod brain_ctl_wired_e2e;
mod brain_isolated_e2e;
mod brain_name_invalid;
mod brainlife_parity;
mod brainopts_parity;
mod brainws_parity;
mod callers_parity;
mod cardjob_parity;
mod compare;
mod delivery_memory;
mod delivery_parity;
mod directive_in_parity;
mod directive_in_units;
mod directive_parity;
mod engine;
mod gate_parity;
mod golden;
mod handover_isolated_e2e;
mod httpface;
mod ideaexport_parity;
mod job_gate_parity;
mod jobpoll_parity;
mod kick_parity;
mod live;
mod live_wire_e2e;
mod localsess_parity;
mod mcpsteward_parity;
mod ntfy_parity;
mod persist_parity;
mod preserve;
mod qa_in_parity;
mod qa_in_units;
mod qalog_parity;
mod qdetail_parity;
mod quota_fail_parity;
mod quota_parity;
mod realfx_parity;
mod realports_handover;
mod realports_misc;
mod realports_ops;
mod realports_parity;
mod realports_qhost;
mod realports_quota_parity;
mod realports_sess;
mod realports_wire;
mod remote_facts_parity;
mod remotectx_parity;
mod remotedoc_parity;
mod remotesess_parity;
mod send_parity;
mod sessact_parity;
mod shadow;
mod sidebind;
mod state_parity;
mod stewardd_args;
mod storewrite_parity;
mod tbd_fmt_sync;
mod tickloop;
mod tickpost_parity;
mod tickprep_parity;
mod tickside_parity;
mod tickside_proc;
mod ticktail_parity;
mod tododoc_parity;
mod todofs;
mod tourctx;
mod tourrun_parity;
mod varaka_http;
mod varaka_https;
mod wire_py_parity;
mod wire_sess_isolated_e2e;
mod wiredata_parity;

/// Golden dosyalar `TZ=UTC` ister; `main`den ÖNCE bir kez kurulur (paralel testlerde `getenv`/`setenv` yarışı ve sıraya bağlı
/// yerel saat olmasın). `callers_parity::tz_child` çocuğu `TZ`yi ebeveynden alır, ona dokunulmaz.
#[used]
#[link_section = ".init_array"]
static TZ_UTC: extern "C" fn() = {
    extern "C" fn set() {
        // SAFETY: `main`den önce, tek iş parçacığı.
        unsafe {
            if libc::getenv(c"CALLERS_TZ_VECTORS".as_ptr()).is_null() {
                libc::setenv(c"TZ".as_ptr(), c"UTC".as_ptr(), 1);
            }
        }
    }
    set
};

/// Testi, eskiden kendi ikilisinde olduğu gibi, AYRI süreçte koşturur. `true` = bu süreç o çocuk: gövdeyi koş.
/// `false` = çocuk koştu ve geçti: hemen dön.
fn in_own_process() -> bool {
    const MARK: &str = "STEWARD_IT_OWN_PROCESS";
    // libtest iş parçacığına testin tam adını verir
    let name = std::thread::current().name().expect("test adı").to_string();
    if std::env::var(MARK).is_ok_and(|v| v == name) {
        return true;
    }
    let o = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--test-threads=1"])
        .env(MARK, &name)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && out.contains("test result: ok. 1 passed"),
        "{name} (ayri surec): {out}\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    false
}
