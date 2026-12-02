# 导入引擎（微信记录导出）

从本机正在运行的微信（Windows 4.x）里取出数据库密钥、解密数据库、建立索引，按联系人导出聊天记录。两种用法：

- **命令行**：`python engine_cli.py --scan --out <dir>` / `--export --out <dir> --contact-ids ...`，主程序（`app/`）走这条，两边只靠输出目录里的 JSON 文件和退出码通信。
- **图形界面**：`python main.py`，可以单独当「微信记录导出工具」使用，支持导出 Markdown / HTML / 纯文本 / Word。

## 构建

```powershell
pip install -r requirements.txt
pip install pyinstaller
pyinstaller 微信记录导出.spec     # 产物：dist/微信记录导出.exe
```

## 自测

```powershell
python selftest.py                # 不需要真实微信数据
python test_engine_cli.py         # 命令行协议自测
```

`test_keyreuse.py` 需要真实数据，通过环境变量 `WX_DB_STORAGE`（微信 `db_storage` 目录）和 `WX_KEYS_JSON`（扫描出的密钥文件）指定；不设置时自动跳过。

## 说明文档

`换电脑使用说明.md`：在另一台电脑上使用、快照搬迁、常见报错排查。

## 许可

GPL-3.0（图形界面使用 PyQt6）。详见仓库根目录 `LICENSE`。
