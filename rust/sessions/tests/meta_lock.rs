//! Plan 5.2 point 1: a change of one record is a read and a write, and no other
//! change may run between them.

use marvin_base::paths::DataDir;
use marvin_sessions::meta::{Seed, read_session_meta, update_session_meta, upsert_session_meta};
use serde_json::json;

#[test]
fn concurrent_changes_of_one_record_all_survive() {
    let home = tempfile::tempdir().expect("temp");
    let data = DataDir(home.path().to_path_buf());
    let seed = || Seed {
        work_dir: "/p".into(),
        tree: json!({"mode": "shared"}),
        posture: json!({"model": "m"}),
    };
    upsert_session_meta(&data, "p", "s", seed(), &[], 1).expect("seed");

    let keys: Vec<String> = (0..16).map(|i| format!("field{i}")).collect();
    for round in 0..20 {
        std::thread::scope(|scope| {
            for (i, key) in keys.iter().enumerate() {
                let data = &data;
                scope.spawn(move || {
                    let patch = [(key.as_str(), Some(json!(round)))];
                    let written = if i % 2 == 0 {
                        update_session_meta(data, "p", "s", &patch, 2)
                    } else {
                        upsert_session_meta(data, "p", "s", seed(), &patch, 2)
                    };
                    assert!(written.expect("readable").is_some(), "a write failed");
                });
            }
        });
        let meta = read_session_meta(&data, "p", "s")
            .expect("readable")
            .expect("there");
        for key in &keys {
            assert_eq!(meta.get(key), Some(&json!(round)), "{key} was lost");
        }
    }
}
