Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class Tree {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder t, int n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] static extern IntPtr Long(IntPtr h, int i);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  struct R { public int l, t, r, b; }
  static void One(StringBuilder all, IntPtr h, int deep) {
    var c = new StringBuilder(200); GetClassName(h, c, 200); R r; GetWindowRect(h, out r);
    all.AppendFormat("{0}{1:x} [{2}] {3}x{4} at {5},{6} style {7:x} ex {8:x}{9}\n", new string(' ', deep * 2), h.ToInt64(), c, r.r - r.l, r.b - r.t, r.l, r.t, Long(h, -16).ToInt64(), Long(h, -20).ToInt64(), IsWindowVisible(h) ? "" : " hidden");
    if (deep > 1) return;
    for (var x = GetWindow(h, 5); x != IntPtr.Zero; x = GetWindow(x, 2)) One(all, x, deep + 1); }
  // The windows of the desktop, from front to back.
  public static string Desktop() { var all = new StringBuilder();
    EnumWindows((h, l) => { var c = new StringBuilder(200); GetClassName(h, c, 200); var n = c.ToString();
      if (n == "Progman" || (n == "WorkerW" && IsWindowVisible(h)) || n == "HomeHubWallpaper") One(all, h, 0); return true; }, IntPtr.Zero);
    return all.ToString(); }
}
"@
function Begin($what) {
  $i = New-Object System.Diagnostics.ProcessStartInfo "$PWD\target\debug\examples\show.exe", $what
  $i.UseShellExecute = $false; $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.CreateNoWindow = $true
  $i.EnvironmentVariables["HUB_WALLPAPER_MOVES"] = "1"
  $script:p = [System.Diagnostics.Process]::Start($i)
  $script:said = $p.StandardOutput.ReadToEndAsync()
  $script:say = New-Object System.IO.StreamWriter($p.StandardInput.BaseStream, (New-Object System.Text.UTF8Encoding $false)); $say.AutoFlush = $true
}
function Say($line) { "> $line"; $say.WriteLine($line) }
function End { $say.Close(); if (!$p.WaitForExit(6000)) { "it does not end"; $p.Kill() }; "exit $($p.ExitCode)"; $all = $said.Result; $all.Substring(0, [Math]::Min(20000, $all.Length)) }
# How much of one processor it takes, over so many seconds.
function Load($seconds) { $p.Refresh(); $a = $p.TotalProcessorTime; Wait $seconds; $p.Refresh(); "load: {0:0.0} % of one processor, {1:0} MB" -f ((($p.TotalProcessorTime - $a).TotalSeconds) / $seconds * 100), ($p.PrivateMemorySize64 / 1MB) }
