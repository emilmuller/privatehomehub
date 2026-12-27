. .\look\nvda.ps1
foreach ($page in 'home', 'mail', 'photos', 'files', 'posts', 'wiki', 'calendar', 'tasks', 'people', 'weather') {
  App 'app' 'bob:123' $page; ToFront; Skip; Shot "4-$page" 92; "$page"; Tree "4-$page"
  Keys '{TAB}'; Hears 'Tab'
  foreach ($n in 1..3) { Keys '{TAB}' }; Hears 'three times Tab'
  Keys '{DOWN}'; Hears 'down'
  Keys '{DOWN}'; Hears 'down'
}
Log 30
