# 本机语音识别要带的运行库

安装包里主程序旁边必须有的 4 个文件（`src-tauri\tauri.conf.json` 的 `bundle.resources`）：

| 文件 | 多大 |
|---|---|
| `onnxruntime.dll` | 17.8 MB |
| `onnxruntime_providers_shared.dll` | 0.1 MB |
| `sherpa-onnx-c-api.dll` | 5.5 MB |
| `sherpa-onnx-cxx-api.dll` | 0.8 MB |

- 来自 sherpa-onnx 2.0.3 的预编译包 `sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-lib.tar.bz2`（GitHub Releases），
  和 `Cargo.toml` 里 `sherpa-onnx = "=2.0.3"` 链接的是同一份。
- 许可：sherpa-onnx 是 Apache-2.0，onnxruntime 是 MIT，都可以随程序分发。
- 为什么要存一份：这 4 个文件平时是 sherpa-onnx 的构建脚本在编译时解到输出目录的，位置每台机器都不一样，
  打包工具找不到。所以拷一份到这儿，打包时从这儿带。
- **升了 `Cargo.toml` 里的 sherpa-onnx 版本，必须把新的 4 个文件换进这个目录。**
  不换的话单元测试 `the_bundled_dlls_are_the_ones_linked` 会失败。
