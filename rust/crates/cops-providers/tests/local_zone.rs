//! Saat dilimsiz damga yerel dilimde Python `datetime.fromisoformat(s).timestamp()` ile aynı (yaz saati dahil).
//! Beklenen değerler CPython 3.10'dan. `TZ` süreç geneli: bu ikilide YALNIZ tek test var.

use cops_providers::bg_work::{iso_epoch, Zone};
use cops_providers::pyjson::Py;

extern "C" {
    fn tzset();
}

type Vector = (&'static str, &'static [(&'static str, Option<f64>)]);

const VECTORS: &[Vector] = &[
    (
        "Europe/Berlin",
        &[
            ("2026-01-15T12:00:00", Some(1768474800.0)),
            ("2026-07-15T12:00:00.250000", Some(1784109600.25)),
            ("2026-03-29T01:59:59", Some(1774745999.0)),
            // atlanan saat
            ("2026-03-29T02:00:00", Some(1774746000.0)),
            ("2026-03-29T02:30:00", Some(1774747800.0)),
            ("2026-03-29T03:00:00", Some(1774746000.0)),
            ("2026-10-25T01:59:59", Some(1792886399.0)),
            // iki kez yaşanan saat: erken olan
            ("2026-10-25T02:00:00", Some(1792886400.0)),
            ("2026-10-25T02:30:00", Some(1792888200.0)),
            ("2026-10-25T02:59:59", Some(1792889999.0)),
            ("2026-10-25T03:00:00", Some(1792893600.0)),
        ],
    ),
    (
        "Australia/Lord_Howe",
        &[
            ("2026-04-05T01:45:00", Some(1775313900.0)),
            ("2026-10-04T02:15:00", Some(1791042300.0)),
        ],
    ),
    (
        "America/Havana",
        &[
            ("2026-03-08T00:30:00", Some(1772947800.0)),
            ("2026-11-01T00:30:00", Some(1793507400.0)),
        ],
    ),
    (
        "Pacific/Apia",
        &[("2011-12-30T12:00:00", Some(1325282400.0))],
    ),
    (
        "Europe/Istanbul",
        &[
            ("2016-03-27T03:30:00", Some(1459042200.0)),
            ("2016-09-07T00:00:00", Some(1473195600.0)),
            ("2026-11-28T12:00:00", Some(1795856400.0)),
        ],
    ),
    (
        "UTC",
        &[
            ("0001-01-01T00:00:00", None),
            ("0001-01-02T00:00:00", Some(-62135510400.0)),
            ("9999-12-31T23:59:59", Some(253402300799.0)),
        ],
    ),
];

#[test]
fn naive_stamps_follow_the_local_zone_like_python() {
    let epoch = |s: &str| iso_epoch(&Py::Str(s.into()), Zone::Local);
    for (zone, rows) in VECTORS {
        assert!(
            std::path::Path::new("/usr/share/zoneinfo")
                .join(zone)
                .exists(),
            "tzdata yok: {zone}"
        );
        std::env::set_var("TZ", zone);
        // SAFETY: bu ikilide başka iş parçacığı ortamı okumuyor.
        unsafe { tzset() };
        for (stamp, want) in *rows {
            assert_eq!(epoch(stamp), *want, "{zone} {stamp}");
        }
    }
    // dilimli damga yerel dilimden etkilenmez
    assert_eq!(epoch("2026-10-25T02:30:00Z"), Some(1792895400.0));
}
