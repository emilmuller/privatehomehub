. .\look\tools.ps1
App 'app2' $null 'people'; Shows 'New group' 30; Shot 5-people
PressLike 'Alice Berg'; PressLike 'Edit Alice'; Shows 'Create new account'; Shot 5-menu
PressLike 'Create new account'; Shows 'Create account'; Shot 5-dialog
PressLike 'Create account'; PressLike 'Copy invitation'; Shot 5-invitation
$invitation = Get-Clipboard -Raw; if ($invitation -notmatch 'homehub://') { Fail 'the invitation is not copied' }
App 'app4'; [System.Windows.Forms.Clipboard]::SetText($invitation); Reach '^v'; Shows 'Create account' 30; Wait 1; Shot 5-join; Note "join: $([Hub]::Fields())"
Keys 'a new password for alice{ENTER}'; Shows 'Not now' 40; Wait 1
if (!([Hub]::At('Create recovery code', ''))) { Shows 'Create passkey'; PressLike 'Not now' }
Shows 'Create recovery code'; Shot 5-code
PressLike 'Not now'; Wait 6; if ([Hub]::At('Not now', '')) { Press 'Not now'; Wait 4 }
Shows 'Search, add or ask' 30; Shot 5-alice
# Alice sees no group before somebody confirms it.
App 'app4' $null 'people'; Shows 'New group' 30; Lacks 'Summer house' 2; Shot 5-no-groups
App 'app2' $null 'people'; Shows 'New group' 30; PressLike 'Alice Berg'; Shows 'Confirm account'; Shot 5-confirm
PressLike 'Confirm account'; Lacks 'Confirm account'; Shot 5-confirmed
App 'app4' $null 'people'; Shows 'New group' 30; Shows 'Summer house'; Shot 5-groups
Log 15
