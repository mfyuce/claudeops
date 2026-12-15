//! `chat_remote.PanelTransport` karşılığı: YEREL panelden (`host=<ad>` yönlendirmesiyle) uzak shell oturumu. Python `H.proxy_*` yerine yerel panelin
//! kendi uçları çağrılır (panel `host` verilince uzağa vekiller); hata dizgeleri Python'un `RuntimeError: ...` metnine yakın (≤150 karakter).
use crate::client::{urlencode, Client};
use cops_periodic::chat_pull::Transport;
use serde_json::Value;

pub struct PanelTransport {
    pub client: Client,
    pub host: String,
    pub session: String,
}

fn cut(s: String) -> String {
    s.chars().take(150).collect()
}

impl PanelTransport {
    fn get_json(&self, path: &str, extra: &[(&str, &str)]) -> Result<Value, String> {
        let mut q = vec![
            ("name", self.session.as_str()),
            ("lang", "en"),
            ("host", self.host.as_str()),
        ];
        q.extend_from_slice(extra);
        let r = self
            .client
            .request("GET", &format!("{path}?{}", urlencode(&q)), None)
            .map_err(|e| cut(format!("RuntimeError: {path}: {e}")))?;
        serde_json::from_slice(&r.body)
            .map_err(|_| cut(format!("RuntimeError: {path}: http {}", r.status)))
    }

    fn list(&self, path: &str) -> Result<Value, String> {
        let extra: Vec<(&str, &str)> = if path.is_empty() {
            vec![]
        } else {
            vec![("path", path)]
        };
        let r = self.get_json("/api/files/list", &extra)?;
        if r.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(cut(format!("RuntimeError: files/list: {r}")));
        }
        Ok(r)
    }
}

impl Transport for PanelTransport {
    fn send(&self, cmd: &str) -> Result<(), String> {
        let body =
            serde_json::json!({"name": self.session, "text": cmd, "auto": true, "host": self.host});
        let r = self
            .client
            .request("POST", "/api/term/input", Some(body.to_string().as_bytes()))
            .map_err(|e| cut(format!("RuntimeError: term/input: {e}")))?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(())
        } else {
            Err(cut(format!("RuntimeError: term/input: {v}")))
        }
    }

    fn idle(&self) -> Result<bool, String> {
        let r = self.get_json("/api/term/output", &[])?;
        let text = cops_tmux::strip_ansi(r.get("text").and_then(Value::as_str).unwrap_or(""));
        let last = text
            .trim_end()
            .split('\n')
            .rfind(|l| !l.trim().is_empty())
            .map(str::to_string);
        let ok = r.get("ok").and_then(Value::as_bool) == Some(true);
        let re = regex::Regex::new(r"[$#%>] ?$").unwrap();
        Ok(ok && last.is_some_and(|l| re.is_match(&format!("{} ", l.trim_end()))))
    }

    fn root(&self) -> Result<String, String> {
        let r = self.list("")?;
        r.get("path")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "KeyError: 'path'".into())
    }

    fn listing(&self, root: &str) -> Result<Vec<String>, String> {
        let r = self.list(root)?;
        Ok(r.get("entries")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|e| e.get("is_dir").and_then(Value::as_bool) != Some(true))
                    .filter_map(|e| e.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn download(&self, root: &str, name: &str, dest: &str) -> Result<u64, String> {
        let path = format!("{}/{name}", root.trim_end_matches('/'));
        let q = urlencode(&[
            ("name", &self.session),
            ("path", &path),
            ("lang", "en"),
            ("host", &self.host),
        ]);
        let r = self
            .client
            .request("GET", &format!("/api/files/download?{q}"), None)
            .map_err(|e| cut(format!("RuntimeError: files/download: {e}")))?;
        if r.body.is_empty() || r.status != 200 {
            return Err(cut(format!(
                "RuntimeError: files/download: HTTP {}",
                r.status
            )));
        }
        if let Some(d) = std::path::Path::new(dest)
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
        {
            std::fs::create_dir_all(d).map_err(|e| format!("OSError: {e}"))?;
        }
        let tmp = format!("{dest}.part");
        std::fs::write(&tmp, &r.body)
            .and_then(|_| std::fs::rename(&tmp, dest))
            .map_err(|e| format!("OSError: {e}"))?;
        Ok(r.body.len() as u64)
    }
}

/// Yerel panelin dinlediği adres (`copsd` dış adresi; ön sunucu kapalıyken Python aynı adreste): `PanelTransport` buraya konuşur, `host=` ile uzağa vekiller.
pub const PANEL_ADDR: &str = "127.0.0.1:8765";

/// `chat_backup` bağı: yerel döküm + rclone (`RealSys`) + panel aktarımı. Token `<durum dizini>/web.token`dan istek anında okunur; dosya yoksa
/// `remote_pull` hata olarak raporlanır. copsd (zamanlayıcı) ve `cops-rs periodic rust-run chat_backup` (kuru koşu) AYNI bağı kullanır.
pub fn chat_hooks(
    state_dir: &std::path::Path,
    home: &str,
    repo: &str,
) -> cops_periodic::exec::ChatHooks {
    let mut c = cops_periodic::exec::ChatHooks::system(home, repo);
    let token = state_dir.join("web.token");
    let dump = cops_periodic::chat_dump::LocalDump::for_home(home)
        .with_claudeops_dir(&state_dir.to_string_lossy())
        .with_rclone(
            Box::new(cops_periodic::chat_backup_run::RealSys::default()),
            &c.hostname,
        )
        .with_transport(Box::new(move |host, session| {
            let addr: std::net::SocketAddr = PANEL_ADDR.parse().expect("sabit adres");
            Box::new(PanelTransport {
                client: Client::new(addr, token.clone()),
                host: host.to_string(),
                session: session.to_string(),
            })
        }));
    c.hooks = Box::new(dump);
    c
}
