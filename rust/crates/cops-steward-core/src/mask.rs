//! Soru/cevap kaydında parola maskeleme: süzgeç `cops-credmask` crate'indedir (review raporuyla ortak).

/// py: _secret_like
pub fn secret_like(value: &str) -> bool {
    cops_credmask::secret_like(value)
}

/// py: _mask_credentials
pub fn mask_credentials(text: &str) -> String {
    cops_credmask::mask_credentials(text)
}

#[cfg(test)]
mod tests {
    use crate::consts_gen::{CRED_MASK, P_CRED_SAME_MARK, P_CRED_SYMBOLS};

    /// Ortak crate'in sabitleri Python'dan üretilenlerle aynı kalmalı.
    #[test]
    fn constants_match_python() {
        assert_eq!(cops_credmask::CRED_MASK, CRED_MASK);
        assert_eq!(cops_credmask::P_CRED_SAME_MARK, P_CRED_SAME_MARK);
        assert_eq!(cops_credmask::P_CRED_SYMBOLS, P_CRED_SYMBOLS);
    }

    /// Üç kayıt noktası (soru + detay, sonradan detay, cevap) ve seçenekler maskeli yazar.
    ///
    /// py: test_steward_cred_mask.MaskRecords.test_question_and_answer_are_masked_on_record
    #[test]
    fn store_never_keeps_raw_password() {
        use crate::store::{add_question_ex, answer_question, set_question_detail, Ask, Minted, Reply};
        let mut mint = || Minted { id: "q1".to_string(), key: "k".to_string() };
        let options = serde_json::json!(["password: Zz9!uydurma0", "yok"]);
        let mut qs = Vec::new();
        let ask = Ask {
            project: "alpha",
            text: "Sunucu parola: Zz9!uydurma1 doğru mu?",
            source: "s",
            options: &options,
            routine: false,
            detail: "",
        };
        assert!(add_question_ex(&mut qs, ask, 1.0, &mut mint).is_ok());
        assert!(set_question_detail(&mut qs, "q1", "pwd u Abc12345"));
        let reply =
            Reply { question_id: "q1", answer: "evet, password: Yy8!uydurma2", by: "owner_panel", ..Reply::default() };
        assert!(answer_question(&mut qs, reply, 2.0, &mut mint).is_ok());
        let raw = format!("{qs:?}");
        assert!(!raw.contains("uydurma") && !raw.contains("Abc12345"), "{raw}");
        assert_eq!(raw.matches(CRED_MASK).count(), 4);
    }
}
