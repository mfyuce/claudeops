//! Süreç ağacı sorguları: `tmux_backend.py`nin psutil kullanan yarısı, doğrudan `/proc` üzerinden (psutil 5.9
//! davranışıyla: ad 15 karakterde kesilirse argv[0]dan tamamlanır, pid yeniden kullanımı ebeveynlikte elenir).

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::Mutex;

use crate::error::TmuxError;
use crate::runner::{escape_arg, exact_target, Tmux};
use crate::shell::shell_quote;
use crate::text::py_split;

/// Python `_ANCESTOR_WALK_LIMIT`.
pub const ANCESTOR_WALK_LIMIT: usize = 6;

/// Süreç kimliği: pid + başlangıç anı (pid yeniden kullanılırsa an değişir). psutil `create_time` ile aynı değer.
pub type OuterBash = (u32, f64);

#[derive(Debug, Clone)]
struct Stat {
    comm: String,
    ppid: u32,
    /// Açılıştan beri saat tiki.
    start: u64,
}

fn parse_stat(raw: &str) -> Option<Stat> {
    // `pid (comm) state ppid ...`: comm boşluk ve parantez içerebilir, SON `)` ayırır.
    let open = raw.find('(')?;
    let close = raw.rfind(')')?;
    let comm = raw.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = raw.get(close + 1..)?.split_whitespace().collect();
    Some(Stat {
        comm,
        ppid: rest.get(1)?.parse().ok()?,
        start: rest.get(19)?.parse().ok()?,
    })
}

fn stat(pid: u32) -> Option<Stat> {
    let raw = fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat(&String::from_utf8_lossy(&raw))
}

fn split_cmdline(data: &str) -> Vec<String> {
    if data.is_empty() {
        return Vec::new();
    }
    // setproctitle kullanan süreçler NUL yerine boşluk yazar (psutil #1179).
    let sep = if data.ends_with('\0') { '\0' } else { ' ' };
    let data = data.strip_suffix(sep).unwrap_or(data);
    let sep = if sep == '\0' && !data.contains('\0') && data.contains(' ') {
        ' '
    } else {
        sep
    };
    data.split(sep).map(str::to_string).collect()
}

/// `None` = süreç yok ya da okunamıyor; zombide boş liste.
pub(crate) fn cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(split_cmdline(&String::from_utf8_lossy(&raw)))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn name(pid: u32, st: &Stat) -> String {
    if st.comm.len() >= 15 {
        if let Some(full) = cmdline(pid).as_ref().and_then(|c| c.first()) {
            let full = basename(full);
            if full.starts_with(&st.comm) {
                return full.to_string();
            }
        }
    }
    st.comm.clone()
}

fn boot_time() -> Option<f64> {
    let raw = fs::read_to_string("/proc/stat").ok()?;
    raw.lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

fn create_time(st: &Stat) -> Option<f64> {
    // SAFETY: yan etkisiz sistem sorgusu.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks <= 0 {
        return None;
    }
    Some(st.start as f64 / ticks as f64 + boot_time()?)
}

/// psutil `Process.parent()`: pid 1'in ve ebeveyni (çekirdek) 0 olanın ebeveyni yoktur.
fn parent(pid: u32) -> Option<(u32, Stat)> {
    if pid <= 1 {
        return None;
    }
    let child = stat(pid)?;
    let up = stat(child.ppid)?;
    (up.start <= child.start).then_some((child.ppid, up))
}

fn all_pids() -> Vec<u32> {
    let Ok(dir) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    pids
}

/// Pane kabuğunun HİÇ alt süreci yok mu (Python `_pid_childless`; okunamazsa `false` = hayalet sayma).
pub fn pid_childless(pid: &str) -> bool {
    // Python `int(pid)` baştaki/sondaki Unicode boşluğu atar (`str.strip`ten farklı: U+001C..U+001F atılmaz).
    let Ok(pid) = pid.trim().parse::<u32>() else {
        return false;
    };
    let Some(me) = stat(pid) else {
        return false;
    };
    !all_pids()
        .into_iter()
        .filter_map(stat)
        .any(|c| c.ppid == pid && c.start >= me.start)
}

