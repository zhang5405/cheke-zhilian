# Runs a cargo test binary with the speech-engine DLLs next to it.
#
# Tauri puts test binaries in <target>\debug\build\<crate>\<hash>\out\, while the sherpa-onnx
# build script copies its runtime DLLs (onnxruntime.dll, sherpa-onnx-c-api.dll, ...) into
# <target>\debug\. Windows looks in System32 before PATH, and some other software leaves an
# onnxruntime.dll there (wrong version -> the test process dies with 0xC000007B before main).
# Copying the DLLs next to the test binary makes the exe directory win.
#
# Wired up in .cargo\config.toml ([target.x86_64-pc-windows-msvc] runner = ...).
# Keep this file ASCII-only: Windows PowerShell 5.1 reads BOM-less scripts as the system code page.
param(
  [Parameter(Mandatory=$true)][string]$Exe,
  [Parameter(ValueFromRemainingArguments=$true)][string[]]$Rest
)
$ErrorActionPreference = "Stop"
$exeDir = Split-Path -Parent $Exe
# Walk up from the test binary to the profile directory (debug or release) that holds the DLLs
$libDir = $null
$dir = $exeDir
while ($dir -and -not $libDir) {
  $parent = Split-Path -Parent $dir
  if ((Split-Path -Leaf $dir) -eq "debug" -or (Split-Path -Leaf $dir) -eq "release") { $libDir = $dir }
  if ($parent -eq $dir) { break }
  $dir = $parent
}
if ($libDir) {
  foreach ($name in @("onnxruntime.dll", "onnxruntime_providers_shared.dll", "sherpa-onnx-c-api.dll", "sherpa-onnx-cxx-api.dll")) {
    $source = Join-Path $libDir $name
    # The real app (cheke-zhilian.exe) already lives next to the DLLs: nothing to copy then
    if ((Test-Path $source) -and ((Split-Path -Parent $source) -ne $exeDir)) {
      Copy-Item $source (Join-Path $exeDir $name) -Force
    }
  }
}
& $Exe @Rest
exit $LASTEXITCODE
