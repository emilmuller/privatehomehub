# NVDA, a screen reader that writes down what it says instead of saying it.
. .\look\tools.ps1
$nvda = "$env:RUNNER_TEMP\nvda"; $nvda_log = "$env:RUNNER_TEMP\nvda.txt"
function GetNvda($debug = 'False') {
  $release = gh api repos/nvaccess/nvda/releases/latest | ConvertFrom-Json
  $asset = $release.assets | ? { $_.name -match '^nvda_[\d.]+\.exe$' } | Select-Object -First 1
  "$($release.tag_name): $($asset.name)"
  $file = "$env:RUNNER_TEMP\$($asset.name)"
  Invoke-WebRequest $asset.browser_download_url -OutFile $file -UseBasicParsing
  Start-Process $file -ArgumentList '--minimal', '--create-portable-silent', "--portable-path=$nvda" -PassThru | Out-Null
  $until = (Get-Date).AddSeconds(180); while (!(Test-Path "$nvda\nvda.exe") -and (Get-Date) -lt $until) { Wait 1 }
  Wait 15; Get-Process nvda* -ErrorAction SilentlyContinue | Stop-Process -Force
  New-Item -ItemType Directory -Force "$nvda\userConfig" | Out-Null
  @"
schemaVersion = 13
[general]
	showWelcomeDialogAtStartup = False
	saveConfigurationOnExit = False
	playStartAndExitSounds = False
[update]
	autoCheck = False
	startupNotification = False
	askedAllowUsageStats = True
[speech]
	synth = silence
[keyboard]
	speakTypedCharacters = 0
	speakTypedWords = 0
[debugLog]
	events = $debug
	UIA = $debug
[braille]
	display = noBraille
"@ | Set-Content "$nvda\userConfig\nvda.ini" -Encoding ascii
}
function StartNvda($level = 12) {
  Start-Process "$nvda\nvda.exe" -ArgumentList '--minimal', "--log-level=$level", "--log-file=$nvda_log"
  $until = (Get-Date).AddSeconds(60); while ((Get-Date) -lt $until) { if ((ReadLog) -match 'NVDA initialized') { break }; Wait 0.5 }
  if ((ReadLog) -notmatch 'NVDA initialized') { Fail 'NVDA does not start'; (ReadLog) -split "`n" | Select-Object -Last 40 } else { 'NVDA runs' }
}
# It is still open while NVDA writes.
function ReadLog { if (!(Test-Path $nvda_log)) { return '' }
  $f = [IO.File]::Open($nvda_log, 'Open', 'Read', 'ReadWrite,Delete'); $r = New-Object IO.StreamReader($f, [Text.Encoding]::UTF8); $t = $r.ReadToEnd(); $r.Close(); $t }
