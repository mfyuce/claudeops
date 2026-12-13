//! `cops token rotate [--apply]`, `link`, `mail-sent`, `finalize`, `redact LOG...` (TBD#510 a; yalnız Rust'ta).
//!
//! Panel token'ını (`web.token`) yeniler ve eski değerin kaldığı yerleri temizler. Varsayılan KURU KOŞU: `--apply` yoksa
//! hiçbir şey yazılmaz, yalnız plan ve eski token'ın nerelerde geçtiği basılır.
//!
//! Güvenlik: token argv'ye, ortama, günlüğe ve çıktıya GİRMEZ (çıktıda yalnız uzunluk/adet/yol). `redact` eski token'ı STDIN'den
//! okur. Yeni bağlantı (`<tünel>/?token=<yeni>`) hiçbir yere basılmaz: yalnız 0600 `new_panel_link.txt`'ye yazılır (sahibe posta
//! ile cops yollar).
//!
//! GEÇİŞ (sahip şartı: "yeni token'ı mail atabilmelisin yoksa UI'ye giremem"): `--apply` eski token'ı `web.token.prev`'e
//! `pending` ile bırakır; iki token birlikte geçerli (Rust `cops-auth`, Python `extensions.previous_token`), SÜRESİZ. `mail-sent`
//! (cops, Gmail gönderimini DOĞRULADIKTAN sonra) düşme anını şimdi+24 sa yapar; `finalize` yalnız `mail-sent`ten sonra eski token'ı
//! hemen düşürür ve bağlantı dosyasını siler. Posta doğrulanmadıkça eski token ASLA düşmez.
//!
//! Yazılanlar: `web.token` (aynı dizinde `O_EXCL` 0600 geçici dosya + fsync + rename), `~/.config/open-code-review/config.yaml`
//! (eski -> yeni, mod korunur), `tunnel.log`/`tunnel-react.log` ve devir dosyaları (eski -> AYNI UZUNLUKTA `REDACTED***`,
//! YERİNDE: systemd `StandardOutput=append:` açık tanıtıcıyı tuttuğu için rename günlüğü kopartırdı).
//!
//! Okuyucular: Rust front/copsd, `cops` CLI, `session-ping.sh`, `mcp_queue`, `watch` token'ı HER sorguda dosyadan okur, yenileme
//! anında geçerli olur. Python web (`claudeops-web`) `web.token`'ı BAŞLANGIÇTA bir kez okur (`_Handler.token`): `--apply` sonrası
//! o servis yeniden başlatılmalı (bakım penceresi); o zamana dek front'tan Python'a giden Bearer 401 alır (`web.token.prev` yalnız
//! gelen adayı doğrular, iç Bearer'ı değiştirmez).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const TOKEN_LEN: usize = 48;
/// Eski token'ın `mail-sent` sonrası geçerli kalma süresi.
pub const GRACE_SECS: u64 = 24 * 3600;
/// `token_urlsafe` alfabesi: 64 simge, `byte & 63` yanlılıksız.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenArgs {
    Rotate {
        apply: bool,
    },
    /// `new_panel_link.txt`'yi güncel tünel adresi + token'dan yeniden yaz (tünel yeniden başladıktan sonra).
    Link,
    /// Posta gönderimi doğrulandı: eski token şimdi+24 sa sonra düşer.
    MailSent,
    /// Eski token'ı hemen düşür (yalnız `mail-sent`ten sonra) + bağlantı dosyasını sil.
    Finalize,
    /// Eski token stdin'den; verilen günlükler yerinde temizlenir.
    Redact(Vec<String>),
}

