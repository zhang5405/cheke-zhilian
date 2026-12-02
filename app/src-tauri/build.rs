use std::{fs, path::PathBuf};

fn main() {
    test_hooks_cfg();
    tauri_build::build();
    build_silk();
}

/// 测试桩的开关 `cheke_test_hooks`（认 CHEKE_TEST_DATA_DIR 这几个环境变量，见 lib.rs 的 `data_dir`）。
/// 调试构建和测试里开着，这样 `npm run tauri dev` 和 `cargo test` 能在沙盘里跑；
/// 正式构建只在开了 `test-env` 特性时才开，给用户打的安装包里没有这些测试桩
fn test_hooks_cfg() {
    println!("cargo:rustc-check-cfg=cfg(cheke_test_hooks)");
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    if debug || std::env::var_os("CARGO_FEATURE_TEST_ENV").is_some() {
        println!("cargo:rustc-cfg=cheke_test_hooks");
    }
}

/// 编 Skype 的 SILK 编解码器（微信语音的格式）。源码在 `third_party/silk`，BSD 协议。
///
/// 先把源码拷到编译输出目录再编：那边是纯英文路径。项目本身在中文路径下，
/// 微软的编译器碰上中文路径会出怪事（openssl 那次就是这样）。
/// ARM 汇编的那几个文件用不上，拷的时候就不带。
fn build_silk() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("third_party").join("silk");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("silk");
    let copy = |sub: &str| {
        let from = root.join(sub);
        let to = out.join(sub);
        fs::create_dir_all(&to).expect("建不出放 SILK 源码的目录");
        for entry in fs::read_dir(&from).expect("读不到 SILK 源码") {
            let path = entry.expect("读不到 SILK 源码").path();
            if path.extension().is_some_and(|ext| ext == "c" || ext == "h") {
                fs::copy(&path, to.join(path.file_name().unwrap())).expect("拷不了 SILK 源码");
            }
        }
    };
    copy("src");
    copy("interface");
    println!("cargo:rerun-if-changed={}", root.display());

    let mut sources: Vec<PathBuf> = fs::read_dir(out.join("src"))
        .expect("读不到 SILK 源码")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "c"))
        .collect();
    sources.sort();
    assert!(!sources.is_empty(), "third_party/silk/src 里没有 C 源码");

    let mut build = cc::Build::new();
    build
        .files(&sources)
        .include(out.join("interface"))
        .include(out.join("src"))
        .opt_level(2)
        // 这份 2006 年的代码在新的编译器上警告一大堆，都不碍事
        .flag_if_supported("-w")
        .flag_if_supported("/W0");
    build.compile("silk_sdk");
}