$script:heard = 0
# What it said since the last time, one line for each time that it spoke, with the keys in between.
function Heard($what) {
  Wait 1.2; Focus; $log = ReadLog; $new = $log.Substring([Math]::Min($script:heard, $log.Length)); $script:heard = $log.Length
  "--- $what"
  foreach ($line in $new -split "`r?`n") {
    if ($line -match '^Input: (.*)$') { "    [$($matches[1])]" }
    elseif ($line -match '^Speaking (\[.*)$') {
      $words = [regex]::Matches($matches[1], "'((?:[^'\\]|\\.)*)'|""((?:[^""\\]|\\.)*)""") | % { $_.Groups[1].Value + $_.Groups[2].Value } | ? { $_ -and $_ -notmatch '^[a-z]{2}(_[A-Z]{2})?$' }
      if ($words) { "    $($words -join ' | ')" } }
    elseif ($line -match '^(ERROR|CRITICAL)') { "    $line" } }
}
function Said($words, $what) { if ($script:last -notmatch [regex]::Escape($words)) { Fail "NVDA does not say `"$words`" ($what)" } }
function Hears($what) { $script:last = (Heard $what) -join "`n"; $script:last }
# NVDA takes some keys and sends them again. SendKeys blocks what others send at the same time, so those would be lost.
$pressed = @{ UP = 0x26; DOWN = 0x28; LEFT = 0x25; RIGHT = 0x27; HOME = 0x24; END = 0x23; ENTER = 0x0D; ESC = 0x1B; TAB = 0x09; MENU = 0x5D }
function Keys($words) {
  foreach ($part in [regex]::Split($words, '(\{[A-Z]+\})')) { if (!$part) { continue }
    if ($part -match '^\{([A-Z]+)\}$') { [Win]::Press($pressed[$matches[1]]) } else { [System.Windows.Forms.SendKeys]::SendWait($part); Wait 0.3 } }
  Wait 0.4
}
function ToFront { $p = Get-Process homehub -ErrorAction SilentlyContinue | ? { $_.MainWindowHandle -ne 0 } | Select-Object -First 1; "in front: $((New-Object -ComObject WScript.Shell).AppActivate($p.Id))"; Wait 1 }
# Where the keyboard is, asked of Windows and not of NVDA.
function Focus {
  try { $e = [System.Windows.Automation.AutomationElement]::FocusedElement; $c = $e.Current
    "    keyboard at: $($c.ControlType.ProgrammaticName -replace 'ControlType.', '') `"$($c.Name)`" focus $($c.HasKeyboardFocus) id $($e.GetRuntimeId() -join '.')" } catch { "    keyboard at: $($_.Exception.Message)" }
}
# All that NVDA wrote down since the last time, also what it did not say.
function Raw($what, $lines = 80) { $log = ReadLog; $new = $log.Substring([Math]::Min($script:heard, $log.Length)); "--- all of $what"; ($new -split "`r?`n") | Select-Object -First $lines | % { "    | $_" } }
function Skip { Wait 1; $script:heard = (ReadLog).Length }
# Everything in the front window of the app, as a tree.
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase @"
using System; using System.Text; using System.Diagnostics; using System.Windows.Automation;
public static class Tree {
  public static int Count;
  static void Walk(AutomationElement e, int depth, StringBuilder said) {
    Count++; try { var c = e.Cached; var help = c.HelpText ?? ""; var name = c.Name ?? "";
      said.Append(' ', depth * 2).Append(c.ControlType.ProgrammaticName.Replace("ControlType.", "")).Append(' ').Append('"').Append(name.Length > 200 ? name.Substring(0, 200) : name).Append('"');
      if (help.Length > 0) said.Append(" help: ").Append(help); if (c.HasKeyboardFocus) said.Append(" FOCUS"); said.Append('\n');
      foreach (AutomationElement child in e.CachedChildren) Walk(child, depth + 1, said); } catch (Exception x) { said.Append("! " + x.Message + "\n"); } }
  public static string Of(string title) {
    var said = new StringBuilder(); Count = 0; var ask = new CacheRequest { TreeScope = TreeScope.Subtree };
    ask.Add(AutomationElement.NameProperty); ask.Add(AutomationElement.HelpTextProperty); ask.Add(AutomationElement.ControlTypeProperty); ask.Add(AutomationElement.HasKeyboardFocusProperty);
    foreach (AutomationElement top in AutomationElement.RootElement.FindAll(TreeScope.Children, Condition.TrueCondition)) { try {
      if (Process.GetProcessById(top.Current.ProcessId).ProcessName != "homehub" || top.Current.Name.IndexOf(title, StringComparison.OrdinalIgnoreCase) < 0) continue;
      var clock = Stopwatch.StartNew(); var all = top.GetUpdatedCache(ask); var took = clock.ElapsedMilliseconds; Walk(all, 0, said); said.Append("(" + Count + " things in " + took + " ms)\n"); } catch (Exception x) { said.Append("! " + x.Message + "\n"); } }
    return said.ToString(); }
}
"@
function Tree($file, $title = '') { $t = [Tree]::Of($title); $t | Set-Content "$out\$file.txt" -Encoding utf8; ($t -split "`n")[-2] }
