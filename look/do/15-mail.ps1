. .\look\tools.ps1
$s = [Win]::Rect("Test copy: Scheduled - Assistant"); if ($s) { [Win]::Click($s[0] + $s[2] - 32, $s[1] + 26); Wait 1 }
[Win]::Click(1217, 262); Wait 5; Shot 15-mail
Names "mail"
