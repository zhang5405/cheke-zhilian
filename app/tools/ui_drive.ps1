# Drives the real app window without stealing focus.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\ui_drive.ps1 -Steps <steps.json> -OutDir <dir>
#
# Finds buttons by their exact name through UI Automation and invokes them, waits for a
# button to become enabled or for a text to appear, captures the window with PrintWindow,
# and can dump the names of everything visible on the page.
#
# The steps file is a UTF-8 JSON array. Step kinds:
#   {"click": "button name", "timeout": 30}     invoke a button (default timeout 30s)
#   {"select": "prefix", "timeout": 30}         pick a Segmented option whose name starts with "prefix"
#   {"pick": "box name prefix", "option": "option name", "timeout": 30}
#                                               open a Select dropdown and choose one of its options
#   {"fill": "input name", "value": "text"}     type into an input box (named by its label or placeholder)
#   {"waitEnabled": "button name", "timeout": 60}
#   {"waitText": "some text", "timeout": 120}
#   {"shot": "file.png"}                        capture the window into OutDir
#   {"dump": "file.txt"}                        write visible control names into OutDir
#   {"sleep": 800}                              wait, milliseconds
#   {"restore": true}                           un-minimize the window if it is minimized
#   {"file": "C:\\full\\path.xlsx", "timeout": 30}
#                                               in a native Open dialog, type this path and press Open
#
# Keep this file ASCII-only: Windows PowerShell 5.1 reads BOM-less scripts as the system
# code page. Put every Chinese name in the steps JSON instead.
#
param(
  [Parameter(Mandatory=$true)][string]$Steps,
  [Parameter(Mandatory=$true)][string]$OutDir,
  [string]$Proc = "cheke-zhilian",
  [string]$WinClass = "Tauri Window",
  [int]$WindowTimeout = 300
)
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Drawing;
using System.Drawing.Imaging;
using System.Text;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll", EntryPoint = "SendMessageW", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageText(IntPtr h, uint msg, IntPtr w, string l);
  public static IntPtr Find(uint pid, string cls) {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid) {
        StringBuilder sb = new StringBuilder(256);
        GetClassName(h, sb, 256);
        if (sb.ToString() == cls) { found = h; return false; }
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static void Shot(IntPtr h, string path) {
    RECT r; GetWindowRect(h, out r);
    using (Bitmap bmp = new Bitmap(r.R - r.L, r.B - r.T, PixelFormat.Format32bppArgb)) {
      using (Graphics g = Graphics.FromImage(bmp)) {
        IntPtr dc = g.GetHdc();
        PrintWindow(h, dc, 2);
        g.ReleaseHdc(dc);
      }
      bmp.Save(path, ImageFormat.Png);
    }
  }
}
"@

# High-DPI screens: without this the capture is a zoomed crop of the top-left corner
[void][Win]::SetProcessDPIAware()

$AE = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]::Descendants
$Invoke = [System.Windows.Automation.InvokePattern]::Pattern

function Get-Hwnd {
  $deadline = (Get-Date).AddSeconds($WindowTimeout)
  while ((Get-Date) -lt $deadline) {
    foreach ($p in @(Get-Process -Name $Proc -ErrorAction SilentlyContinue)) {
      $h = [Win]::Find([uint32]$p.Id, $WinClass)
      if ($h -ne [IntPtr]::Zero) { return $h }
    }
    Start-Sleep -Milliseconds 500
  }
  throw "window of $Proc / $WinClass not found"
}

function Find-ByName($root, [string]$name, [string[]]$types, [int]$timeout) {
  # antd puts a space between two Chinese characters on a button ("保 存"), so compare with
  # all whitespace removed on both sides
  $wanted = ($name -replace '\s', '')
  $deadline = (Get-Date).AddSeconds($timeout)
  do {
    foreach ($e in $root.FindAll($Scope, [System.Windows.Automation.Condition]::TrueCondition)) {
      $c = $e.Current
      $t = $c.ControlType.ProgrammaticName
      if (($types.Count -eq 0 -or $types -contains $t) -and ((($c.Name -replace '\s', '') -eq $wanted) -or ($c.Name -eq $name))) {
        return $e
      }
    }
    Start-Sleep -Milliseconds 300
  } while ((Get-Date) -lt $deadline)
  return $null
}

