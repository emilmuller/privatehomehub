. .\look\tools.ps1
foreach ($page in 'mail','calendar','messages','map','weather','posts') {
  Page $page; $title = (Get-Culture).TextInfo.ToTitleCase($page); "=== $page"; Says '' $title
}
