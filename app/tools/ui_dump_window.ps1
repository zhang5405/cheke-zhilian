# Dumps the UI Automation tree of a top-level window (default: the native dialog, class #32770) of a process.
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\ui_dump_window.ps1 [-Proc cheke-zhilian] [-Class "#32770"]
param(
  [string]$Proc = "cheke-zhilian",
  [string]$WinClass = "#32770"
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class Win2 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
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
}
"@
$AE = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]::Descendants
foreach ($p in @(Get-Process -Name $Proc -ErrorAction SilentlyContinue)) {
  $h = [Win2]::Find([uint32]$p.Id, $WinClass)
  if ($h -eq [IntPtr]::Zero) { continue }
  $root = $AE::FromHandle($h)
  Write-Output ("window pid={0} name={1}" -f $p.Id, $root.Current.Name)
  foreach ($e in $root.FindAll($Scope, [System.Windows.Automation.Condition]::TrueCondition)) {
    $c = $e.Current
    Write-Output ("{0} | id={1} | name={2} | class={3}" -f $c.ControlType.ProgrammaticName.Replace("ControlType.",""), $c.AutomationId, $c.Name, $c.ClassName)
  }
}
