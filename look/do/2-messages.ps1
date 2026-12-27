. .\look\nvda.ps1
App 'app' 'bob:123' 'messages'; Shot 2-messages 92; Log; Shows 'Alice Berg' 60
StartNvda 10
Press 'Search chats'; Skip
Keys '{TAB}'; Hears 'to the list of chats'; Said 'Chats' 'the name of the list'
Keys '{DOWN}'; Hears 'a chat'
Keys '{DOWN}'; Hears 'the next chat'; Shot 2-list 92
PressLike 'Alice Berg'; Wait 2; Hears 'open the chat with Alice'; Shot 2-chat 92
Tree 2-chat
Skip; Focus; Keys '{UP}'; Wait 1; Raw 'the first up' 150; Hears 'from the field to the newest message'; Said 'Hurry up' 'the newest message'; Said 'Alice' 'who wrote it'; Shot 2-newest 92
Keys '{UP}'; Hears 'up'
Keys '{UP}'; Hears 'up'
Keys '{UP}'; Hears 'up'; Said 'You' 'an own message'
Keys '{HOME}'; Hears 'to the first'
Keys '{END}'; Hears 'to the last'; Said 'Hurry up' 'the last message'
Keys '{ENTER}'; Wait 1; Hears 'open what can be done with it'; Shot 2-menu 92
Keys '{DOWN}'; Hears 'down in the menu'
Keys '{DOWN}'; Hears 'down in the menu'
Keys '{ESC}'; Hears 'close the menu'; Said 'Hurry up' 'back at the message'
Keys '{ESC}'; Hears 'back to the field'; Said 'Message' 'the field'
Keys 'On my way{ENTER}'; Wait 1; Hears 'write a message'
Keys '{UP}'; Hears 'up to it'; Said 'On my way' 'the own message'
Keys '{ESC}'; Skip