/// `bash -c <betik>` ise betik.
fn bash_script(pid: u32) -> Option<String> {
    let cmd = cmdline(pid)?;
    (cmd.len() >= 3 && cmd[1] == "-c").then(|| cmd[2].clone())
}

impl Tmux {
    /// Pid'in ata zincirinde (sınırlı) bu soketin tmux sunucusu var mı. Her belirsizlik `false` (tmux'suz say).
    pub fn is_tmux_backed(&self, pid: u32) -> bool {
        // SAFETY: yan etkisiz sistem sorgusu.
        self.tmux_ancestor_of(pid, unsafe { libc::getuid() })
    }

    /// Yalnız `uid` kullanıcısının ataları: başkasınınki yürüyüşü bitirir, içeriği okunmaz (TBD#365).
    fn tmux_ancestor_of(&self, pid: u32, uid: u32) -> bool {
        if stat(pid).is_none() {
            return false;
        }
        let mut current = pid;
        for _ in 0..ANCESTOR_WALK_LIMIT {
            let Some((up, _)) = parent(current) else {
                return false;
            };
            current = up;
            if real_uid(current) != Some(uid) {
                return false;
            }
            let Some(cmd) = cmdline(current) else {
                return false;
            };
            if cmd.len() >= 3
                && basename(&cmd[0]) == "tmux"
                && cmd[1] == "-L"
                && cmd[2] == self.socket()
            {
                return true;
            }
        }
        false
    }

    /// `list-clients`: her istemcinin ebeveyni `bash -c ...` ise o bash. Hata -> boş (Python
    /// `_outer_bash_via_list_clients`).
    pub fn outer_bash_via_list_clients(&self, session: &str) -> Vec<OuterBash> {
        let Ok(out) = exact_target(session)
            .and_then(|target| self.text(&["list-clients", "-t", &target, "-F", "#{client_pid}"]))
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        // Python `stdout.split()`.
        for token in py_split(&out) {
            let Some((pid, st)) = token.parse().ok().and_then(parent) else {
                continue;
            };
            if name(pid, &st) != "bash" || bash_script(pid).is_none() {
                continue;
            }
            let Some(created) = create_time(&st) else {
                continue;
            };
            if !found.contains(&(pid, created)) {
                found.push((pid, created));
            }
        }
        found
    }

    /// Oturuma bağlı pencerelerin dış `bash -c` süreçleri. Pane süreci / oturum öldürülmeden ÖNCE çağrılmalı: istemci
    /// dönünce `exec bash` argv'yi siler. Önce tmux'un istemci listesi, boşsa tüm süreçlerin komut satırı.
    pub fn find_outer_bash_pids(&self, session: &str) -> Vec<OuterBash> {
        // Hedeflenemeyen ad (TBD#366): `=ad:` iğnesi başka oturumun penceresini de bulurdu.
        let Ok(exact) = exact_target(session) else {
            return Vec::new();
        };
        let native = self.outer_bash_via_list_clients(session);
        if !native.is_empty() {
            return native;
        }
        let needles = [
            format!("-s {} -c ", shell_quote(session)),
            // Güncel parça sondaki `;`i kaçışlı yazar.
            format!("-s {} -c ", shell_quote(&escape_arg(session))),
            format!("attach-session -t {};", shell_quote(session)),
            format!("attach-session -t {};", shell_quote(&exact)),
        ];
        // SAFETY: yan etkisiz sistem sorgusu.
        scan_outer_bash(&needles, unsafe { libc::getuid() })
    }
}

