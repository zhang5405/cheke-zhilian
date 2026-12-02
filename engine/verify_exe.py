# -*- coding: utf-8 -*-
"""验证 exe：启动 GUI、按窗口标题查找主窗口、然后关闭全部相关进程。
结果写 %TEMP%\\wxgui_exe_gui.txt"""
import ctypes
import os
import subprocess
import tempfile
import time
from ctypes import wintypes

HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.path.join(HERE, "dist", "微信记录导出.exe")
LOG = os.path.join(tempfile.gettempdir(), "wxgui_exe_gui.txt")
_out = []


def P(*a):
    _out.append(" ".join(str(x) for x in a))
    with open(LOG, "w", encoding="utf-8") as f:
        f.write("\n".join(_out))


user32 = ctypes.windll.user32
WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)


def windows_with(sub, pid=None):
    found = []

    def cb(hwnd, _lp):
        n = user32.GetWindowTextLengthW(hwnd)
        if not n:
            return True
        buf = ctypes.create_unicode_buffer(n + 1)
        user32.GetWindowTextW(hwnd, buf, n + 1)
        title = buf.value
        if sub not in title:
            return True
        wpid = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if pid is not None and wpid.value != pid:
            return True
        rect = wintypes.RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rect))
        found.append({
            "title": title, "pid": wpid.value,
            "visible": bool(user32.IsWindowVisible(hwnd)),
            "size": (rect.right - rect.left, rect.bottom - rect.top),
        })
        return True

    user32.EnumWindows(WNDENUMPROC(cb), 0)
    return found


def procs_of(name):
    out = subprocess.run(["tasklist", "/FI", "IMAGENAME eq %s" % name, "/FO", "CSV", "/NH"],
                         capture_output=True, text=True, encoding="gbk", errors="replace")
    return [ln for ln in out.stdout.splitlines() if ln.strip() and "INFO:" not in ln]


P("exe:", EXE, "| %.1f MB" % (os.path.getsize(EXE) / 1024 / 1024))
subprocess.run(["taskkill", "/F", "/IM", "微信记录导出.exe"],
               capture_output=True, text=True)
time.sleep(0.5)

P("启动…")
subprocess.Popen([EXE], cwd=HERE)
t0 = time.time()
hit = None
while time.time() - t0 < 30:
    time.sleep(0.5)
    ws = windows_with("微信记录导出")
    vis = [w for w in ws if w["visible"] and w["size"][0] > 300]
    if vis:
        hit = (round(time.time() - t0, 1), vis)
        break

if hit:
    el, ws = hit
    P("✓ %.1fs 后主窗口出现" % el)
    for w in ws:
        P("   标题=%r  PID=%d  可见=%s  尺寸=%s" % (w["title"], w["pid"], w["visible"], w["size"]))
    # 观察是否持续存活（说明事件循环在跑，没有崩）
    alive_checks = []
    for _ in range(6):
        time.sleep(1)
        alive_checks.append(bool(windows_with("微信记录导出")))
    P("   6 秒内窗口持续存在:", alive_checks)
    lines = procs_of("微信记录导出.exe")
    P("   相关进程数:", len(lines))
else:
    P("✗ 30 秒内未出现主窗口")
    P("   残留窗口:", windows_with("微信记录导出"))
    P("   相关进程:", procs_of("微信记录导出.exe"))

subprocess.run(["taskkill", "/F", "/IM", "微信记录导出.exe"], capture_output=True, text=True)
time.sleep(0.8)
P("清理后残留:", procs_of("微信记录导出.exe"))
P("DONE")
