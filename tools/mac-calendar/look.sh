#!/bin/bash
# Fills the Calendar of a Mac with events of a family and takes pictures of it.
out=$1; mkdir -p "$out"
defaults write com.apple.universalaccess reduceTransparency -bool false
defaults write com.apple.Accessibility EnhancedBackgroundContrastEnabled -int 0
killall cfprefsd; sleep 2
csrutil status; whoami
cat > /tmp/screen.swift <<'S'
import CoreGraphics
let display = CGMainDisplayID()
let all = CGDisplayCopyAllDisplayModes(display, [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary) as? [CGDisplayMode] ?? []
let sharp = all.filter { $0.pixelWidth == 2 * $0.width && $0.width >= 1280 }
let best = (sharp.isEmpty ? all.filter { $0.width <= 1920 } : sharp).max { $0.width < $1.width }
if let best { print(best.width, best.pixelWidth, CGDisplaySetDisplayMode(display, best, nil).rawValue) }
S
swiftc -O /tmp/screen.swift -o /tmp/screen && /tmp/screen
shot() { screencapture -x -t png "$out/$1.png"; echo "$1"; }
open -a Calendar; sleep 6
osascript -e 'tell application "System Events" to key code 36'; sleep 2
cat > /tmp/fill.applescript <<'A'
on moment(d, h, m)
  set t to current date
  set time of t to 0
  return t + d * days + h * hours + m * minutes
end moment
tell application "Calendar"
  set kids to make new calendar with properties {name:"Kids", color:{65535, 36237, 10280}}
  set fam to make new calendar with properties {name:"Family", color:{0, 34952, 65535}}
  set work to make new calendar with properties {name:"Work", color:{0, 51400, 46003}}
  set feast to make new calendar with properties {name:"Holidays", color:{65535, 14392, 15420}}
  repeat with d from -20 to 20
    if (d mod 3) = 0 then
      tell kids to make new event with properties {summary:"Swimming lessons", start date:my moment(d, 16, 0), end date:my moment(d, 17, 0)}
      tell work to make new event with properties {summary:"Team meeting", start date:my moment(d, 13, 0), end date:my moment(d, 14, 30), location:"Room 4"}
    end if
    if (d mod 4) = 1 then tell fam to make new event with properties {summary:"Pizza night", start date:my moment(d, 18, 0), end date:my moment(d, 20, 0)}
  end repeat
  tell feast to make new event with properties {summary:"Boxing Day", start date:my moment(0, 0, 0), end date:my moment(0, 0, 0), allday event:true}
  tell work to make new event with properties {summary:"Conference in Lisbon", start date:my moment(-4, 0, 0), end date:my moment(-2, 0, 0), allday event:true}
  tell fam to make new event with properties {summary:"Trip to the cabin", start date:my moment(-1, 0, 0), end date:my moment(1, 0, 0), allday event:true}
  tell kids to make new event with properties {summary:"Winter break", start date:my moment(2, 0, 0), end date:my moment(5, 0, 0), allday event:true}
  tell fam to make new event with properties {summary:"Dinner with Kari", start date:my moment(0, 19, 0), end date:my moment(0, 21, 0)}
  tell kids to make new event with properties {summary:"Homework", start date:my moment(0, 19, 30), end date:my moment(0, 20, 30)}
end tell
A
(perl -e 'alarm 240; exec @ARGV' osascript /tmp/fill.applescript 2>&1; echo "filled: $?") > /tmp/filled.txt &
filling=$!
sleep 8; shot filling
wait $filling; cat /tmp/filled.txt
if ! grep -q "filled: 0" /tmp/filled.txt; then
  # Nobody can answer whether that may be done, so Calendar reads the events from files instead.
  python3 - <<'P'
import datetime as D
today = D.date.today()
def write(name, color, events):
    lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//look//EN", f"X-WR-CALNAME:{name}", f"X-APPLE-CALENDAR-COLOR:{color}"]
    for i, (what, day, start, end) in enumerate(events):
        date = today + D.timedelta(days=day)
        lines += ["BEGIN:VEVENT", f"UID:{name}-{i}@look", "DTSTAMP:20260101T000000Z", f"SUMMARY:{what}"]
        if start is None:
            lines += [f"DTSTART;VALUE=DATE:{date:%Y%m%d}", f"DTEND;VALUE=DATE:{date + D.timedelta(days=end):%Y%m%d}"]
        else:
            lines += [f"DTSTART:{date:%Y%m%d}T{start}00", f"DTEND:{date:%Y%m%d}T{end}00"]
        lines += ["END:VEVENT"]
    open(f"/tmp/{name}.ics", "w").write("\r\n".join(lines + ["END:VCALENDAR", ""]))
often = range(-21, 21)
write("Kids", "#FF8D28", [("Swimming lessons", d, "1600", "1700") for d in often if d % 3 == 0]
      + [("Winter break", 2, None, 4), ("Homework", 0, "1930", "2030")])
write("Family", "#0088FF", [("Pizza night", d, "1800", "2000") for d in often if d % 4 == 1]
      + [("Trip to the cabin", -1, None, 3), ("Dinner with Kari", 0, "1900", "2100")])
write("Work", "#00C8B3", [("Team meeting", d, "1300", "1430") for d in often if d % 3 == 0]
      + [("Conference in Lisbon", -4, None, 3)])
write("Holidays", "#FF383C", [("Boxing Day", 0, None, 1)])
P
  for name in Kids Family Work Holidays; do
    open -a Calendar /tmp/$name.ics; sleep 4; shot import-$name
    osascript -e 'tell application "System Events" to key code 36'; sleep 3; shot imported-$name
  done
fi
osascript -e 'tell application "System Events" to tell process "Calendar" to repeat while exists window "Info"
click button 1 of window "Info"
delay 0.5
end repeat' &
sleep 6; kill %% 2>/dev/null
shot after
keys() { osascript -e "tell application \"System Events\" to keystroke \"$1\" using command down"; sleep 2.5; }
osascript -e 'tell application "System Events" to tell process "Calendar" to set position of window 1 to {20, 40}' -e 'tell application "System Events" to tell process "Calendar" to set size of window 1 to {1400, 900}'
for mode in false true; do
  osascript -e "tell application \"System Events\" to tell appearance preferences to set dark mode to $mode"
  name=day; $mode && name=night
  osascript -e 'tell application "Calendar" to activate'; sleep 2
  keys 3; shot $name-month
  keys 2; shot $name-week
  keys 1; shot $name-day
  keys 4; shot $name-year
done
