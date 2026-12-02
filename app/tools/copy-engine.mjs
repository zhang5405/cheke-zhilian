// 把打好的微信导入引擎拷成 Tauri 要的「随行程序」(sidecar)。
//
// 来源只有一处：..\engine\dist\微信记录导出.exe（引擎工具那边重新打包了，这里跟着变）。
// 目标：src-tauri\binaries\cheke-engine-x86_64-pc-windows-msvc.exe。Tauri 打包时把它装到主程序旁边，
// 改名成 cheke-engine.exe；编译时也会拷一份到输出目录，开发模式同样能找到。
//
// 来源没变（大小和修改时间都一样）就不重复拷。
//   node tools/copy-engine.mjs             找不到来源只提醒一句（开发时用）
//   node tools/copy-engine.mjs --required  找不到来源就报错退出（打包前用，装出来的包不能没有引擎）
import { copyFileSync, existsSync, mkdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const required = process.argv.includes("--required");
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = join(root, "..", "engine", "dist", "微信记录导出.exe");
const target = join(root, "src-tauri", "binaries", "cheke-engine-x86_64-pc-windows-msvc.exe");

if (!existsSync(source)) {
  if (required) {
    console.error(`找不到导入引擎：${source}\n先在 engine 目录里把引擎打包好，再来打安装包。`);
    process.exit(1);
  }
  console.warn(`提醒：没找到导入引擎（${source}），开发模式下扫描和导入用不了，别的功能不受影响。`);
  process.exit(0);
}

const same = existsSync(target) && statSync(target).size === statSync(source).size &&
  statSync(target).mtimeMs === statSync(source).mtimeMs;
if (same) {
  console.log("导入引擎已经是最新的，不用再拷。");
} else {
  mkdirSync(dirname(target), { recursive: true });
  copyFileSync(source, target);
  console.log(`导入引擎已拷到 ${target}`);
}
