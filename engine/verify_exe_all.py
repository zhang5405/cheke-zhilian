# -*- coding: utf-8 -*-
"""在独立目录下运行打包好的 exe：
   1) 正常自检（沿用现有本地库）
   2) 全新电脑自检（LOCALAPPDATA 指向空目录，跑完整首次扫描）
"""
import os
import shutil
import subprocess
import tempfile
import time

ISO = os.path.join(tempfile.gettempdir(), "wx_iso_test")
EXE = os.path.join(ISO, "微信记录导出.exe")
LOG = os.path.join(tempfile.gettempdir(), "wxgui_exe_selftest.txt")
T = tempfile.gettempdir()


def run(tag, extra_env, out_name, timeout=600):
    env = dict(os.environ)
    env["WXGUI_SELFTEST"] = "1"
    env.pop("WXGUI_FRESH", None)
    env.update(extra_env)
    t0 = time.time()
    try:
        r = subprocess.run([EXE], env=env, timeout=timeout,
                           capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
        rc = r.returncode
    except subprocess.TimeoutExpired:
        rc = "TIMEOUT"
    dt = time.time() - t0
    time.sleep(0.6)
    dst = os.path.join(T, out_name)
    if os.path.isfile(LOG):
        shutil.copy2(LOG, dst)
    print("%-8s 退出码=%s 耗时 %.1fs 日志->%s" % (tag, rc, dt, dst), flush=True)
    return dst


# 每次从工程 dist\ 拷最新 exe 进独立目录（目录可能已被清掉）
SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "dist", "微信记录导出.exe")
os.makedirs(ISO, exist_ok=True)
if os.path.isfile(SRC):
    shutil.copy2(SRC, EXE)

print("exe:", EXE, os.path.getsize(EXE) if os.path.isfile(EXE) else "NOT FOUND")
print("独立目录内容:", os.listdir(ISO))
print()

run("正常自检", {}, "st_normal.txt")

fresh = os.path.join(T, "wx_fresh_exe")
shutil.rmtree(fresh, ignore_errors=True)
os.makedirs(fresh, exist_ok=True)
run("全新电脑", {"WXGUI_FRESH": "1", "LOCALAPPDATA": fresh}, "st_fresh.txt")

print()
print("=== 全新电脑场景生成的本地库 ===")
v = os.path.join(fresh, "YichenWeChatVault")
if os.path.isdir(v):
    for root, dirs, files in os.walk(v):
        d = root[len(v):].count(os.sep)
        if d > 1:
            dirs[:] = []
            continue
        print("  ", root.replace(v, "…"), "->", len(files), "files")
print("DONE")
