Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$out = if ($env:LOOK_OUT) { $env:LOOK_OUT } else { "$PWD\look\out" }
Add-Type -ReferencedAssemblies System.Drawing @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Threading;
public static class Win {
  [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder t, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder t, int n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint c);
  [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] static extern IntPtr Long(IntPtr h, int i);
  struct R { public int l, t, r, b; }
  static Win() { SetProcessDpiAwarenessContext((IntPtr)(-4)); }
  public static void Move(int x, int y) { SetCursorPos(x, y); mouse_event(1, 0, 0, 0, IntPtr.Zero); Thread.Sleep(40); }
  public static void Click(int x, int y) { Move(x, y); Thread.Sleep(150); mouse_event(2, 0, 0, 0, IntPtr.Zero); Thread.Sleep(60); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
  public static void Right(int x, int y) { Move(x, y); Thread.Sleep(150); mouse_event(8, 0, 0, 0, IntPtr.Zero); Thread.Sleep(60); mouse_event(16, 0, 0, 0, IntPtr.Zero); }
  public static void Down(int x, int y) { Move(x, y); Thread.Sleep(150); mouse_event(2, 0, 0, 0, IntPtr.Zero); Thread.Sleep(60); }
  public static void Up() { mouse_event(4, 0, 0, 0, IntPtr.Zero); }
  public static void Glide(int x, int y, int tox, int toy, int steps) { for (int i = 1; i <= steps; i++) { SetCursorPos(x + (tox - x) * i / steps, y + (toy - y) * i / steps); Thread.Sleep(16); } }
  public static void Wheel(int d) { mouse_event(0x800, 0, 0, d, IntPtr.Zero); }
  public static void Keys(params int[] ks) { foreach (int k in ks) keybd_event((byte)k, 0, 0, IntPtr.Zero); Thread.Sleep(50); Array.Reverse(ks); foreach (int k in ks) keybd_event((byte)k, 0, 2, IntPtr.Zero); }
  public static void Hold(int k) { keybd_event((byte)k, 0, 0, IntPtr.Zero); Thread.Sleep(60); }
  public static void Let(int k) { keybd_event((byte)k, 0, 2, IntPtr.Zero); Thread.Sleep(60); }
  public static int[] Rect(string title) { int[] found = null;
    EnumWindows((h, l) => { if (found != null || !IsWindowVisible(h)) return true;
      var t = new StringBuilder(200); GetWindowText(h, t, 200); if (t.ToString() != title) return true;
      R r; GetWindowRect(h, out r); found = new[] { r.l, r.t, r.r - r.l, r.b - r.t }; return true; }, IntPtr.Zero);
    return found; }
  public static int[] Front() { R r; GetWindowRect(GetForegroundWindow(), out r); return new[] { r.l, r.t, r.r - r.l, r.b - r.t }; }
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool Set(uint a, int b, IntPtr c, uint f);
  // How large everything is: so many steps from what Windows recommends.
  public static bool Scale(int steps) { return Set(0x9F, steps, IntPtr.Zero, 1); }
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int how);
  // Out of the way with all windows of a class.
  public static void Hide(string name) { EnumWindows((h, l) => { var c = new StringBuilder(200); GetClassName(h, c, 200);
    if (IsWindowVisible(h) && c.ToString() == name) ShowWindow(h, 11); return true; }, IntPtr.Zero); }
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  // Closes every window of a program that has a title and is on the taskbar, or only the one with this title.
  public static string CloseAll(int process, string title) { var said = new StringBuilder();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p != process || !IsWindowVisible(h)) return true;
      var t = new StringBuilder(200); GetWindowText(h, t, 200); if (t.Length == 0 || (title != null && t.ToString() != title)) return true;
      if ((Long(h, -20).ToInt64() & 0x80) != 0) return true;
      said.Append(t + "; "); PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); return true; }, IntPtr.Zero);
    return said.ToString(); }
  public static string List() {
    var all = new StringBuilder(); var front = GetForegroundWindow();
    EnumWindows((h, l) => { if (!IsWindowVisible(h)) return true;
      var t = new StringBuilder(200); GetWindowText(h, t, 200); var c = new StringBuilder(200); GetClassName(h, c, 200);
      R r; GetWindowRect(h, out r); uint p; GetWindowThreadProcessId(h, out p);
      if (r.r - r.l < 2) return true;
      all.AppendFormat("{0,8:x} {1,6} {2}x{3} at {4},{5} style {6:x} ex {7:x} owner {8:x} [{9}] {10}{11}\n", h.ToInt64(), p, r.r - r.l, r.b - r.t, r.l, r.t, Long(h, -16).ToInt64(), Long(h, -20).ToInt64(), GetWindow(h, 4).ToInt64(), c, t, h == front ? "   <- in front" : ""); return true; }, IntPtr.Zero);
    return all.ToString(); }
}
"@
function Shot($name, $quality = 82) {
  $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($s.Location, [System.Drawing.Point]::Empty, $s.Size)
  $e = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | ? { $_.MimeType -eq 'image/jpeg' }
  $p = New-Object System.Drawing.Imaging.EncoderParameters 1
  $p.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality, [long]$quality)
  $b.Save("$out\$name.jpg", $e, $p); $g.Dispose(); $b.Dispose()
}
function Wait($s) { Start-Sleep -Milliseconds ([int]($s * 1000)) }
# The middle of a window with this title.
function Middle($title) { $r = [Win]::Rect($title); if (!$r) { "no window $title"; return }; ,@([int]($r[0] + $r[2] / 2), [int]($r[1] + $r[3] / 2)) }
function Names($what) { "--- $what"; [Win]::List() -split "`n" | % { if ($_ -match '^\s*(\S+)\s+(\d+) (\S+) at (\S+) .*\[(.*?)\] (.*)$') { "$($matches[2]) $($matches[3]) at $($matches[4]) [$($matches[5])] $($matches[6])" } } }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase @"
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading; using System.Windows.Automation;
public static class Bar {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  static void Click(int x, int y) { SetCursorPos(x, y); mouse_event(1, 0, 0, 0, IntPtr.Zero); Thread.Sleep(200); mouse_event(2, 0, 0, 0, IntPtr.Zero); Thread.Sleep(60); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
  struct R { public int l, t, r, b; }
  public static int[] Field() {
    var f = FindWindowEx(FindWindow("Shell_TrayWnd", null), IntPtr.Zero, "HomeHubTaskbarField", null);
    if (f == IntPtr.Zero || !IsWindowVisible(f)) return null;
    R r; GetWindowRect(f, out r); return new[] { r.l, r.t, r.r, r.b }; }
  public class One { public string Name, Id; public int L, T, Right, B; public override string ToString() { return L + "-" + Right + " " + Name + " (" + Id + ")"; } }
  public static List<One> Buttons() {
    var ask = new CacheRequest(); ask.Add(AutomationElement.BoundingRectangleProperty); ask.Add(AutomationElement.NameProperty); ask.Add(AutomationElement.AutomationIdProperty);
    var all = new List<One>();
    using (ask.Activate()) {
      var bar = AutomationElement.FromHandle(FindWindow("Shell_TrayWnd", null));
      foreach (AutomationElement e in bar.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Button))) {
        var r = e.Cached.BoundingRectangle; if (r.IsEmpty) continue;
        all.Add(new One { Name = e.Cached.Name, Id = e.Cached.AutomationId, L = (int)r.Left, T = (int)r.Top, Right = (int)r.Right, B = (int)r.Bottom }); } }
    return all; }
  // Watches for so many seconds, and says when the field moves, and how long it lies over a button.
  public static string Watch(double seconds) {
    var said = new StringBuilder(); var clock = Stopwatch.StartNew(); string last = null; double since = -1, worst = 0; string over = null; int looks = 0;
    while (clock.Elapsed.TotalSeconds < seconds) {
      var f = Field(); List<One> all; try { all = Buttons(); } catch (Exception e) { said.AppendLine("cannot look: " + e.Message); Thread.Sleep(50); continue; }
      looks++; double now = clock.Elapsed.TotalSeconds;
      string at = f == null ? "hidden" : f[0] + "-" + f[2];
      int end = 0; One hit = null;
      foreach (var b in all) { if (f != null && b.L < f[2] && b.Right > f[0]) hit = b; if (f != null && b.Right <= f[0]) end = Math.Max(end, b.Right); }
      if (at != last) { said.AppendFormat("{0,6:0.00} field {1}, {2} buttons, the one before it ends at {3}\n", now, at, all.Count, end); last = at; }
      if (hit != null && since < 0) { since = now; over = hit.ToString(); }
      if (hit == null && since >= 0) { said.AppendFormat("{0,6:0.00} lay over {1} for {2:0.00} s\n", now, over, now - since); worst = Math.Max(worst, now - since); since = -1; }
      Thread.Sleep(20); }
    if (since >= 0) { said.AppendFormat("still over {0} after {1:0.00} s\n", over, clock.Elapsed.TotalSeconds - since); worst = Math.Max(worst, clock.Elapsed.TotalSeconds - since); }
    said.AppendFormat("{0} looks, worst {1:0.00} s\n", looks, worst); return said.ToString(); }
  // The same, and what the taskbar itself tells whoever listens to it.
  public static string Listen(double seconds) {
    var said = new StringBuilder(); var clock = Stopwatch.StartNew(); var bar = AutomationElement.FromHandle(FindWindow("Shell_TrayWnd", null));
    StructureChangedEventHandler heard = (o, e) => { lock (said) said.AppendFormat("{0,6:0.00} told: {1}\n", clock.Elapsed.TotalSeconds, e.StructureChangeType); };
    AutomationPropertyChangedEventHandler moved = (o, e) => { lock (said) said.AppendFormat("{0,6:0.00} told: {1} of {2}\n", clock.Elapsed.TotalSeconds, e.Property.ProgrammaticName, ((AutomationElement)o).Current.Name); };
    Automation.AddStructureChangedEventHandler(bar, TreeScope.Subtree, heard);
    Automation.AddAutomationPropertyChangedEventHandler(bar, TreeScope.Subtree, moved, AutomationElement.BoundingRectangleProperty, AutomationElement.NameProperty);
    int count = -1, end = 0; string at = null;
    while (clock.Elapsed.TotalSeconds < seconds) {
      var all = Buttons(); var f = Field(); int last = 0; foreach (var b in all) if (b.Id.StartsWith("Window") || b.Id.StartsWith("Appid")) last = Math.Max(last, b.Right);
      var now = f == null ? "hidden" : f[0] + "-" + f[2];
      if (all.Count != count || last != end || now != at) { count = all.Count; end = last; at = now; lock (said) said.AppendFormat("{0,6:0.00} {1} buttons, the last ends at {2}, field {3}{4}\n", clock.Elapsed.TotalSeconds, count, end, now, f != null && last > f[0] ? "  <- under it" : ""); }
      Thread.Sleep(60); }
    Automation.RemoveAllEventHandlers(); return said.ToString(); }
  // What stands in menus and in the Start menu.
  public static bool NotOnBar = false;
  public static string Find(string words, bool click) {
    var said = new StringBuilder(); var skip = new[] { "homehub", "powershell", "WindowsTerminal", "conhost", "notepad", "Notepad" };
    foreach (AutomationElement top in AutomationElement.RootElement.FindAll(TreeScope.Children, Condition.TrueCondition)) {
      try { if (Array.IndexOf(skip, Process.GetProcessById(top.Current.ProcessId).ProcessName) >= 0) continue; } catch { continue; }
      if (NotOnBar && top.Current.ClassName == "Shell_TrayWnd") continue;
      AutomationElementCollection all; try { all = top.FindAll(TreeScope.Descendants, Condition.TrueCondition); } catch { continue; }
      foreach (AutomationElement e in all) { try {
        var name = e.Current.Name; if (name == null || name.IndexOf(words, StringComparison.OrdinalIgnoreCase) < 0) continue;
        var r = e.Current.BoundingRectangle; if (r.IsEmpty || e.Current.IsOffscreen) continue;
        said.AppendFormat("{0} \"{1}\" at {2},{3} {4}x{5} in {6}\n", e.Current.ControlType.ProgrammaticName, name, (int)r.Left, (int)r.Top, (int)r.Width, (int)r.Height, top.Current.ClassName);
        if (click) { Click((int)(r.Left + r.Width / 2), (int)(r.Top + r.Height / 2)); return said.ToString(); } } catch { } } }
    return said.Length == 0 ? "nothing called " + words : said.ToString(); }
}
"@
function Bar { "field: $([Bar]::Field())"; [Bar]::Buttons() | % { "$_" } }
# The part of the screen with the taskbar.
function Strip($name) {
  $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $h = 96
  $b = New-Object System.Drawing.Bitmap $s.Width, $h
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, $s.Height - $h, 0, 0, (New-Object System.Drawing.Size $s.Width, $h))
  $b.Save("$out\$name.png"); $g.Dispose(); $b.Dispose()
}

