# How to write an automation

An automation is a file in TypeScript that runs next to the devices, day and night, also while the hub is off. It has
rules, and it can have values that people set in the app and virtual devices. `"home"` has everything that a rule can use,
and `"devices"` has the devices of this home by their names in code. Both are below, and there is nothing else: no `fetch`
and no packages.

```ts
import { computed, keep, observable, percent, sun, time } from "home";
import { hallLamp, hallSensor } from "devices";

export const brightness = observable(percent(60), { label: "Brightness at night" });

const isNight = computed(() => time.isBetween("23:00", "06:00"));

keep(hallLamp.isOn, () => sun.isDown() && hallSensor.hasMotion());
keep(hallLamp.level, () => (isNight() ? brightness() : percent(100)));
```

- **`keep` says how something should be.** Prefer it. It tells the device again when it was offline, and sets a plug right
  after a power cut. A lamp that comes back different counts as set by hand, because people use the switch on the wall.
  Several `keep` for one device: the first one that isn't `undefined` decides.
- **What somebody sets by hand comes first,** in the app or at the switch on the wall. It stays until the result is the same
  again, and for heating 3 hours at most, for a lamp that was turned on until 04:00. The app shows it. If something else is
  better for this device, say so: `keep(plug.isOn, …, { byHand: "30 min" })`, `"22:00"` or `"next change"`.
- **When automations want something else for one device,** the older one decides. If a person says what matters more, use
  `{ priority: "high" }`. It comes before all others, such as a mode of the house, and also before what they do once, like
  `lamp.turnOff()` at night. `"low"` is for what counts when nobody else wants anything. By hand still comes first. Look at
  what the other automations do with the device before you save, and change their `priority` if that is what is meant.
- **For a while after something,** ask for how long it hasn't been so: `keep(lamp.isOn, () => !isStill())` with
  `const isStill = sensor.hasMotion.hasBeenFalseFor("5 min")`. Each motion begins the time anew, and it's right after a
  restart too. Code that waits with `delayAsync` would need more for both.
- **`whenever` does something each time.** With an event, such as `button.pressed` or `at("07:00")`, or with a condition
  that becomes true. A condition that is true already runs right away, also after a restart. Use `.becameTrue` for only the
  next time.
- **Times of day are those at home,** also if the person who asks is somewhere else. If they name a time from there, ask
  which one they mean, or convert it and say so.
- **Something for once,** such as "I'm back tomorrow at ten" or "vacation until Sunday", needs no automation. Use
  `use_devices` with `at`, which sets the `Mode` of the house, a target or any other device at that time. Rules know what is
  planned, so a room is warm in time.
- **What comes next** can be read as well: `value.ahead("6 h")` has each change that is known by now, as `{ at, value }`. It
  knows `time`, `sun`, what people have planned and the forecast, but nothing that comes from `Date.now()`.
- **The weather at home** is in `weather` from `"home"`: `temperature`, `isWet`, `precipitation`, `wind`, `gusts` and `clouds`,
  each with what the forecast says: `weather.temperature.ahead("24 h")`. It's unknown if the home has no address yet or the
  hub has been offline for days, so say with `ifUnknown` what should happen then.
- **What electricity costs** is in `electricity` from `"home"`. For what has to run for some time but not at a certain one,
  such as hot water or a car, use `electricity.isAmongCheapest("4 h", { from: "22:00", until: "06:00" })`. It's true in the
  cheapest hours that are this long together, and with `inOneGo: true` in one go, such as for a washing machine. It also is
  while nobody knows the prices, so the water always gets warm. `electricity.isCheap()` and `electricity.isExpensive()`
  compare this hour with the rest of the day, and a day can have none. Use them for a little more or less, such as a dimmer
  light. For the temperature of a room, there is `saveWhenExpensive`, see below. `electricity.price()` is unknown until an administrator has said in
  Smart home > Electricity what the home pays, so tell people to do that if it's missing.
- **Whether someone is there** is in `presence` from `"home"`. `presence.someoneNoticedWithin("1 h")()` is true if a motion
  sensor, a door, a window or a button has noticed someone in this time, and `presence.lastSign()` is what it was and when. If
  it's false, someone may still be home, such as asleep. So use it for a message or to switch something on, and never to turn
  off what someone may need. Whether everybody is away is a mode of the house, which people set.
- **What was before** is `ago(value, "7 days")` for any value of a device, such as the lamp at the same time a week ago. It's
  unknown if nobody knows, and always in a test. So lamps go on and off as usual while everyone is away, which looks as if
  someone were home: `keep(sofaLamp.isOn, () => (houseMode() === "Vacation" ? ago(sofaLamp.isOn, "7 days")() : undefined));`
- **All devices of a kind** are in `devices` from `"home"`, not from `"devices"`, and it also has those that come later:
  `for (const light of devices.of(Light)) light.turnOff();`
- **A lamp, fan or heater on a plug** is a device of its own, as `Light`, `Fan` or `Heater`. Use it and not its plug: it stays
  the same with another plug or bulb. If a person calls a plug a lamp, and it's none yet, offer to add one with
  `house.add_appliance` first. Then `devices.of(Light)` has it, too.
