//! 测试用的临时文件。
//!
//! 单元测试会在系统临时目录里建测试数据库、导出目录。以前每个测试各建各的，用完有的删、有的不删，
//! 跑一次留十几个，攒了几百兆。现在都从这里要路径：每个测试程序第一次要路径时，先把以前留下的清掉。
//! 判法是「名字是测试起的那种，而且十分钟没动过」——刚建的、别的测试程序正在用的都还在动，不会碰。

#![cfg(test)]

use std::{fs, path::PathBuf, time::{Duration, SystemTime}};

static SWEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 系统临时目录下的一个路径，相当于以前的 `std::env::temp_dir().join(名字)`。
/// 每个测试程序第一次要路径时顺手清一次
pub fn temp(name: impl AsRef<std::path::Path>) -> PathBuf {
    sweep_once();
    std::env::temp_dir().join(name)
}

/// 把以前留下的清掉。每个测试程序只清一次
pub fn sweep_once() {
    use std::sync::atomic::Ordering;
    if SWEPT.swap(true, Ordering::SeqCst) {
        return;
    }
    let Ok(entries) = fs::read_dir(std::env::temp_dir()) else { return };
    let cutoff = SystemTime::now() - Duration::from_secs(600);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_test_leftover(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if modified >= cutoff {
            continue;
        }
        if meta.is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        } else {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 是不是单元测试留下的：`cheke_` 开头，名字里带 `_test_`，或者是扫描测试、本机转写测试起的那种
fn is_test_leftover(name: &str) -> bool {
    name.starts_with("cheke_")
        && (name.contains("_test_") || name.starts_with("cheke_scan_") || name.starts_with("cheke_local_asr_"))
}

#[test]
fn leftover_names_are_recognized_and_real_folders_are_not() {
    for name in ["cheke_db_test_dedup_123.db", "cheke_import_test_full_7", "cheke_scan_fixture_9.json", "cheke_local_asr_dl_5"] {
        assert!(is_test_leftover(name), "{name}");
    }
    for name in ["cheke_sandbox2", "cheke_model_dl", "cheke.db", "other_db_test_1.db"] {
        assert!(!is_test_leftover(name), "{name}");
    }
    assert!(temp("cheke_x_test_y.db").starts_with(std::env::temp_dir()));
}