# The hub that runs, and where it is.
function Hub { Get-Process homehub -ErrorAction SilentlyContinue | Select-Object -First 1 }
$programs = "$env:LOCALAPPDATA\Programs\PrivateHomeHub"
function Installed { (Get-ChildItem "$env:LOCALAPPDATA" -Recurse -Filter homehub.exe -ErrorAction SilentlyContinue | Select-Object -First 1).FullName }
function CloseHub($title = [NullString]::Value) { "closed: $([Win]::CloseAll((Hub).Id, $title))" }
$env:HOMEHUB_SIGN_IN = 'alice:123'; $env:HOMEHUB_MARK = 'off'

function Open($what) { Start-Process $app -ArgumentList $what }
function Button($name) { [Bar]::Buttons() | ? { $_.Name -like "$name*" } | Select-Object -First 1 }
function ClickButton($name) { $b = Button $name; "button: $b"; if ($b) { [Win]::Click([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)) } }
function RightClickButton($name) { $b = Button $name; "button: $b"; if ($b) { [Win]::Right([int](($b.L + $b.Right) / 2), [int](($b.T + $b.B) / 2)) } }
function Running { "running: $(@(Get-Process homehub -ErrorAction SilentlyContinue).Count)" }

# The hub's own windows, by what they say to screen readers.
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase @"
using System; using System.Text; using System.Diagnostics; using System.Collections.Generic; using System.Windows.Automation;
public static class Hub {
  static IEnumerable<AutomationElement> Windows() {
    foreach (AutomationElement top in AutomationElement.RootElement.FindAll(TreeScope.Children, Condition.TrueCondition)) {
      string name = ""; try { name = Process.GetProcessById(top.Current.ProcessId).ProcessName; } catch { }
      if (name == "homehub") yield return top; } }
  // Everything with these words in its name, in windows with this title.
  public static string Find(string words, string title, bool all) {
    var said = new StringBuilder();
    foreach (var top in Windows()) { string at; try { at = top.Current.Name; } catch { continue; } if (at.IndexOf(title, StringComparison.OrdinalIgnoreCase) < 0) continue;
      said.AppendLine("[" + at + "]");
      foreach (AutomationElement e in top.FindAll(TreeScope.Descendants, Condition.TrueCondition)) { try {
        var name = e.Current.Name ?? ""; if (name.Length == 0 || name.IndexOf(words, StringComparison.OrdinalIgnoreCase) < 0) continue;
        var r = e.Current.BoundingRectangle; if (r.IsEmpty) continue;
        said.AppendFormat("{0} \"{1}\" at {2},{3} {4}x{5}\n", e.Current.ControlType.ProgrammaticName.Replace("ControlType.", ""), name.Length > 90 ? name.Substring(0, 90) : name, (int)r.Left, (int)r.Top, (int)r.Width, (int)r.Height); } catch { } } }
    return said.ToString(); }
  // What stands in the fields, and what has the keyboard.
  public static string Fields() {
    var said = new StringBuilder();
    foreach (var top in Windows()) foreach (AutomationElement e in top.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.IsValuePatternAvailableProperty, true))) { try {
      said.AppendFormat("{0}=\"{1}\"{2}; ", e.Current.Name, ((ValuePattern)e.GetCurrentPattern(ValuePattern.Pattern)).Current.Value, e.Current.HasKeyboardFocus ? " (keyboard)" : ""); } catch { } }
    try { var f = AutomationElement.FocusedElement; said.AppendFormat("keyboard at {0} \"{1}\"", f.Current.ControlType.ProgrammaticName, f.Current.Name); } catch { }
    return said.ToString(); }
  // The middle of the first one that is called exactly this.
  public static int[] At(string name, string title) {
    foreach (var top in Windows()) { string at; try { at = top.Current.Name; } catch { continue; } if (at.IndexOf(title, StringComparison.OrdinalIgnoreCase) < 0) continue;
      foreach (AutomationElement e in top.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.NameProperty, name))) { try {
        var r = e.Current.BoundingRectangle; if (!r.IsEmpty) return new[] { (int)(r.Left + r.Width / 2), (int)(r.Top + r.Height / 2) }; } catch { } } }
    return null; }
}
"@
function Says($words = '', $title = '') { [Hub]::Find($words, $title, $true) }
function Press($name, $title = '') { $p = [Hub]::At($name, $title); if (!$p) { "nothing is called $name"; return }; "press $name at $p"; [Win]::Click($p[0], $p[1]) }
$env:HOMEHUB_SIGN_IN = 'bob:123'

