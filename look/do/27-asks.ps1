. .\look\tools.ps1
function Tell($words, $name) {
  Page 'assistant'; Press 'New chat' ''; Wait 1.5; Press 'Message' ''; Wait 0.5; Keys $words; Keys '{ENTER}'; Wait 9; Shot "27-$name"
  "--- $name"; Says '' 'ssistant' | Select-Object -Last 40
}
Tell 'Can you plan a birthday?' 'choices'; Press 'Swimming with friends' ''; Wait 4; Shot 27-chosen
Tell 'Save the personal number of Emma' 'who-sees'
Tell 'Tell Erik yes' 'letter'; Press 'Details' ''; Wait 1.5; Shot 27-details; Press 'Allow' ''; Wait 4; Shot 27-allowed
Tell 'Read my private notebook' 'connect'; Press 'Not now' ''; Wait 3; Shot 27-not-now
Tell 'What did the clinic write?' 'sign-in'
Log 12