/// `None` = Python'a (tanınmayan biçim).
pub fn parse(args: &[String]) -> Option<TokenArgs> {
    match args.first().map(String::as_str)? {
        "rotate" => {
            let (mut apply, mut dry) = (false, false);
            for a in &args[1..] {
                match a.as_str() {
                    "--apply" => apply = true,
                    "--dry-run" => dry = true,
                    _ => return None,
                }
            }
            Some(TokenArgs::Rotate {
                apply: apply && !dry,
            })
        }
        "link" if args.len() == 1 => Some(TokenArgs::Link),
        "mail-sent" if args.len() == 1 => Some(TokenArgs::MailSent),
        "finalize" if args.len() == 1 => Some(TokenArgs::Finalize),
        "redact" if args.len() > 1 && args[1..].iter().all(|a| !a.starts_with('-')) => {
            Some(TokenArgs::Redact(args[1..].to_vec()))
        }
        _ => None,
    }
}

/// Yeni token: `rng` 48 bayt rastgele verir (testte sabit).
pub fn make_token(rng: &mut Rng) -> std::io::Result<String> {
    let mut b = [0u8; TOKEN_LEN];
    rng(&mut b)?;
    Ok(b.iter()
        .map(|x| ALPHABET[(*x & 63) as usize] as char)
        .collect())
}

pub type Rng<'a> = dyn FnMut(&mut [u8]) -> std::io::Result<()> + 'a;

pub fn os_rng(buf: &mut [u8]) -> std::io::Result<()> {
    fs::File::open("/dev/urandom")?.read_exact(buf)
}

/// Eski token'ın geçtiği yerler. `write`: yerinde yazılan; `report`: yalnız bildirilen (dokunulmaz).
pub struct Roots<'a> {
    pub home: &'a Path,
    pub claudeops_dir: &'a Path,
}

fn token_file(r: &Roots) -> PathBuf {
    r.claudeops_dir.join("web.token")
}

/// Eski değeri ayıklanacak günlükler: tünel günlükleri + döndürülmüş kopyaları.
fn log_files(r: &Roots) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = fs::read_dir(r.claudeops_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if (n.starts_with("tunnel") && n.contains(".log")) && e.path().is_file() {
                v.push(e.path());
            }
        }
    }
    v.sort();
    v
}

