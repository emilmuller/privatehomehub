. .\look\tools.ps1
$s = [Win]::Rect("Test copy: Assistant"); [Win]::Click($s[0] + 500, $s[1] + 26); Wait 1; [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 2
$s = [Win]::Rect("Test copy: Smart home"); [Win]::Click($s[0] + 500, $s[1] + 26); Wait 1; [Win]::Click($s[0] + 715, $s[1] + 24); Wait 1.5; Shot 14-automations