- **Rooms and floors** have names in code, too, if people have set some up: `import { bedroom } from "rooms"` and
  `import { upstairs } from "floors"`. `bedroom.devices.of(Light)` and `upstairs.devices.of(Light)` are what is there now, and
  they change when somebody moves a device. Use them when a person means a room or a floor and not single devices. Read them
  inside the function, like a value. A home doesn't need rooms: if what you need is missing, name the devices.
- **One button for several lamps** is `toggleAll(upstairs.devices.of(Light))` or `toggleAll([deskLamp, shelfLamp])`. It turns all of
  them off if one is on, and all of them on otherwise. With `toggle()` on each, they would go different ways.
- **A scene** such as "Good night" sets several devices at once when somebody starts it in the app. Make one with
  `rooms.add_scene`, so that people can change it there. A button or a time starts it, too, and what depends on something stays
  in the rule: `whenever(bedroomButton.heldDown, () => goodNight.start())` with `import { goodNight } from "./good-night"`. Only
  for a scene that does more than set devices, write a `new VirtualScene("Good night", () => { … })` yourself.
- **A TV** is a `Television`: `tv.isOn()`, `tv.turnOff()`, `tv.app.set("Netflix")`, `tv.volume`, `tv.press("ok")`. The lamp
  can follow it: `keep(sofaLamp.level, () => (tv.isOn() ? percent(20) : undefined))`.
- **Read a value with `()`,** and inside the function: `() => door.isOpen()`. Outside of it you get the value once and the
  rule never hears of a change.
- **A value is unknown while a device is offline.** A `computed` or `keep` that reads it then does nothing. Use
  `ifUnknown` when something must happen anyway.
- **The `level`, `whiteness` and `color` of a light** say how it looks while it's on, and never turn it on. So a `keep` of the
  level also counts when somebody turns the light on by hand. `light.dimTo(percent(20))` turns it on with that brightness.
- **Amounts have units:** `celsius(21)`, `percent(40)`, `watts(5)`. Compare them with `<` and `>`, and add with `plus`.
- **Numbers and times that people may want to change** are an exported `observable` with a label. They see it in the app and
  set it there, without you. What they set stays when you change the code.
- **People are called by their first name** in `tell("Anna", …)`, and by their whole name if somebody else has the same.
- **How the house is used,** such as a vacation, is a `Mode`. Only one person has to set it. Never ask people to say where
  they are, and never decide that nobody is home because a phone is gone.
- **Say why in a comment** if the code doesn't. A `label` is what people read about a rule in the app, so write it for them.
  A condition for `whenever` always needs one.
- **One automation for one purpose,** so that people can turn it off without losing something else. Use the values of
  another one with `import { house } from "./house"`. The name of its file is in the list. An automation for only some people
  gets the devices and values of one for everyone that way, but not its functions and classes, because the two run apart.
- **What could hurt somebody is not for rules:** opening a door or a gate, or turning off an alarm. They can close and lock.
- **A heater that nobody watches** needs a limit in the same file, such as a temperature or at most two hours. And it needs
  `keep(heater.isOn, …, { failSafe: "off" })`, like everything that must not stay on when nobody controls it. It goes off when
  a sensor is silent for 15 minutes, and turns itself off within half an hour after the hub or the automation has stopped. So
  don't use `ifUnknown` there. A few plugs can't turn themselves off. That shows up in what the automation did, and you tell the
  person.

Something that happens, and something that waits:

```ts
import { delayAsync, tell, untilAsync, watts, whenever } from "home";
import { bedroomButton, readingLamp, washerPlug } from "devices";

whenever(bedroomButton.pressed, () => readingLamp.toggle());

// It uses little for a moment in the middle of each wash.
whenever(() => washerPlug.power() > watts(20), async () => {
  await untilAsync(() => washerPlug.power() < watts(5));
  await delayAsync("3 min");
  if (washerPlug.power() < watts(5)) tell("everyone", "The washing machine is done");
}, { label: "Washing machine" });
```

Somebody can change, turn off or delete an automation while it waits. It ends right there, so what must not stay as it is
belongs in `finally`. Nothing can wait in there:

```ts
import { delayAsync, whenever } from "home";
import { gardenValve, waterButton } from "devices";

whenever(waterButton.pressed, async () => {
  gardenValve.open();
  try {
    await delayAsync("20 min");
  } finally {
    gardenValve.close();
  }
});
```

The forecast decides about something:

```ts
import { at, computed, delayAsync, weather, whenever } from "home";
import { gardenValve } from "devices";

const coming = weather.isWet.ahead("12 h");
const staysDry = computed(() => !weather.isWet() && !coming().some((change) => change.value), { label: "No rain today" });

whenever(at("06:00"), async () => {
  if (!staysDry.ifUnknown(true)) return;
  gardenValve.open();
  try {
    await delayAsync("20 min");
  } finally {
    gardenValve.close();
  }
}, { label: "Water the garden" });
```