# Type is Get-Content to PowerShell.
function Note($what) { "::notice::$what" -replace "`r?`n", ' / ' }
# Into the field with this name, whatever has the keyboard.
function Into($name, $words) { $p = [Hub]::At($name, ''); if (!$p) { Fail "no field: $name" }; [Win]::Click($p[0], $p[1]); Wait 0.3; Keys $words }
# From the first page to a hub, with its address or an invitation.
function Reach($words) { Shows 'Invitation or address' 60; Wait 1.5; Into 'Invitation or address' $words; Wait 0.5; Note "typed: $([Hub]::Fields())"; Keys '{ENTER}' }
function Keys($words) { [System.Windows.Forms.SendKeys]::SendWait($words); Wait 0.4 }
function Page($name) { $env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\app"; Start-Process "$PWD\programs\homehub.exe" -ArgumentList "--open $name"; Wait 4 }
function Log($lines = 15) { "--- log"; Get-Content "$env:RUNNER_TEMP\app.txt" -Tail $lines; "--- errors"; Get-Content "$env:RUNNER_TEMP\app-errors.txt" -Tail 8 }
function StartHome($log) {
  $env:RUST_MIN_STACK = '8388608'; $env:HOMEHUB_LOG = 'info'
  $began = Get-Date
  $all = @('--pretend-weather','--data',"$env:RUNNER_TEMP\home",'--no-photo-search','--no-photo-reading','--no-transcription')
  $script:home_process = Start-Process -PassThru -WindowStyle Hidden -FilePath .\programs\homehub-test-home.exe -ArgumentList $all -RedirectStandardOutput "$env:RUNNER_TEMP\$log.txt" -RedirectStandardError "$env:RUNNER_TEMP\$log-errors.txt"
  while (((Get-Date) - $began).TotalSeconds -lt 560) { Start-Sleep -Milliseconds 100; if ((Get-Content "$env:RUNNER_TEMP\$log-errors.txt" -Raw -ErrorAction SilentlyContinue) -match 'is ready') { break } }
  "$log is ready after $(((Get-Date) - $began).TotalSeconds) s, or it says last:"
  $script:home_process.Id | Set-Content "$env:RUNNER_TEMP\home.pid"
}
function Problems($log) { "--- warnings and errors of $log"; Get-Content "$env:RUNNER_TEMP\$log-errors.txt" | ? { $_ -match 'WARN|ERROR|panicked' } | % { $_ -replace '\x1b\[[0-9;]*m', '' } | Group-Object { ($_ -replace '^\S+\s+', '') } | % { "$($_.Count) x $($_.Name)" } | Select-Object -First 40 }

# What stands in the app, once each and in one paragraph.
function Texts { ([regex]::Matches((Says), '"([^"]*)" at') | % { $_.Groups[1].Value } | Select-Object -Unique | Select-Object -First 150) -join ' | ' }

# Checks what a page shows. The run fails if it does not come up in time, and says which one it was.
# Nothing after it would work either, so the script ends there.
function Fail($what) {
  "::error::$what"; $what | Add-Content "$env:LOOK_OUT\failed.txt"; Shot "failed-$PID"
  $windows = ([Win]::List() -split "`n" | ? { $_ -notmatch 'Shell_|Progman|WorkerW' } | % { $_.Trim() }) -join ' / '
  $log = (Get-Content "$env:RUNNER_TEMP\app.txt", "$env:RUNNER_TEMP\app-errors.txt" -ErrorAction SilentlyContinue | ? { $_ -match 'WARN|ERROR|panicked' -and $_ -notmatch 'not-installed|with video' } | Select-Object -Last 6) -join ' / '
  Note "$(Running). Fields: $([Hub]::Fields()). Windows: $windows. Log: $log"
  exit 1
}
function Shows($words, $seconds = 15) {
  $until = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $until) { if (Says $words | Select-String -SimpleMatch "`"") { "shows $words"; return }; Wait 0.5 }
  $all = "$(Texts)"
  Fail "does not show: $words. It shows: $($all.Substring(0, [Math]::Min(600, $all.Length)))"
}
function Lacks($words, $seconds = 15) {
  $until = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $until) { if (!(Says $words | Select-String -SimpleMatch "`"")) { "lacks $words"; return }; Wait 0.5 }
  Fail "still shows: $words"
}
# Presses the first thing whose name begins like this, as soon as it is there.
function PressLike($words, $seconds = 15) {
  Shows $words $seconds
  # A page slides in, so it has to stand still first.
  $line = $null
  foreach ($try in 1..12) {
    $before = $line; Wait 0.5
    $line = (Says $words) -split "`n" | ? { $_ -match ('"' + [regex]::Escape($words) + '[^"]*" at (-?\d+),(-?\d+) (\d+)x(\d+)') } | Select-Object -First 1
    if ($line -and $line -eq $before) { break }
  }
  if ($line -match '" at (-?\d+),(-?\d+) (\d+)x(\d+)') { [Win]::Click([int]$matches[1] + [int]$matches[3] / 2, [int]$matches[2] + [int]$matches[4] / 2); "press $words"; Wait 1 } else { Fail "cannot press: $words" }
}
function App($data, $sign_in, $page) {
  Get-Process homehub -ErrorAction SilentlyContinue | Stop-Process -Force; Wait 2
  if ($sign_in) { $env:HOMEHUB_SIGN_IN = $sign_in } else { Remove-Item Env:HOMEHUB_SIGN_IN -ErrorAction SilentlyContinue }
  $env:HOMEHUB_APP_DATA = "$env:RUNNER_TEMP\$data"; $env:RUST_LOG = 'info'; $env:RUST_MIN_STACK = '8388608'
  # Not hidden: Windows would then not show the first window that the app opens.
  $start = @{ NoNewWindow = $true; FilePath = '.\programs\homehub.exe'; RedirectStandardOutput = "$env:RUNNER_TEMP\app.txt"; RedirectStandardError = "$env:RUNNER_TEMP\app-errors.txt" }
  if ($page) { $start.ArgumentList = "--open $page" }
  Start-Process @start; Wait 12; [Win]::Hide('CASCADIA_HOSTING_WINDOW_CLASS'); Wait 1
}
