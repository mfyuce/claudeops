//! `cops-stewardd --status-file`: `/api/status` dökümünü okur. Döküm eskiyse HATA döner (R1-07): yazan iş durunca dosya geçerli JSON
//! olarak kalır ve motor saatlerce donmuş `running`/`busy`/`hosts[].ok` ile eylem uygulardı.
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Tek koşuda ve kısa aralıkta kabul edilen en büyük yaş.
pub const MIN_MAX_AGE_SECS: u64 = 180;

/// Aralığa göre yaş sınırı: üç tur, en az [`MIN_MAX_AGE_SECS`].
pub fn max_age(interval_secs: Option<u64>) -> Duration {
    Duration::from_secs((interval_secs.unwrap_or(0).saturating_mul(3)).max(MIN_MAX_AGE_SECS))
}

/// Dökümü okur. Yaş `mtime`dan (geleceğe düşen `mtime` taze sayılır). Hata metni sabittir (aynı neden her tick'te yeni olay olmasın).
pub fn read(path: &Path, max_age: Duration, now: SystemTime) -> Result<Value, String> {
    let err = |e: std::io::Error| format!("status file: {e}");
    let mtime = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map_err(err)?;
    if now.duration_since(mtime).unwrap_or_default() > max_age {
        return Err(format!(
            "status file: {} sn'den eski (dökümü yazan iş durmuş olabilir)",
            max_age.as_secs()
        ));
    }
    let text = std::fs::read_to_string(path).map_err(err)?;
    serde_json::from_str(&text).map_err(|e| format!("status file: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_dump_is_an_error_not_old_facts() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("status.json");
        std::fs::write(&p, r#"{"sessions": [], "hosts": []}"#).unwrap();
        let now = SystemTime::now();
        let age = max_age(Some(60));
        assert_eq!(age.as_secs(), 180);
        assert!(read(&p, age, now).is_ok());
        assert!(read(&p, age, now - Duration::from_secs(3600)).is_ok());
        let late = read(&p, age, now + Duration::from_secs(200)).unwrap_err();
        assert!(late.contains("eski"), "{late}");
        assert!(read(&p, max_age(Some(120)), now + Duration::from_secs(200)).is_ok());
        assert_eq!(max_age(None).as_secs(), MIN_MAX_AGE_SECS);
        assert!(read(&tmp.path().join("yok"), age, now).is_err());
        std::fs::write(&p, "{yarim").unwrap();
        assert!(read(&p, age, now).is_err());
    }
}