function Find-Input($root, [string]$name, [int]$timeout) {
  $wanted = ($name -replace '\s', '')
  $deadline = (Get-Date).AddSeconds($timeout)
  do {
    $all = $root.FindAll($Scope, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($mode in @("exact", "prefix")) {
      foreach ($e in $all) {
        $c = $e.Current
        $t = $c.ControlType.ProgrammaticName
        if ($t -ne "ControlType.Edit" -and $t -ne "ControlType.ComboBox") { continue }
        $n = ($c.Name -replace '\s', '')
        if (($mode -eq "exact" -and $n -eq $wanted) -or ($mode -eq "prefix" -and $n.StartsWith($wanted))) { return $e }
      }
    }
    Start-Sleep -Milliseconds 300
  } while ((Get-Date) -lt $deadline)
  return $null
}

function Select-ByPrefix($root, [string]$prefix, [int]$timeout) {
  $deadline = (Get-Date).AddSeconds($timeout)
  do {
    $all = $root.FindAll($Scope, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($e in $all) {
      $c = $e.Current
      if ($c.ControlType.ProgrammaticName -eq "ControlType.RadioButton" -and $c.Name.StartsWith($prefix)) {
        $e.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        return $c.Name
      }
    }
    Start-Sleep -Milliseconds 300
  } while ((Get-Date) -lt $deadline)
  return $null
}

function Is-Enabled($e) {
  # The element's own IsEnabled is the reliable one inside WebView2
  return [bool]$e.Current.IsEnabled
}

$hwnd = Get-Hwnd
$root = $AE::FromHandle($hwnd)
# Windows PowerShell 5.1 hands a JSON array over as one object; enumerate it explicitly
$stepList = Get-Content -Raw -Encoding UTF8 $Steps | ConvertFrom-Json
foreach ($s in $stepList) {
  $names = $s.PSObject.Properties.Name
  $timeout = if ($names -contains "timeout") { [int]$s.timeout } else { 30 }
  if ($names -contains "click") {
    $e = Find-ByName $root ([string]$s.click) @("ControlType.Button") $timeout
    if (-not $e) { throw "button not found: $($s.click)" }
    if (-not (Is-Enabled $e)) { throw "button disabled: $($s.click)" }
    $e.GetCurrentPattern($Invoke).Invoke()
    Write-Output "clicked: $($s.click)"
  }
  elseif ($names -contains "select") {
    $got = Select-ByPrefix $root ([string]$s.select) $timeout
    if (-not $got) { throw "option not found: $($s.select)" }
    Write-Output "selected: $got"
  }
  elseif ($names -contains "fill") {
    # Type into an input box named "fill". The box is named by its label, but the name may continue
    # with its placeholder ("模型名 填模型名，或者拉取"), so an exact match is tried first, then a prefix
    $e = Find-Input $root ([string]$s.fill) $timeout
    if (-not $e) { throw "input not found: $($s.fill)" }
    $e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue([string]$s.value)
    Write-Output "filled: $($s.fill)"
  }
  elseif ($names -contains "pick") {
    # Open the dropdown whose box name starts with "pick", then choose the option named "option"
    $deadline = (Get-Date).AddSeconds($timeout)
    $boxes = New-Object System.Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::ComboBox)
    $box = $null
    do {
      foreach ($e in $root.FindAll($Scope, $boxes)) {
        if ($e.Current.Name.StartsWith([string]$s.pick)) { $box = $e; break }
      }
      if ($box) { break }
      Start-Sleep -Milliseconds 300
    } while ((Get-Date) -lt $deadline)
    if (-not $box) { throw "dropdown not found: $($s.pick)" }
    $sel = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $exp = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
    $opened = $false
    foreach ($p in @($exp, $Invoke)) {
      try {
        $obj = $box.GetCurrentPattern($p)
        if ($p -eq $exp) { $obj.Expand() } else { $obj.Invoke() }
        $opened = $true
        break
      } catch {}
    }
    if (-not $opened) { throw "dropdown cannot be opened: $($s.pick)" }
    $opt = $null
    do {
      $cond = New-Object System.Windows.Automation.PropertyCondition($AE::NameProperty, [string]$s.option)
      foreach ($e in $root.FindAll($Scope, $cond)) {
        if ($e.Current.ControlType.ProgrammaticName -ne "ControlType.Text") { $opt = $e; break }
      }
      if ($opt) { break }
      Start-Sleep -Milliseconds 300
    } while ((Get-Date) -lt $deadline)
    if (-not $opt) { throw "option not found: $($s.option)" }
    $done = $false
    foreach ($p in @($sel, $Invoke, $exp)) {
      try {
        $obj = $opt.GetCurrentPattern($p)
        if ($p -eq $sel) { $obj.Select() } elseif ($p -eq $exp) { $obj.Expand() } else { $obj.Invoke() }
        $done = $true
        break
      } catch {}
    }
    if (-not $done) { throw "option cannot be activated: $($s.option) ($($opt.Current.ControlType.ProgrammaticName))" }
    Write-Output "picked: $($s.option)"
  }
  elseif ($names -contains "waitEnabled") {
    $deadline = (Get-Date).AddSeconds($timeout)
    $ok = $false
    do {
      $e = Find-ByName $root ([string]$s.waitEnabled) @("ControlType.Button") 2
      if ($e -and (Is-Enabled $e)) { $ok = $true; break }
      Start-Sleep -Milliseconds 300
    } while ((Get-Date) -lt $deadline)
    if (-not $ok) { throw "never enabled: $($s.waitEnabled)" }
    Write-Output "enabled: $($s.waitEnabled)"
  }
  elseif ($names -contains "waitText") {
    $e = Find-ByName $root ([string]$s.waitText) @() $timeout
    if (-not $e) { throw "text not found: $($s.waitText)" }
    Write-Output "text: $($s.waitText)"
  }
  elseif ($names -contains "restore") {
    if ([Win]::IsIconic($hwnd)) { [void][Win]::ShowWindow($hwnd, 9); Start-Sleep -Milliseconds 800; Write-Output "restored" }
  }
  elseif ($names -contains "sleep") { Start-Sleep -Milliseconds ([int]$s.sleep) }
  elseif ($names -contains "shot") {
    Start-Sleep -Milliseconds 500
    $path = Join-Path $OutDir ([string]$s.shot)
    [Win]::Shot($hwnd, $path)
    Write-Output ("shot: {0} ({1} bytes)" -f $s.shot, (Get-Item $path).Length)
  }
  elseif ($names -contains "dump") {
    $lines = New-Object System.Collections.Generic.List[string]
    $all = $root.FindAll($Scope, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($e in $all) {
      $c = $e.Current
      $t = $c.ControlType.ProgrammaticName
      if ($t -notin @("ControlType.Pane","ControlType.Group","ControlType.Custom","ControlType.Document")) {
        if ($c.Name) { $en = ""; if (-not $c.IsEnabled) { $en = " [disabled]" } }
        # Radio buttons and the like: also say whether they are the chosen one
        if ($c.Name) {
          try {
        $sp = $e.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
            if ($sp.Current.IsSelected) { $en += " [selected]" }
          } catch {}
        }
        if ($c.Name) { $lines.Add($t.Replace("ControlType.","") + " | " + $c.Name + $en) }
      }
    }
    [System.IO.File]::WriteAllLines((Join-Path $OutDir ([string]$s.dump)), $lines, (New-Object System.Text.UTF8Encoding($false)))
    Write-Output ("dump: {0} ({1} lines)" -f $s.dump, $lines.Count)
  }
  elseif ($names -contains "file") {
    # A native "Open" dialog is a separate top-level window (class #32770) of the same process.
    # Type the full path into its file-name box (AutomationId 1001 or 1148) and press the Open button (id 1).
    $deadline = (Get-Date).AddSeconds($timeout)
    $dlg = [IntPtr]::Zero
    do {
      foreach ($p in @(Get-Process -Name $Proc -ErrorAction SilentlyContinue)) {
        $dlg = [Win]::Find([uint32]$p.Id, "#32770")
        if ($dlg -ne [IntPtr]::Zero) { break }
      }
      if ($dlg -ne [IntPtr]::Zero) { break }
      Start-Sleep -Milliseconds 300
    } while ((Get-Date) -lt $deadline)
    if ($dlg -eq [IntPtr]::Zero) { throw "file dialog not found" }
    $droot = $AE::FromHandle($dlg)
    # Everything in that dialog shows up as a Pane with the same AutomationId (1148 for the file-name box,
    # 1 for the Open button), so tell them apart by class name
    $cond = New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, "Edit")
    $box = $null
    do {
      foreach ($e in $droot.FindAll($Scope, $cond)) {
        if ($e.Current.AutomationId -eq "1148") { $box = $e; break }
      }
      if (-not $box) { Start-Sleep -Milliseconds 300 }
    } while (-not $box -and (Get-Date) -lt $deadline)
    if (-not $box) { throw "file name box not found" }
    # The box supports no UI Automation input pattern, but it is a real Win32 edit control: write to its window
    $edit = [IntPtr]$box.Current.NativeWindowHandle
    if ($edit -eq [IntPtr]::Zero) { throw "file name box has no window" }
    [void][Win]::SendMessageText($edit, 0x000C, [IntPtr]::Zero, [string]$s.file)
    # WM_COMMAND with IDOK (1) is what the Open button sends; more reliable here than Invoke on a Pane
    [void][Win]::SendMessage($dlg, 0x0111, [IntPtr]1, [IntPtr]::Zero)
    Write-Output "file chosen"
  }
  elseif ($names -contains "close") {
    try { $root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close() } catch {}
    Write-Output "close requested"
  }
}
