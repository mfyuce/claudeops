//! Y6 (dalga 3): yazan uçlar gölgede koşturulamaz (tuşu iki kez gönderir); bunun yerine yalıtılmış ortamda iki tarafa AYNI
//! istek dizisi verilir ve her tarafın yan etki günlüğü (tmux komut dizisi, yazılan belge baytları, K5 olayları) satır satır
//! karşılaştırılır. Günlük biçimi çağıranın işi: her yan etki tek satır. Bu modül yalnız karşılaştırıcıdır.

/// Karşılaştırma kuralı: satır içindeki dalgalı parçalar (zaman damgası, pid) `normalize` ile atılır.
pub struct EffectRules {
    pub normalize: fn(&str) -> String,
}

impl Default for EffectRules {
    fn default() -> Self {
        EffectRules {
            normalize: |s| s.trim_end().to_string(),
        }
    }
}

/// Python ve Rust günlüklerini SIRAYLA karşılaştırır; fark yoksa boş. Her fark insan okur tek satırdır (ilk ayrışma, eksik ve
/// fazla satırlar). Sıra anlamlıdır (tmux komutları sırayla uygulanır).
pub fn compare_effects(python: &[String], rust: &[String], rules: &EffectRules) -> Vec<String> {
    let n = |v: &[String]| v.iter().map(|l| (rules.normalize)(l)).collect::<Vec<_>>();
    let (p, r) = (n(python), n(rust));
    let mut out = Vec::new();
    for (i, (a, b)) in p.iter().zip(r.iter()).enumerate() {
        if a != b {
            out.push(format!("yan etki {}: python {a:?} / rust {b:?}", i + 1));
            break;
        }
    }
    if p.len() != r.len() {
        out.push(format!(
            "yan etki sayısı: python {} / rust {}",
            p.len(),
            r.len()
        ));
        let (long, tag) = if p.len() > r.len() {
            (&p[r.len()..], "yalnız python")
        } else {
            (&r[p.len()..], "yalnız rust")
        };
        for l in long.iter().take(5) {
            out.push(format!("  {tag}: {l:?}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn equal_logs_pass_and_trailing_space_is_ignored() {
        let r = EffectRules::default();
        assert!(compare_effects(&v(&["a", "b "]), &v(&["a ", "b"]), &r).is_empty());
    }

    #[test]
    fn first_divergence_and_missing_lines_are_reported() {
        let r = EffectRules::default();
        let d = compare_effects(&v(&["a", "b", "c"]), &v(&["a", "x"]), &r);
        assert!(d[0].contains("yan etki 2"), "{d:?}");
        assert!(d.iter().any(|l| l.contains("yalnız python")), "{d:?}");
    }

    #[test]
    fn order_matters_and_normalizer_applies() {
        let r = EffectRules::default();
        assert!(!compare_effects(&v(&["a", "b"]), &v(&["b", "a"]), &r).is_empty());
        let r = EffectRules {
            normalize: |s| s.split('@').next().unwrap_or("").to_string(),
        };
        assert!(compare_effects(&v(&["send@123"]), &v(&["send@999"]), &r).is_empty());
    }
}
