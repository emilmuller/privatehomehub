. .\look\tools.ps1
foreach ($t in "Heating", "Test copy: Smart home", "Test copy: Map") { $s = [Win]::Rect($t); if ($s) { [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1 } }
Shot 18-home; [Win]::Click(950, 207); Wait 1; [System.Windows.Forms.SendKeys]::SendWait("Model ranking"); Wait 3; Shot 18-search; Names "home"
