# Writes down what Windows says about the windows of the taskbar to a program that asks with SetWinEventHook.
param($seconds, $file)
Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Ears {
  delegate void Heard(IntPtr hook, uint what, IntPtr window, int thing, int child, uint thread, uint when);
  [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint from, uint to, IntPtr module, Heard heard, uint process, uint thread, uint how);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder t, int n);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool PeekMessage(out M m, IntPtr h, uint a, uint b, uint r);
  [DllImport("user32.dll")] static extern IntPtr DispatchMessage(ref M m);
  struct R { public int l, t, r, b; } struct M { public IntPtr h; public uint m; public IntPtr w, l; public uint t; public int x, y; int z; }
  static StringBuilder said = new StringBuilder(); static IntPtr bar; static string last; static int times;
  static Heard heard = (hook, what, window, thing, child, thread, when) => {
    if (window == IntPtr.Zero || (window != bar && GetAncestor(window, 2) != bar)) return;
    var c = new StringBuilder(200); GetClassName(window, c, 200); R r; GetWindowRect(window, out r);
    var line = string.Format("{0:x4} {1} thing {2} child {3} at {4}-{5}", what, c, thing, child, r.l, r.r);
    if (line == last) { times++; return; }
    if (times > 0) said.AppendFormat("             and {0} times more\n", times); times = 0; last = line;
    said.AppendFormat("{0:HH:mm:ss.fff} {1}\n", DateTime.UtcNow, line); };
  public static string Listen(double seconds) {
    bar = FindWindow("Shell_TrayWnd", null); uint process; GetWindowThreadProcessId(bar, out process);
    var hook = SetWinEventHook(1, 0x7fffffff, IntPtr.Zero, heard, process, 0, 0);
    said.AppendFormat("hook {0}, taskbar of {1}\n", hook, process);
    var until = DateTime.UtcNow.AddSeconds(seconds); M m;
    while (DateTime.UtcNow < until) { while (PeekMessage(out m, IntPtr.Zero, 0, 0, 1)) DispatchMessage(ref m); System.Threading.Thread.Sleep(2); }
    return said.ToString(); }
}
"@
[Ears]::Listen($seconds) | Set-Content $file
