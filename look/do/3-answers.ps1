. .\look\nvda.ps1
$script:heard = (ReadLog).Length
PressLike 'Family'; Wait 2; Hears 'open a chat with the assistant in it'
Keys '@Assistant when is the dentist?{ENTER}'; Wait 12; Hears 'ask the assistant in a chat'; Shot 3-chat 92
App 'app' 'bob:123' 'assistant'; Skip; Shot 3-assistant 92
Keys 'What is on today?{ENTER}'; Wait 12; Hears 'ask the assistant'; Shot 3-answer 92; Tree 3-answer
Said 'Thinking' 'that it is at work'
Keys '{UP}'; Hears 'up to the messages'
Keys '{UP}'; Hears 'up'
Keys '{UP}'; Hears 'up'
Keys '{HOME}'; Hears 'to the first'; Said 'You' 'an own message'
Keys '{ESC}'; Hears 'back to the field'