fn config_yaml(r: &Roots) -> PathBuf {
    r.home.join(".config/open-code-review/config.yaml")
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || hay.len() < needle.len() {
        return 0;
    }
    let (mut n, mut i) = (0, 0);
    while let Some(p) = find(&hay[i..], needle) {
        n += 1;
        i += p + needle.len();
    }
    n
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Eski token'ı `filler` ile (AYNI uzunluk) YERİNDE değiştirir; adet döner. Dosyayı yeniden adlandırmaz/kırpmaz.
pub fn redact_in_place(path: &Path, old: &str) -> std::io::Result<usize> {
    let data = fs::read(path)?;
    let old = old.as_bytes();
    let mut offs = Vec::new();
    let mut i = 0;
    while let Some(p) = find(&data[i..], old) {
        offs.push(i + p);
        i += p + old.len();
    }
    if offs.is_empty() {
        return Ok(0);
    }
    let mut fill = Vec::with_capacity(old.len());
    fill.extend_from_slice(b"REDACTED");
    fill.resize(old.len().max(8), b'*');
    fill.truncate(old.len());
    let f = fs::OpenOptions::new().write(true).open(path)?;
    use std::os::unix::fs::FileExt;
    for o in &offs {
        f.write_all_at(&fill, *o as u64)?;
    }
    f.sync_all()?;
    Ok(offs.len())
}

/// Dosyada eski -> yeni (mod ve sahip korunur), geçici dosya + rename. Adet döner.
fn replace_in_file(path: &Path, old: &str, new: &str) -> std::io::Result<usize> {
    let text = fs::read_to_string(path)?;
    let n = text.matches(old).count();
    if n == 0 {
        return Ok(0);
    }
    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    write_atomic(path, text.replace(old, new).as_bytes(), mode)?;
    Ok(n)
}

/// Aynı dizinde `O_EXCL` geçici dosya (verilen mod) + fsync + rename.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(
        ".{}.tmp{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

fn read_old(r: &Roots) -> Result<String, String> {
    let p = token_file(r);
    let md = fs::symlink_metadata(&p).map_err(|e| format!("web.token okunamadı: {e}"))?;
    if md.file_type().is_symlink() || !md.is_file() {
        return Err("web.token düz dosya değil (symlink?); durdu".into());
    }
    if md.mode() & 0o077 != 0 {
        return Err("web.token 0600 değil; önce düzeltin, durdu".into());
    }
    let t = fs::read_to_string(&p).map_err(|e| format!("web.token okunamadı: {e}"))?;
    let t = t.trim().to_string();
    if t.is_empty() {
        return Err("web.token boş; durdu".into());
    }
    Ok(t)
}

fn prev_file(r: &Roots) -> PathBuf {
    r.claudeops_dir.join("web.token.prev")
}

pub fn link_file(r: &Roots) -> PathBuf {
    r.claudeops_dir.join("new_panel_link.txt")
}

/// `new_panel_link.txt` (0600, atomik): `<tünel adresi>/?token=<web.token>`. Tünel adresi yoksa hata (dosya yazılmaz).
pub fn write_link(r: &Roots) -> Result<PathBuf, String> {
    let tok = read_old(r)?;
    let url = fs::read_to_string(r.claudeops_dir.join("tunnel_url.txt")).unwrap_or_default();
    let url = url.trim().trim_end_matches('/');
    if !url.starts_with("http") {
        return Err("tunnel_url.txt yok/boş: bağlantı yazılamadı".into());
    }
    let p = link_file(r);
    write_atomic(&p, format!("{url}/?token={tok}\n").as_bytes(), 0o600)
        .map_err(|e| format!("bağlantı dosyası yazılamadı: {e}"))?;
    Ok(p)
}

/// `Some(None)` = `pending`; `Some(Some(t))` = düşme anı; `None` = dosya yok/bozuk.
fn prev_state(r: &Roots) -> Option<Option<u64>> {
    let t = fs::read_to_string(prev_file(r)).ok()?;
    let mut l = t.lines();
    if l.next()?.trim().is_empty() {
        return None;
    }
    match l.next()?.trim() {
        "pending" => Some(None),
        n => n.parse().ok().map(Some),
    }
}

/// `cops token mail-sent`: posta DOĞRULANDI -> eski token `now + GRACE_SECS`te düşer. Yalnız `pending` iken.
pub fn run_mail_sent(r: &Roots, now: u64) -> (String, i32) {
    match prev_state(r) {
        None => (
            "cops token mail-sent: geçiş dosyası (web.token.prev) yok; önce rotate --apply\n"
                .into(),
            1,
        ),
        Some(Some(t)) => (
            format!("cops token mail-sent: zaten işlendi (eski token {t} anında düşer)\n"),
            0,
        ),
        Some(None) => {
            if !link_file(r).is_file() {
                return (
                    "cops token mail-sent: bağlantı dosyası yok; posta gönderilmiş olamaz, durdu\n"
                        .into(),
                    1,
                );
            }
            let old = match fs::read_to_string(prev_file(r)) {
                Ok(t) => t.lines().next().unwrap_or("").trim().to_string(),
                Err(e) => return (format!("cops token mail-sent: {e}\n"), 1),
            };
            let until = now + GRACE_SECS;
            match write_atomic(&prev_file(r), format!("{old}\n{until}\n").as_bytes(), 0o600) {
                Ok(()) => (format!("cops token mail-sent: eski token {until} (epoch sn) anında düşecek (24 sa)\n"), 0),
                Err(e) => (format!("cops token mail-sent: yazılamadı: {e}\n"), 1),
            }
        }
    }
}

/// `cops token finalize`: eski token'ı hemen düşür + bağlantı dosyasını sil. `mail-sent` yapılmadıysa REDDEDER.
pub fn run_finalize(r: &Roots) -> (String, i32) {
    match prev_state(r) {
        None => ("cops token finalize: düşürülecek eski token yok\n".into(), 0),
        Some(None) => ("cops token finalize: posta gönderimi doğrulanmadı (mail-sent yok); eski token düşürülmedi\n".into(), 1),
        Some(Some(_)) => {
            let a = fs::remove_file(prev_file(r));
            let _ = fs::remove_file(link_file(r));
            match a {
                Ok(()) => ("cops token finalize: eski token düşürüldü, bağlantı dosyası silindi\n".into(), 0),
                Err(e) => (format!("cops token finalize: {e}\n"), 1),
            }
        }
    }
}

/// `(çıktı, çıkış kodu)`. Çıktıda token YOK.
pub fn run_rotate(apply: bool, r: &Roots, rng: &mut Rng) -> (String, i32) {
    let old = match read_old(r) {
        Ok(t) => t,
        Err(e) => return (format!("cops token rotate: {e}\n"), 1),
    };
    if prev_file(r).exists() {
        return (
            "cops token rotate: önceki yenilemenin geçiş dosyası (web.token.prev) duruyor; önce `cops token finalize` (mail-sent sonrası) ya da süresinin dolmasını bekleyin: ikinci yenileme ilk eski token'ı kilitlerdi\n".into(),
            1,
        );
    }
    let mut out = String::new();
    out.push_str(&format!(
        "cops token rotate ({}): eski token {} karakter\n",
        if apply { "UYGULA" } else { "KURU KOŞU" },
        old.len()
    ));
    let cfg = config_yaml(r);
    let cfg_n = fs::read(&cfg)
        .map(|d| count(&d, old.as_bytes()))
        .unwrap_or(0);
    let logs = log_files(r);
    let mut log_counts = Vec::new();
    for l in &logs {
        let n = fs::read(l).map(|d| count(&d, old.as_bytes())).unwrap_or(0);
        log_counts.push((l.clone(), n));
    }
    out.push_str("  yazılacak:\n");
    out.push_str(&format!(
        "    {} (yeni token, atomik 0600)\n",
        token_file(r).display()
    ));
    out.push_str(&format!(
        "    {} (eski token, GEÇİŞ: iki token geçerli, mail-sent'e dek süresiz)\n",
        prev_file(r).display()
    ));
    out.push_str(&format!(
        "    {} (yeni bağlantı, 0600; stdout'a basılmaz)\n",
        link_file(r).display()
    ));
    out.push_str(&format!(
        "    {} : {} geçiş eski -> yeni\n",
        cfg.display(),
        cfg_n
    ));
    for (l, n) in &log_counts {
        out.push_str(&format!(
            "    {} : {} geçiş -> REDACTED (yerinde, aynı uzunluk)\n",
            l.display(),
            n
        ));
    }
    out.push_str("  dosyadan her sorguda okuyanlar (değişiklik gerekmez): Rust front/copsd/copsd-ent, `cops` CLI (panel_api, ucli-push, steward),\n");
    out.push_str("    scripts/session-ping.sh, mcp_queue, watch, window_actions\n");
    out.push_str("  YENİDEN BAŞLATMA GEREKEN: claudeops-web (Python, token'ı başlangıçta okur); front'tan Python'a giden Bearer o zamana dek 401 alır\n");
    out.push_str("  DOKUNULMAZ (host kayıtları BAŞKA panellerin token'ıdır): ~/.claude/claudeops/hosts.json, front.secret\n");
    out.push_str("  ELLE/UZAKTA: uzak hostların bu paneli çağıran kayıtları ve uzak tunnel.log (`cops token redact`, eski token stdin'den);\n");
    out.push_str("    geçmiş kayıtlar (~/.claude/history.jsonl, ~/.claude/projects, backups/chat-dump, copschats-*-prv) DEĞİŞTİRİLMEZ\n");
    if !apply {
        out.push_str("  (kuru koşu: hiçbir şey yazılmadı; uygulamak için --apply)\n");
        return (out, 0);
    }
    let new = match make_token(rng) {
        Ok(t) => t,
        Err(e) => {
            out.push_str(&format!("  HATA rastgele sayı alınamadı: {e}\n"));
            return (out, 1);
        }
    };
    let mut code = 0;
    if cfg_n > 0 {
        match replace_in_file(&cfg, &old, &new) {
            Ok(n) => out.push_str(&format!("  ok config.yaml: {n} geçiş güncellendi\n")),
            Err(e) => {
                out.push_str(&format!(
                    "  HATA config.yaml: {e} (web.token yazılmadı, durdu)\n"
                ));
                return (out, 1);
            }
        }
    }
    // Sıra: önce eski token'ın geçiş kaydı (kilitlenme penceresi yok), sonra yeni web.token
    if let Err(e) = write_atomic(&prev_file(r), format!("{old}\npending\n").as_bytes(), 0o600) {
        out.push_str(&format!(
            "  HATA geçiş dosyası yazılamadı: {e} (web.token yazılmadı, durdu)\n"
        ));
        return (out, 1);
    }
    if let Err(e) = write_atomic(&token_file(r), format!("{new}\n").as_bytes(), 0o600) {
        let _ = fs::remove_file(prev_file(r));
        out.push_str(&format!("  HATA web.token yazılamadı: {e}\n"));
        return (out, 1);
    }
    out.push_str("  ok web.token yenilendi (0600); eski token geçişte (pending)\n");
    match write_link(r) {
        Ok(p) => out.push_str(&format!("  ok bağlantı yazıldı: {} (0600)\n", p.display())),
        Err(e) => {
            out.push_str(&format!("  UYARI bağlantı dosyası yazılamadı: {e}; tünel adresi gelince `cops token link`\n"));
            code = 1;
        }
    }
    for (l, _) in &log_counts {
        match redact_in_place(l, &old) {
            Ok(n) => out.push_str(&format!("  ok {} : {} geçiş temizlendi\n", l.display(), n)),
            Err(e) => {
                out.push_str(&format!("  HATA {} : {e}\n", l.display()));
                code = 1;
            }
        }
    }
    out.push_str("  SIRADA: claudeops-web yeniden başlat; cops bağlantı dosyasını sahibe Gmail ile yollar, doğrulayınca `cops token mail-sent`\n");
    (out, code)
}

/// `redact`: eski token stdin'den (tek satır), günlükler yerinde temizlenir.
pub fn run_redact(logs: &[String], old: &str) -> (String, i32) {
    let old = old.trim();
    if old.len() < 16 {
        return ("cops token redact: stdin'de token yok/çok kısa\n".into(), 2);
    }
    let (mut out, mut code) = (String::new(), 0);
    for l in logs {
        match redact_in_place(Path::new(l), old) {
            Ok(n) => out.push_str(&format!("{l} : {n} geçiş temizlendi\n")),
            Err(e) => {
                out.push_str(&format!("{l} : HATA {e}\n"));
                code = 1;
            }
        }
    }
    (out, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(seed: u8) -> impl FnMut(&mut [u8]) -> std::io::Result<()> {
        move |b: &mut [u8]| {
            for (i, x) in b.iter_mut().enumerate() {
                *x = seed.wrapping_add(i as u8);
            }
            Ok(())
        }
    }

    struct Env {
        _d: tempfile_lite::Dir,
        home: PathBuf,
        co: PathBuf,
    }

    mod tempfile_lite {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new(tag: &str) -> Dir {
                let p =
                    std::env::temp_dir().join(format!("cops-token-{tag}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&p);
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    const OLD: &str = "OLDtokenOLDtokenOLDtokenOLDtokenOLDtokenOLDtoken";

    fn env(tag: &str) -> Env {
        let d = tempfile_lite::Dir::new(tag);
        let home = d.0.join("home");
        let co = home.join(".claude/claudeops");
        fs::create_dir_all(&co).unwrap();
        fs::create_dir_all(home.join(".config/open-code-review")).unwrap();
        let tf = co.join("web.token");
        fs::write(&tf, format!("{OLD}\n")).unwrap();
        fs::set_permissions(&tf, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(co.join("tunnel_url.txt"), "https://x.trycloudflare.com\n").unwrap();
        fs::write(
            co.join("tunnel.log"),
            format!("a dest=https://x/api/status?token={OLD} b\nsatır\n{OLD}\n"),
        )
        .unwrap();
        fs::write(co.join("tunnel-react.log"), "temiz\n").unwrap();
        fs::write(co.join("hosts.json"), format!("[{{\"token\":\"{OLD}\"}}]")).unwrap();
        fs::write(
            home.join(".config/open-code-review/config.yaml"),
            format!("provider:\n  api_key: {OLD}\n  model: m\n"),
        )
        .unwrap();
        Env { _d: d, home, co }
    }

    #[test]
    fn parse_forms() {
        let s = |v: &[&str]| parse(&v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(s(&["rotate"]), Some(TokenArgs::Rotate { apply: false }));
        assert_eq!(
            s(&["rotate", "--apply"]),
            Some(TokenArgs::Rotate { apply: true })
        );
        assert_eq!(
            s(&["rotate", "--apply", "--dry-run"]),
            Some(TokenArgs::Rotate { apply: false })
        );
        assert_eq!(
            s(&["rotate", "--show-address"]),
            None,
            "token artık basılmaz"
        );
        assert_eq!(s(&["rotate", "--yeni"]), None);
        assert_eq!(s(&["link"]), Some(TokenArgs::Link));
        assert_eq!(s(&["mail-sent"]), Some(TokenArgs::MailSent));
        assert_eq!(s(&["finalize"]), Some(TokenArgs::Finalize));
        assert_eq!(s(&["finalize", "--force"]), None);
        assert_eq!(
            s(&["redact", "a.log"]),
            Some(TokenArgs::Redact(vec!["a.log".into()]))
        );
        assert_eq!(s(&["redact"]), None);
        assert_eq!(s(&["redact", "--token", "x"]), None);
        assert_eq!(s(&[]), None);
    }

    #[test]
    fn token_shape() {
        let t = make_token(&mut fixed(7)).unwrap();
        assert_eq!(t.len(), TOKEN_LEN);
        assert!(t.bytes().all(|b| ALPHABET.contains(&b)));
        assert_ne!(t, make_token(&mut fixed(8)).unwrap());
    }

    #[test]
    fn dry_run_writes_nothing_and_prints_no_token() {
        let e = env("dry");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        let before = fs::read_to_string(e.co.join("tunnel.log")).unwrap();
        let (out, code) = run_rotate(false, &r, &mut fixed(1));
        assert_eq!(code, 0);
        assert!(!out.contains(OLD), "çıktıda token yok");
        assert!(out.contains("tunnel.log : 2 geçiş"));
        assert!(out.contains("config.yaml : 1 geçiş"));
        assert!(out.contains("KURU KOŞU"));
        assert_eq!(
            fs::read_to_string(e.co.join("web.token")).unwrap().trim(),
            OLD
        );
        assert_eq!(fs::read_to_string(e.co.join("tunnel.log")).unwrap(), before);
    }

    #[test]
    fn apply_rotates_redacts_in_place_and_keeps_hosts() {
        let e = env("apply");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        let inode = fs::metadata(e.co.join("tunnel.log")).unwrap().ino();
        let size = fs::metadata(e.co.join("tunnel.log")).unwrap().len();
        let (out, code) = run_rotate(true, &r, &mut fixed(3));
        assert_eq!(code, 0, "{out}");
        let newtok = fs::read_to_string(e.co.join("web.token")).unwrap();
        let newtok = newtok.trim();
        assert_eq!(newtok.len(), TOKEN_LEN);
        assert_ne!(newtok, OLD);
        assert!(
            !out.contains(newtok) && !out.contains(OLD),
            "çıktıda token yok"
        );
        let md = fs::metadata(e.co.join("web.token")).unwrap();
        assert_eq!(md.mode() & 0o777, 0o600);
        // günlük: aynı inode, aynı boyut, eski değer yok
        let lm = fs::metadata(e.co.join("tunnel.log")).unwrap();
        assert_eq!((lm.ino(), lm.len()), (inode, size));
        let log = fs::read_to_string(e.co.join("tunnel.log")).unwrap();
        assert!(!log.contains(OLD) && log.contains("token=REDACTED***"));
        // config güncel, hosts.json dokunulmadı
        let cfg = fs::read_to_string(e.home.join(".config/open-code-review/config.yaml")).unwrap();
        assert!(cfg.contains(newtok) && !cfg.contains(OLD));
        assert!(fs::read_to_string(e.co.join("hosts.json"))
            .unwrap()
            .contains(OLD));
        // geçici dosya kalmadı
        assert!(fs::read_dir(&e.co).unwrap().all(|x| !x
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".tmp")));
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn the_new_link_goes_only_to_a_0600_file_never_to_the_output() {
        let e = env("link");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        let (out, code) = run_rotate(true, &r, &mut fixed(9));
        assert_eq!(code, 0, "{out}");
        let newtok = read(&e.co.join("web.token"));
        let link = e.co.join("new_panel_link.txt");
        assert_eq!(
            read(&link).trim(),
            format!("https://x.trycloudflare.com/?token={}", newtok.trim())
        );
        assert_eq!(fs::metadata(&link).unwrap().mode() & 0o777, 0o600);
        assert!(
            !out.contains(newtok.trim()) && !out.contains("?token="),
            "çıktıda token/bağlantı yok"
        );
    }

    #[test]
    fn link_command_rewrites_after_a_tunnel_restart_and_refuses_without_an_address() {
        let e = env("relink");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_rotate(true, &r, &mut fixed(2)).1, 0);
        fs::write(
            e.co.join("tunnel_url.txt"),
            "https://yeni.trycloudflare.com\n",
        )
        .unwrap();
        write_link(&r).unwrap();
        assert!(read(&e.co.join("new_panel_link.txt"))
            .starts_with("https://yeni.trycloudflare.com/?token="));
        fs::write(e.co.join("tunnel_url.txt"), "\n").unwrap();
        assert!(write_link(&r).is_err());
    }

    #[test]
    fn apply_keeps_the_old_token_pending_and_old_stays_valid_for_the_auth_layer() {
        let e = env("grace");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_rotate(true, &r, &mut fixed(4)).1, 0);
        let prev = e.co.join("web.token.prev");
        assert_eq!(read(&prev), format!("{OLD}\npending\n"));
        assert_eq!(fs::metadata(&prev).unwrap().mode() & 0o777, 0o600);
        // gerçek doğrulayıcı: iki token da geçerli
        let t = cops_auth::Token::from_file(&e.co.join("web.token"));
        let newtok = read(&e.co.join("web.token"));
        assert!(t.authorized(&format!("token={OLD}"), None));
        assert!(t.authorized(&format!("token={}", newtok.trim()), None));
    }

    #[test]
    fn finalize_refuses_until_the_mail_is_confirmed_then_drops_the_old_token() {
        let e = env("final");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_rotate(true, &r, &mut fixed(5)).1, 0);
        let (out, code) = run_finalize(&r);
        assert_eq!(code, 1, "{out}");
        assert!(
            e.co.join("web.token.prev").exists(),
            "posta doğrulanmadı: eski token DÜŞMEZ"
        );
        let (_, c) = run_mail_sent(&r, 1_000);
        assert_eq!(c, 0);
        assert_eq!(
            read(&e.co.join("web.token.prev")),
            format!("{OLD}\n{}\n", 1_000 + GRACE_SECS)
        );
        assert_eq!(run_finalize(&r).1, 0);
        assert!(!e.co.join("web.token.prev").exists() && !e.co.join("new_panel_link.txt").exists());
        let t = cops_auth::Token::from_file(&e.co.join("web.token"));
        assert!(
            !t.authorized(&format!("token={OLD}"), None),
            "eski token düştü"
        );
    }

    #[test]
    fn mail_sent_needs_the_link_file_and_is_idempotent() {
        let e = env("mail");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_mail_sent(&r, 5).1, 1, "geçiş dosyası yok");
        assert_eq!(run_rotate(true, &r, &mut fixed(6)).1, 0);
        fs::remove_file(e.co.join("new_panel_link.txt")).unwrap();
        assert_eq!(
            run_mail_sent(&r, 5).1,
            1,
            "bağlantı dosyası yoksa posta gitmiş olamaz"
        );
        assert!(read(&e.co.join("web.token.prev")).ends_with("pending\n"));
        write_link(&r).unwrap();
        assert_eq!(run_mail_sent(&r, 5).1, 0);
        let first = read(&e.co.join("web.token.prev"));
        assert_eq!(run_mail_sent(&r, 99_999).1, 0);
        assert_eq!(
            read(&e.co.join("web.token.prev")),
            first,
            "ikinci çağrı süreyi uzatmaz"
        );
    }

    #[test]
    fn a_second_rotate_is_refused_while_the_previous_grace_file_exists() {
        let e = env("twice");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_rotate(true, &r, &mut fixed(7)).1, 0);
        let tok = read(&e.co.join("web.token"));
        let (out, code) = run_rotate(true, &r, &mut fixed(8));
        assert_eq!(code, 1, "{out}");
        assert_eq!(
            read(&e.co.join("web.token")),
            tok,
            "ikinci yenileme hiçbir şeyi değiştirmedi"
        );
    }

    #[test]
    fn dry_run_leaves_no_grace_or_link_files() {
        let e = env("drynone");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        assert_eq!(run_rotate(false, &r, &mut fixed(1)).1, 0);
        assert!(!e.co.join("web.token.prev").exists() && !e.co.join("new_panel_link.txt").exists());
    }

    #[test]
    fn refuses_loose_mode_symlink_and_empty() {
        let e = env("bad");
        let r = Roots {
            home: &e.home,
            claudeops_dir: &e.co,
        };
        let tf = e.co.join("web.token");
        fs::set_permissions(&tf, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(run_rotate(true, &r, &mut fixed(1)).1, 1);
        fs::set_permissions(&tf, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&tf, "\n").unwrap();
        assert_eq!(run_rotate(true, &r, &mut fixed(1)).1, 1);
        fs::remove_file(&tf).unwrap();
        std::os::unix::fs::symlink(e.co.join("hosts.json"), &tf).unwrap();
        assert_eq!(run_rotate(true, &r, &mut fixed(1)).1, 1);
    }

    #[test]
    fn redact_cmd_takes_old_token_from_caller() {
        let e = env("redact");
        let p = e.co.join("tunnel.log");
        let (out, code) = run_redact(&[p.display().to_string()], OLD);
        assert_eq!(code, 0);
        assert!(out.contains("2 geçiş temizlendi") && !out.contains(OLD));
        assert!(!fs::read_to_string(&p).unwrap().contains(OLD));
        assert_eq!(run_redact(&["x".into()], "kisa").1, 2);
        assert_eq!(run_redact(&["/yok/dosya".into()], OLD).1, 1);
    }
}