/// Süreçin GERÇEK kullanıcısı (`/proc/<pid>/status` `Uid:` ilk alanı; psutil `uids().real`). `None` = okunamadı.
fn real_uid(pid: u32) -> Option<u32> {
    let raw = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    raw.lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Yedek tarama: `uid` kullanıcısının, betiği iğnelerden birini içeren `bash -c` süreçleri. Başka kullanıcının aynı
/// adlı penceresi sayılmaz (TBD#366 P7; çok kullanıcılı makine).
fn scan_outer_bash(needles: &[String], uid: u32) -> Vec<OuterBash> {
    all_pids()
        .into_iter()
        .filter_map(|pid| {
            let st = stat(pid)?;
            // Önce UID: `name()` uzun adda `cmdline` okur. "bash" 15 karakterden kısadır, `comm` yeter.
            if real_uid(pid)? != uid || st.comm != "bash" {
                return None;
            }
            let script = bash_script(pid)?;
            needles
                .iter()
                .any(|n| script.contains(n.as_str()))
                .then(|| create_time(&st))?
                .map(|created| (pid, created))
        })
        .collect()
}

/// Python `push_ctx` / `_CTX_PUSHED`: değişmeyen etiketi yeniden yazmaz. Yeni pid (oturum yeniden başladı) seçeneği
/// kaybetmiştir: yeniden yazılır. Başarısız yazım not edilmez.
#[derive(Debug, Default)]
pub struct CtxPusher {
    pushed: Mutex<HashMap<(String, u32), String>>,
}

/// Not sayısı bunu aşınca tablo boşaltılır.
const CTX_CACHE_LIMIT: usize = 512;

impl CtxPusher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, tmux: &Tmux, name: &str, pid: u32, label: &str) -> bool {
        let key = (name.to_string(), pid);
        // Kilit tmux çağrısı boyunca TUTULMAZ (askıda tmux diğer oturumları bekletmesin).
        {
            let mut map = self.lock();
            if map.get(&key).is_some_and(|v| v == label) {
                return true;
            }
            if map.len() > CTX_CACHE_LIMIT {
                map.clear();
            }
        }
        let ok = tmux.set_ctx(name, label).is_ok();
        if ok {
            self.lock().insert(key, label.to_string());
        }
        ok
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, u32), String>> {
        // Zehirli kilit: tablo yalnız bir önbellek, içeriği yine kullanılabilir.
        self.pushed.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// --- shell oturumunun içinde elle açılan CLI (Python `tmux_backend.tmux_host_pane` / `PaneTarget`): satır adı CLI'nin
// başlığıdır, o adda tmux oturumu yoktur; terminal işlemleri sürecin atasındaki pane'e gider. ---

/// Pane hedefi işareti: denetim karakteri taşıyan ad [`crate::addressable`] değildir, hiçbir oturum adıyla karışamaz.
const PANE_MARK: char = '\u{1}';
/// Pane sahipliği (30 Ara): panelin açtığı pane bir KOMUT koşturur; listeler Python `tmux_backend` ile birebir aynı.
const SHELL_NAMES: [&str; 10] = [
    "bash", "sh", "dash", "ash", "zsh", "ksh", "mksh", "fish", "tcsh", "csh",
];
/// CLI'nin kendi başlatıcısı (`node`/`bun`: npm sarmalayıcıları).
const CLI_LAUNCHERS: [&str; 7] = ["claude", "codex", "copilot", "agy", "ucli", "node", "bun"];
const SHELL_VALUE_OPTS: [&str; 3] = ["--rcfile", "--init-file", "--init-command"];

/// `%12` pane kimliğinden hedef dizgisi; pane işlemleri (yakala, yaz, boyut) kabul eder, oturum kapatma reddeder.
pub fn pane_target(pane_id: &str) -> String {
    format!("{PANE_MARK}{pane_id}")
}

/// Hedef dizgisi bir pane hedefiyse pane kimliği.
pub fn pane_id_of(target: &str) -> Option<&str> {
    let id = target.strip_prefix(PANE_MARK)?;
    let digits = id.strip_prefix('%')?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Sunucudaki bir pane (`list-panes -a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRoot {
    pub pid: u32,
    pub pane_id: String,
    pub tty: String,
    pub session: String,
}

/// Süreç atasındaki, kendi adını taşımayan pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPane {
    pub session: String,
    pub pane_id: String,
    /// Süreç pane tty'sinin ön plan grubunda mı (değilse yazılan metin KABUĞA gider).
    pub foreground: bool,
}

/// `/proc/<pid>/stat`in `)` sonrası alanları: durum, ppid, pgrp, session, tty_nr, tpgid, ...
fn stat_fields(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let rest = text.get(text.rfind(')')? + 1..)?;
    Some(rest.split_whitespace().map(str::to_string).collect())
}

/// Python `_runs_command`: süreç yalnız bir komut/betik mi koşturuyor (`bash -c ...`, `sh betik`, CLI başlatıcısı).
/// Etkileşimli kabuk, tanınmayan program ve okunamayan argv `false`: orada birinin işi olabilir.
fn runs_command(argv: &[String]) -> bool {
    let Some((first, args)) = argv.split_first() else {
        return false;
    };
    let name = basename(first).trim_start_matches('-');
    if CLI_LAUNCHERS.contains(&name) {
        return true;
    }
    if !SHELL_NAMES.contains(&name) {
        return false;
    }
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
        } else if arg.starts_with("--") {
            if arg.split('=').next() == Some("--command") {
                return true;
            }
            skip = SHELL_VALUE_OPTS.contains(&arg.as_str());
        } else if arg.starts_with(['-', '+']) {
            if arg.starts_with('-') && arg.contains('c') {
                return true;
            }
            if arg.starts_with('-') && arg.contains('s') {
                return false; // komutlar stdin'den: kabuğun kendisi
            }
            skip = arg.ends_with(['o', 'O', 'C']); // `-o vi`, `-O extglob`, fish `-C komut`
        } else {
            return !arg.is_empty(); // betik dosyası
        }
    }
    false
}

fn foreground(pid: u32, tty: &str) -> bool {
    let (Some(st), Ok(meta)) = (stat_fields(pid), fs::metadata(tty)) else {
        return false; // bilinmiyor: yazma yok
    };
    let tty_nr = st.get(4).and_then(|v| v.parse::<i64>().ok());
    st.get(2).is_some() && st.get(2) == st.get(5) && tty_nr == i64::try_from(meta.rdev()).ok()
}

/// `name` adlı satırın süreci başka bir oturumun pane'inde mi (kurallar Python `tmux_host_pane` ile aynı). Ad oturumla aynı
/// olması sahiplik kanıtı değildir: süreçle pane kökü arasındaki her halka (kök dahil) yalnız komut koşturmalı.
pub fn host_pane_in(panes: &[PaneRoot], pid: u32, name: &str) -> Option<HostPane> {
    if panes.is_empty() {
        return None;
    }
    let mut current = pid;
    let mut only_commands = true;
    for _ in 0..64 {
        if current != pid {
            only_commands = only_commands && cmdline(current).is_some_and(|a| runs_command(&a));
        }
        if let Some(p) = panes.iter().find(|p| p.pid == current) {
            let own = p.session == name || p.session == name.replace(['.', ':'], "_");
            if own && only_commands {
                return None;
            }
            return Some(HostPane {
                session: p.session.clone(),
                pane_id: p.pane_id.clone(),
                foreground: foreground(pid, &p.tty),
            });
        }
        current = stat_fields(current)?.get(1)?.parse().ok()?;
        if current <= 1 {
            return None;
        }
    }
    None
}

impl Tmux {
    /// Soketin tüm pane'leri; sorulamazsa boş.
    pub fn host_panes(&self) -> Vec<PaneRoot> {
        // Yalnız gösterim/yönlendirme: "bilinmiyor" = pane yok. Durdurma hatayı ayrı görür (`spare_session`).
        let Ok(panes) = self.try_host_panes() else {
            return Vec::new();
        };
        panes
    }

    /// Sunucu yoksa boş; tmux'a sorulamadıysa (zaman aşımı, başlatılamadı) hata.
    fn try_host_panes(&self) -> Result<Vec<PaneRoot>, TmuxError> {
        // `-u`: C yerelinde sekme `_` olurdu (TBD#366 P5).
        let out = match self.text_utf8(&[
            "list-panes",
            "-a",
            "-F",
            "#{pane_pid}\t#{pane_id}\t#{pane_tty}\t#{session_name}",
        ]) {
            Ok(out) => out,
            Err(TmuxError::Failed { .. }) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        Ok(out
            .split('\n')
            .filter_map(|line| {
                let mut f = line.splitn(4, '\t');
                Some(PaneRoot {
                    pid: f.next()?.parse().ok()?,
                    pane_id: f.next()?.to_string(),
                    tty: f.next()?.to_string(),
                    session: f.next()?.to_string(),
                })
            })
            .collect())
    }

    /// Taze sorgu ile [`host_pane_in`].
    pub fn host_pane(&self, pid: u32, name: &str) -> Option<HostPane> {
        host_pane_in(&self.host_panes(), pid, name)
    }

    /// Durdurma yalnız süreci mi kapatmalı: süreç elle açılmış, ya da tmux'a sorulamadığı için sahibi bilinmiyor.
    pub fn spare_session(&self, pid: u32, name: &str) -> bool {
        match self.try_host_panes() {
            Ok(panes) => host_pane_in(&panes, pid, name).is_some(),
            Err(_) => self.is_tmux_backed(pid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_line_with_spaces_and_parens_in_name() {
        let raw = "42 (a) b (c)) S 7 1 1 0 -1 4 0 0 0 0 0 0 0 0 20 0 1 0 12345 0 0";
        let st = parse_stat(raw).unwrap();
        assert_eq!(
            (st.comm.as_str(), st.ppid, st.start),
            ("a) b (c)", 7, 12345)
        );
        assert!(parse_stat("bozuk").is_none());
    }

    /// Vektörler Python ile ortak (`py/tests/test_stop_own_tmux.py`).
    #[test]
    fn runs_command_matches_shared_vectors() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/runs_command.json")).unwrap();
        for c in &cases {
            let argv: Vec<String> = serde_json::from_value(c["argv"].clone()).unwrap();
            assert_eq!(
                Some(runs_command(&argv)),
                c["runs_command"].as_bool(),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn cmdline_split_like_psutil() {
        assert!(split_cmdline("").is_empty());
        assert_eq!(split_cmdline("bash\0-c\0a b\0"), ["bash", "-c", "a b"]);
        assert_eq!(split_cmdline("a\0\0"), ["a", ""]);
        assert_eq!(split_cmdline("chrome --x y"), ["chrome", "--x", "y"]);
        assert_eq!(split_cmdline("chrome --x\0"), ["chrome", "--x"]);
    }

    #[test]
    fn fallback_scan_counts_only_this_users_windows() {
        let needle = format!("cxrs-p7-{} -c ", std::process::id());
        let mut child = std::process::Command::new("bash")
            .args(["-c", &format!("cat # -s {needle}/x\ntrue")])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // SAFETY: yan etkisiz sistem sorgusu.
        let me = unsafe { libc::getuid() };
        let needles = [format!("-s {needle}")];
        let mut found = Vec::new();
        for _ in 0..200 {
            found = scan_outer_bash(&needles, me);
            if !found.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let other = scan_outer_bash(&needles, me.wrapping_add(4242));
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!(
            found.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
            [child.id()]
        );
        assert!(other.is_empty(), "{other:?}");
        assert_eq!(real_uid(child.id()), None, "süreç bitti");
    }

    #[test]
    fn another_users_tmux_ancestor_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let socket = format!("cxrs-uid-{}", std::process::id());
        let tmux = |args: &[&str]| {
            std::process::Command::new("tmux")
                .args(["-L", &socket, "-f", "/dev/null"])
                .args(args)
                .env("TMUX_TMPDIR", dir.path())
                .env_remove("TMUX")
                .output()
                .unwrap()
        };
        let out = tmux(&[
            "new-session",
            "-d",
            "-P",
            "-F",
            "#{pane_pid}",
            "exec sleep 900",
        ]);
        let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        let t = Tmux::with_socket(&socket);
        // SAFETY: yan etkisiz sistem sorgusu.
        let me = unsafe { libc::getuid() };
        let (own, foreign) = (
            t.tmux_ancestor_of(pid, me),
            t.tmux_ancestor_of(pid, me.wrapping_add(4242)),
        );
        tmux(&["kill-server"]);
        assert!(own);
        assert!(!foreign);
    }

    #[test]
    fn unknown_pids_are_conservative() {
        assert!(!pid_childless("x"));
        assert!(!pid_childless("4294967294"));
        let t = Tmux::with_socket("cxrs-yok");
        assert!(!t.is_tmux_backed(4_294_967_294));
        assert!(!t.is_tmux_backed(0));
        assert!(!t.is_tmux_backed(1));
    }
}
