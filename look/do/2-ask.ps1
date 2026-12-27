. .\look\tools.ps1
App 'app' 'bob:123' 'assistant'; Shot 2-assistant; Log
[Win]::List()
Keys 'Plan a week in Bergen{ENTER}'
Shows 'Places to stay' 40; Wait 5; Shot 2-strip 92
Press 'Show helpers'; Wait 3; Shot 2-beside 92; Texts
PressLike 'Costs'; Wait 1; Keys 'Please leave out the food{ENTER}'
# What stands in a chat isn't in here, but the timeline says who wrote to whom.
Shows 'You to Costs' 10; Shot 2-written 92
Wait 8; Shot 2-answered 92; Texts
PressLike 'Places to stay'; Shows 'Apply' 40; Wait 1; Shot 2-waits 92
PressLike 'Apply'; Wait 6; Shot 2-applied 92; Texts
