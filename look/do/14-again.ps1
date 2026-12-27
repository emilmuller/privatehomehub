. .\look\tools.ps1
curl.exe -s -o NUL -w "raw %{http_code} %{time_total}`n" https://raw.githubusercontent.com/anthropics/claude-cookbooks/main/CLAUDE.md
curl.exe -s -o NUL -w "raw head %{http_code} %{time_total}`n" https://raw.githubusercontent.com/anthropics/claude-cookbooks/HEAD/CLAUDE.md
curl.exe -s -o NUL -w "refs %{http_code} %{time_total}`n" "https://github.com/anthropics/claude-cookbooks.git/info/refs?service=git-upload-pack"
Get-Content D:\home--errors.txt | Select-String "503|github" | Select-Object -Last 5
$r = [Win]::Rect("Add skill"); [Win]::Click(598, $r[1] + 150); Wait 0.4; [System.Windows.Forms.SendKeys]::SendWait("{ENTER}"); Wait 7; Shot 14-again