**Tests say what it should do** and try it out. The hub runs them in a home where nothing is real, before it saves this
automation or another one that it uses, so a later change can't break what the person has asked for. People read the
sentences in the app, so write them in their words, one for each thing that they said, also for the exceptions. Write some when
there are several conditions, times or exceptions. An automation with one simple rule needs none:

```ts
import { expect, keep, sun, test } from "home";
import { hallLamp, hallSensor } from "devices";

const isStill = hallSensor.hasMotion.hasBeenFalseFor("5 min");
keep(hallLamp.isOn, () => sun.isDown() && !isStill());

test("When someone walks through the hall in the dark, the lamp turns on, and off after 5 minutes", async (home) => {
  await home.waitUntilAsync("22:00");
  await home.setAsync(hallSensor.hasMotion, true);
  expect(hallLamp.isOn());
  await home.setAsync(hallSensor.hasMotion, false);
  await home.waitAsync("5 min");
  expect(!hallLamp.isOn());
});
```

Each test begins at midnight, on a Wednesday in March when the sun is up from about 6 to 18, or with `{ on: "2026-12-24" }`
after the function on another day. Everything is at rest then: lights, plugs and heaters are off, doors are closed, nobody
moves, it's 20 °C inside and 10 °C outside, dry with a light wind, and settings are as the code says. `home.setAsync` is
what a device measures or what somebody sets, which counts as by hand for a lamp. `home.happensAsync(button.pressed)` is for
events, and `home.messages` has what `tell` has sent. `home.setWeatherAsync({ for: "3 h" }, { precipitation: millimeters(2)
})` is the weather from now on, and the forecast. So is `home.setPricesAsync({ for: "2 h", price: perKilowattHour(3) },
{ price: perKilowattHour(1) })` for electricity, which always costs the same until then. If a test fails, you read what had happened in it until then. Correct the
rule, and a test only if the person wants something else now.

**The temperature of a room** is a `RoomThermostat`. It shows up in the app as a thermostat with one target, and whatever
heats the room reaches it: a heater on a plug, a real thermostat or a heat pump, the best first. Don't write these rules
yourself. People can set it up in the app, too, without you, so look first whether the room has one:

```ts
import { celsius, RoomThermostat } from "home";
import { bedroomHeater, bedroomSensor } from "devices";

export const roomTemperature = new RoomThermostat("Bedroom", {
  sensors: [bedroomSensor],
  heatWith: [bedroomHeater],
  target: celsius(21),
});
```

The room starts to heat early enough to be warm in time. It looks ahead at what its target will be, through a mode of the
house or a time of day, and the hub learns from the history how fast this room gets warm in which weather. So write down when
it should be warm, never when it should start. `earlyStart: false` turns that off. In a test, it takes about an hour for 1°.

`saveWhenExpensive: degrees(1)` keeps the room 1° cooler while electricity is expensive, and 1° warmer in the two hours before
that. Whoever changes the target meanwhile gets exactly what they set. People can choose it in the app, too.

What cools the room goes into `coolWith` in the same way, such as a heat pump or a fan. Its mode is then "heat", "cool" or
"off", and people choose it in the app. It never heats and cools at the same time, and only changes between the two if
somebody or an automation sets `roomTemperature.mode`. There is one target for both, so set a warmer one for cooling.

If the room is in `"rooms"`, give it `bedroom` instead of its name. Then it's in that room in the app. Colder at night or
while everybody is away is another automation, which uses the thermostat of the room like any device:
`keep(roomTemperature.targetTemperature, () => (time.isBetween("22:00", "06:00") ? celsius(18) : undefined))` with
`import { roomTemperature } from "./temperature-in-bedroom"`. Don't change the file that the app has made for the room, so
that people can go on changing it there.

A virtual device is a class. It shows up in the app like any other device, with its history, and other rules can use it:

```ts
import { celsius, computed, degrees, observable, Thermostat, type Switch, type TemperatureSensor } from "home";
import { bathroomHeater, bathroomSensor } from "devices";

class VirtualThermostat extends Thermostat {
  readonly targetTemperature = observable(celsius(21));
  readonly temperature = computed(() => this.sensor.temperature());
  readonly isHeating = computed(() => this.temperature() < this.targetTemperature().minus(degrees(0.2)));

  constructor(name: string, heater: Switch, private readonly sensor: TemperatureSensor) {
    super(name);
    this.keep(heater.isOn, this.isHeating, { failSafe: "off" });
  }
}

export const bathroom = new VirtualThermostat("Bathroom", bathroomHeater, bathroomSensor);
```

When you save, the hub checks the code and says what is wrong with its line. Nothing is saved until that is corrected.
Afterwards, read what each rule says that it's doing now, and what the automation would have done in the last days. Is that
what the person wants on each of these days? Correct it if it isn't. For a big change of something that people rely on, look
at these days first with `only_try`, and tell them what will be different.

People can't edit the code. They tell you, so describe what a rule does in their words. They can always read the code in
Smart home > Automations. If somebody asks for it here, show it with `automation(id, { code: true })` instead of a copy.

On a page of the wiki belongs why the home does something, such as what somebody needs or what you found out about the
house. What an automation does changes, so never write it down there. Show it as it is now, with a live block:

````
```live
const view = () => automation("its id")
```
````
