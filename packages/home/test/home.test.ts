import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import {
  ago, at, celsius, computed, degrees, devices, fahrenheit, keep, Mode, observable, percent, unknown, whenever, Light, Plug, PowerMeter, Thermostat,
  Button, ColorLight, DimmableLight, Heater, MediaPlayer, MultiMode, RoomThermostat, Scene, Speaker, Switch, Television, VirtualScene, toggleAll, watts, Temperature, type TemperatureSensor,
  type BatteryPowered, type Borrowed, type ContactSensor, Device, electricity, expect, presence, tell, test as aTest, time, weather,
} from "../src/index.ts";
import {
  act, answer, arrange, borrow, borrowed, claims, coming, describeDevices, deviceAs, due, floorAs, gone, happened, hear, learned, lend, lent, lentNow, logged, namesFor, ordered, overview, published, recalled, recalls, roomAs, row, run, saved, stopFile,
  stepped, steps, tested, testsOf, told, tryTest, unheard, values,
} from "./pretend.ts";
import type { Row } from "../src/host.ts";
import { setElectricity } from "../src/electricity.ts";
import { setWeather } from "../src/weather.ts";

afterEach(() => {
  for (const { file } of overview()) stopFile(file);
  ordered.length = logged.length = 0;
  saved.clear();
  assert.equal(published.size, 0, "nothing is left of a file that ended");
  assert.equal(claims.size, 0);
});

const lamp = (is_on: boolean, more = {}) => ({
  id: "lamp", name: "Sofa lamp", as: "sofaLamp",
  rows: [row("lamp/1", "Sofa lamp", "light", { is_on, level: 40, can: ["on", "off", "level"], ...more })],
});

test("a lamp says what it is and does what it's asked", async () => {
  hear([lamp(false)]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  assert.ok(it instanceof Light && it instanceof Switch && it instanceof DimmableLight);
  assert.ok(!((it as unknown) instanceof ColorLight));
  assert.equal(it.isOn(), false);
  assert.ok(it.level().equals(percent(40)));

  const done = it.turnOnAsync();
  assert.deepEqual(ordered.map(({ row, command }) => [row, command.do]), [["lamp/1", "on"]]);
  assert.equal(it.isOn(), false, "only the lamp decides what is true");
  assert.equal(it.isOn.expected(), true);
  answer();
  await done;
  assert.equal(it.isOn.expected(), false, "it has answered, and didn't say that it is on");
  hear([lamp(true)]);
  assert.equal(it.isOn(), true);
  assert.equal(deviceAs("sofaLamp"), it, "it stays the same object");

  const failed = it.turnOffAsync();
  answer("It didn't answer.");
  await assert.rejects(failed, /It didn't answer/);

  hear([lamp(true, { reachable: false })]);
  assert.equal(it.isOn.ifUnknown(false), false);
  assert.equal(it.isReachable(), false);
});

test("one button turns several lamps on and off together", () => {
  const ceiling = (is_on: boolean, more = {}) => ({
    id: "ceiling", name: "Ceiling", as: "ceiling", rows: [row("ceiling/1", "Ceiling", "light", { is_on, can: ["on", "off"], ...more })],
  });
  hear([lamp(true), ceiling(false)]);
  const both = [deviceAs("sofaLamp"), deviceAs("ceiling")] as Light[];
  const press = () => {
    ordered.length = 0;
    toggleAll(both);
    return ordered.map(({ row, command }) => `${row} ${command.do}`).join();
  };
  assert.equal(press(), "lamp/1 off,ceiling/1 off");
  assert.equal(press(), "lamp/1 on,ceiling/1 on", "the second press comes before they have answered");
  answer();
  hear([lamp(false), ceiling(true, { reachable: false })]);
  assert.equal(press(), "lamp/1 on,ceiling/1 on", "nobody knows what one is that is offline");
  answer();
});

test("the hub tells about all devices once code looks at them", () => {
  hear([lamp(true)]);
  unheard.push({ id: "ceiling", name: "Ceiling", as: "ceiling", rows: [row("ceiling/1", "Ceiling", "light", { is_on: true, can: ["on", "off"] })] });
  const { lit } = run("lit", () => ({ lit: computed(() => devices.of(Light).filter((light) => light.isOn()).map(({ name }) => name).join()) }));
  assert.equal(lit(), "Sofa lamp,Ceiling", "also in the middle of something that is worked out");
  assert.equal(unheard.length, 0);
  hear([lamp(false)]);
  assert.equal(lit(), "Ceiling");
  gone(["ceiling"]);
  assert.equal(lit(), "");
});

test("a device can be several things, and have parts", () => {
  hear([
    { id: "plug", name: "Heater", as: "heater", rows: [
      row("plug/1", "Heater", "switch", { what: "outlet", is_on: true, can: ["on", "off"], details: { inside: "plug", power: 1200 } }),
    ] },
    { id: "remote", name: "Hall remote", as: "hallRemote", rows: [1, 2].map((number) =>
      row(`remote/${number}`, `Hall remote ${number}`, "other", { what: "button", details: { inside: "remote", battery: 80 } })) },
  ]);
  const heater = deviceAs("heater") as Plug & PowerMeter;
  assert.ok(heater instanceof Plug && (heater as unknown) instanceof PowerMeter);
  assert.ok(heater.power().equals(watts(1200)));
  heater.toggle();
  assert.equal(ordered.at(-1)?.command.do, "off");

  const remote = deviceAs("hallRemote") as unknown as { button1: Button; button2: Button } & BatteryPowered;
  let presses = 0;
  run("remote", () => ({ rule: whenever(remote.button2.pressed, () => presses++) }));
  happened("remote", "remote/2", "pressed");
  happened("remote", "remote/1", "pressed");
  assert.equal(presses, 1);
  assert.ok(remote.battery().equals(percent(80)));
  assert.deepEqual(devices.of(Button).map(({ name }) => name), ["Hall remote 1", "Hall remote 2"]);

  assert.equal(
    describeDevices([{ id: "remote", name: "Hall remote", as: "hallRemote", rows: [1, 2].map((number) => row(`${number}`, "", "other", { what: "button" })) }]),
    'import type { Button, Device } from "home";\n\n/** Hall remote */\nexport declare const hallRemote: Device & { readonly button1: Button; readonly button2: Button };\n',
  );
  assert.deepEqual(namesFor(["Stikk stue", "Stikk stue", "2. etasje", "Rom Åse", "new"], []), ["stikkStue", "stikkStue2", "device2Etasje", "romÅse", "new2"]);
});

test("rules see devices that come later, and one that is gone doesn't stop a file", () => {
  const { lights } = run("lights", () => ({ lights: computed(() => devices.of(Light).map(({ name }) => name).join()) }));
  let seen = "";
  run("other", () => ({ rule: whenever(lights.changed, (now) => void (seen = now)) }));
  hear([{ id: "new", name: "New lamp", as: "newLamp", rows: [row("new/1", "New lamp", "light", { is_on: false, can: ["on", "off"] })] }]);
  assert.match(seen, /New lamp/);
  gone(["new"]);
  assert.doesNotMatch(seen, /New lamp/);
  assert.equal((deviceAs("newLamp") as Light).name, "New lamp");
});

test("a lamp on a plug is a light, and its plug is none of the devices", () => {
  const { lights, plugs, all } = run("all", () => ({
    lights: computed(() => devices.of(Light).map(({ name }) => name).join()),
    plugs: computed(() => devices.of(Plug).map(({ name }) => name).join()),
    all: computed(() => [...devices].map(({ name }) => name).join()),
  }));
  const plug = { id: "socket", name: "Window plug", as: "windowPlug", rows: [
    row("socket/1", "Window plug", "switch", { what: "outlet", is_on: true, can: ["on", "off"] }),
  ] };
  const tree = (made_of: string[]) => ({ id: "tree", name: "Tree", as: "tree", rows: [
    row("tree/1", "Tree", "light", { what: "christmas_tree", is_on: true, can: ["on", "off"], details: { made_of } }),
  ] });
  hear([plug, tree(["socket/1"])]);
  assert.ok(deviceAs("tree") instanceof Light && !((deviceAs("tree") as unknown) instanceof DimmableLight));
  assert.match(lights(), /Tree/);
  assert.doesNotMatch(plugs(), /Window plug/);
  assert.doesNotMatch(all(), /Window plug/);
  assert.ok(deviceAs("windowPlug") instanceof Plug, "code can still name it");
  const before = deviceAs("tree");
  hear([tree([])]);
  assert.match(plugs(), /Window plug/, "it's on its own again");
  assert.equal(deviceAs("tree"), before);
  hear([{ id: "oil", name: "Oil heater", as: "oilHeater", rows: [row("oil/1", "Oil heater", "switch", { what: "heater", is_on: false, can: ["on", "off"] })] }]);
  assert.deepEqual(devices.of(Heater).map(({ name }) => name), ["Oil heater"]);
  gone(["socket", "tree", "oil"]);
});

test("a keep claims a state, and lets go of it with its file", () => {
  hear([lamp(false)]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  const { guests } = run("evening", () => {
    const guests = observable(false, { label: "We have guests" });
    keep(it.isOn, guests, { label: "Light for guests" });
    return { guests };
  });
  assert.deepEqual([...claims.values()].map(({ file, row, state, wanted }) => [file, row, state, wanted?.do]), [["evening", "lamp/1", "isOn", "off"]]);
  assert.equal(published.get("evening/guests")?.name, "We have guests");
  assert.ok(act("evening/guests", { do: "on" }));
  assert.equal(guests(), true);
  assert.equal([...claims.values()][0]?.wanted?.do, "on");
  assert.equal(published.get("evening/guests")?.is_on, true);

  const [{ rules }] = overview() as [ReturnType<typeof overview>[0]];
  assert.equal(rules.length, 1);
  const { kind, label, keeps, because } = rules[0]!;
  assert.deepEqual([kind, label, keeps?.row, keeps?.label, keeps?.value], ["keep", "Light for guests", "lamp/1", "Sofa lamp: Is on", true]);
  assert.deepEqual(because, []);
});

test("a keep says what it will want of a device", (context) => {
  // It's 01:00 at home.
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 0 });
  hear([lamp(false)]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  const { guests } = run("evening", () => {
    const guests = observable(false);
    keep(it.isOn, () => (time.isBetween("18:00", "23:00") ? true : time.isBetween("23:00", "06:00") ? guests() : undefined));
    keep(it.level, () => (guests() ? percent(100) : percent(40)));
    return { guests };
  });
  const comes = () => [...coming.values()].map((all) => all.map(({ at, wanted }) => `${at / 3_600_000 + 1}: ${wanted?.do}`));
  assert.deepEqual(comes(), [["6: undefined", "18: on", "23: off"]], "what never changes by itself isn't worth a word");
  context.mock.timers.tick(5 * 3_600_000);
  assert.deepEqual(comes(), [["18: on", "23: off", "30: undefined"]]);
  act("evening/guests", { do: "on" });
  assert.ok(guests());
  assert.deepEqual(comes(), [["18: on", "30: undefined"]]);
  stopFile("evening");
  assert.equal(coming.size, 0);
});

test("a keep can say how long a hand counts, and what is safe", () => {
  hear([lamp(false)]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  run("warm", () => ({ rule: keep(it.isOn, () => true, { byHand: "30 min", failSafe: "off" }) }));
  assert.deepEqual([...claims.values()].map(({ byHand, failSafe }) => [byHand, failSafe]), [[1_800_000, "off"]]);
  assert.throws(() => keep(it.level, () => percent(40), { failSafe: "off" }), /only for the isOn/);
});

test("a file goes on after a restart where it was", () => {
  let runs = 0;
  const file = () => {
    const isAway = observable(false);
    const house = new Mode("House", ["Normal", "Vacation"]);
    const warm = observable(celsius(21));
    whenever(() => house() === "Vacation", () => runs++, { label: "Vacation" });
    whenever(() => !isAway(), () => runs += 100, { label: "Home again" });
    return { isAway, house, warm };
  };
  const first = run("house", file);
  assert.equal(runs, 100);
  first.house.set("Vacation");
  first.isAway.set(true);
  first.warm.set(fahrenheit(50));
  assert.equal(runs, 101);
  assert.throws(() => first.house.set("Party" as never), /isn't a mode/);
  assert.ok(first.house instanceof (Mode as unknown as Function));

  const again = run("house", file);
  assert.equal(again.house(), "Vacation");
  assert.ok(again.warm().equals(celsius(10)));
  assert.equal(runs, 101, "nothing has become true just because of the restart");
  again.isAway.set(false);
  assert.equal(runs, 201);
  assert.deepEqual(published.get("house/house")?.details.modes, ["Normal", "Vacation"]);
  assert.equal(published.get("house/warm")?.target, 10);
  act("house/warm", { do: "target", to: 19 });
  assert.equal(again.warm().celsius, 19);
});

test("what was missed because the hub restarted still happens", (context) => {
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: Date.parse("2027-01-04T06:20:00+01:00") });
  const go = (minutes: number) => {
    for (let step = 0; step < minutes * 6; step++) context.mock.timers.tick(10_000);
  };
  const did: string[] = [];
  const file = () => {
    whenever(at("06:30"), () => did.push("warm"));
    whenever(at("06:25", { on: ["Tuesday"] }), () => did.push("other day"));
    return {};
  };
  /** The hub is off for a while, and nobody has ended the file. */
  const restart = (minutes: number) => {
    const before = structuredClone([...saved]);
    stopFile("week");
    saved.clear();
    for (const [name, value] of before) saved.set(name, value);
    go(minutes);
    run("week", file);
  };
  run("week", file);
  go(8);
  restart(5);
  assert.deepEqual(did, [], "the devices need a moment");
  go(1);
  assert.deepEqual(did, ["warm"]);
  restart(1);
  go(5);
  assert.deepEqual(did, ["warm"], "only once");
  go(24 * 60 - 25);
  restart(25);
  go(5);
  assert.deepEqual(did, ["warm"], "after so long, it's another time");
  // Somebody turns it off shortly before, and on again shortly after.
  go(24 * 60 - 20);
  stopFile("week");
  go(10);
  run("week", file);
  go(5);
  assert.deepEqual(did, ["warm"]);
});

test("settings go up and down in steps that make sense", () => {
  run("steps", () => ({
    bright: observable(percent(40)), warm: observable(celsius(21)), most: observable(1500), minutes: observable(45),
    times: observable(0), share: observable(0.25),
  }));
  const steps = (key: string) => {
    const { step, least, most } = published.get(`steps/${key}`)!.details;
    return [step, least, most];
  };
  assert.deepEqual(steps("bright"), [5, 0, 100]);
  assert.deepEqual(["warm", "most", "minutes", "times", "share"].map((key) => steps(key)[0]), [0.5, 100, 1, 1, 0.01]);
});

test("a lamp does what it did a week ago", (context) => {
  const HOUR = 3_600_000;
  const WEEK = 7 * 24 * HOUR;
  const noon = Date.UTC(2027, 0, 15, 12);
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: noon });
  const go = (hours: number) => context.mock.timers.tick(hours * HOUR);
  const was = (is_on: boolean, more = {}) => lamp(is_on, more).rows[0]!;
  hear([lamp(false)]);
  recalls.length = 0;
  run("vacation", () => {
    const sofaLamp = deviceAs("sofaLamp") as Light;
    keep(sofaLamp.isOn, () => ago(sofaLamp.isOn, "7 days")());
    assert.throws(() => ago(computed(() => true), "7 days"), /needs a value of a real device/);
    return {};
  });
  const wanted = () => [...claims.values()].map(({ wanted }) => wanted?.do);
  const { next } = run("next", () => ({ next: ago((deviceAs("sofaLamp") as Light).isOn, "7 days").ahead("2 h") }));
  assert.deepEqual(wanted(), [undefined]);
  assert.deepEqual(recalls.map(({ row, from, until }) => [row, from, until]), [["lamp/1", noon - WEEK, noon - WEEK + 30 * HOUR]]);

  const before = noon - WEEK;
  recalled(recalls[0]!.id, [[before, was(true)], [before + HOUR, was(false)], [before + 7 * HOUR, was(false, { reachable: false })], [before + 8 * HOUR, was(true)]]);
  assert.deepEqual(wanted(), ["on"]);
  assert.deepEqual(next().map(({ at, value }) => [at - noon, value]), [[HOUR, false]]);
  assert.equal(recalls.length, 1);
  go(1);
  assert.deepEqual(wanted(), ["off"]);
  // It asks for the next day early enough, and goes on meanwhile.
  go(5);
  assert.deepEqual(recalls.slice(1).map(({ from, until }) => [from - before, until - before]), [[6 * HOUR, 36 * HOUR]]);
  assert.deepEqual(wanted(), ["off"]);
  go(1);
  assert.deepEqual(wanted(), [undefined], "nobody knows, so the lamp stays as it is");
  recalled(recalls[1]!.id, [[before + 6 * HOUR, was(false)], [before + 8 * HOUR, was(true)], [before + 31 * HOUR, was(false)]]);
  assert.deepEqual(wanted(), ["off"]);
  go(1);
  assert.deepEqual(wanted(), ["on"]);
  go(22.9);
  const { id, from } = recalls.at(-1)!;
  recalled(id, [[from, was(true)], [before + 31 * HOUR, was(false)]]);
  go(0.2);
  assert.deepEqual([wanted(), recalls.length], [["off"], 3]);
});

test("motion, doors and buttons show that someone is there", (context) => {
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: Date.now() + 24 * 60 * 60_000 });
  const sensor = (id: string, what: string, is_on: boolean, more = {}) => ({
    id, name: id, as: id, rows: [row(`${id}/1`, id, "sensor", { what, is_on, ...more })],
  });
  const vacuum = (is_on: boolean) => ({
    id: "robot", name: "Robot", as: "robot", rows: [row("robot/1", "Robot", "vacuum", { is_on, can: ["start", "dock"] })],
  });
  const go = (minutes: number) => context.mock.timers.tick(minutes * 60_000);
  hear([sensor("landing", "motion", false), sensor("backDoor", "door", false), vacuum(false)]);
  const { isNoticed, messages } = run("away", () => {
    whenever(presence.someoneNoticedWithin("1 h"), () => tell("everyone", "Someone is there"), { label: "Someone is there" });
    return { isNoticed: presence.someoneNoticedWithin("1 h"), messages: told.length };
  });
  const comes = () => told.length - messages;
  assert.equal(isNoticed(), false, "what a sensor says first is no sign");

  hear([sensor("landing", "motion", true)]);
  assert.deepEqual([isNoticed(), presence.lastSign().device.name, comes()], [true, "landing", 1]);
  go(180);
  assert.equal(isNoticed(), true, "it goes on");
  hear([sensor("landing", "motion", false)]);
  go(59);
  assert.equal(isNoticed(), true);
  go(2);
  assert.equal(isNoticed(), false);

  // One that was away and is back says nothing about anybody, but a door that is open now was opened by someone.
  hear([sensor("backDoor", "door", false, { reachable: false })]);
  hear([sensor("backDoor", "door", false), sensor("landing", "motion", false, { reachable: false })]);
  hear([sensor("landing", "motion", false)]);
  assert.deepEqual([isNoticed(), comes()], [false, 1]);
  hear([sensor("backDoor", "door", true)]);
  assert.deepEqual([isNoticed(), presence.lastSign().device.name, comes()], [true, "backDoor", 2]);
  go(61);

  hear([vacuum(true)]);
  hear([sensor("landing", "motion", true)]);
  hear([vacuum(false)]);
  hear([sensor("landing", "motion", false)]);
  assert.deepEqual([isNoticed(), comes()], [false, 2], "that was the robot");
  hear([{ id: "remote", name: "Remote", as: "remote", rows: [row("remote/1", "Remote", "other", { what: "button" })] }]);
  happened("remote", "remote/1", "pressed");
  assert.deepEqual([isNoticed(), presence.lastSign().device.name, comes()], [true, "Remote", 3]);
  assert.equal(presence.lastSign().at.getTime(), Date.now());
  told.splice(messages);
  gone(["landing", "backDoor", "robot", "remote"]);
});

test("a virtual thermostat is a thermostat like any other", () => {
  hear([{ id: "heater", name: "Floor", as: "floor", rows: [row("floor/1", "Floor", "switch", { what: "outlet", is_on: false, can: ["on", "off"] })] }]);
  const floor = deviceAs("floor") as Plug;
  class VirtualThermostat extends Thermostat {
    readonly temperature = observable<Temperature>(unknown);
    readonly targetTemperature = observable(celsius(21));
    readonly isHeating = computed(() => this.temperature() < this.targetTemperature());

    constructor(name: string, heater: Switch) {
      super(name);
      this.keep(heater.isOn, this.isHeating);
    }
  }
  const { bathroom } = run("bathroom", () => ({ bathroom: new VirtualThermostat("Bathroom floor", floor) }));
  assert.ok(bathroom instanceof Thermostat && bathroom instanceof Device);
  assert.ok(!((bathroom as unknown) instanceof Light));
  const shown = () => published.get("bathroom/bathroom")!;
  assert.deepEqual([shown().kind, shown().target, shown().value, shown().can], ["climate", 21, undefined, ["target", "later"]]);
  assert.equal([...claims.values()][0]?.wanted, undefined, "nobody knows how warm it is, so the heater stays as it is");
  bathroom.temperature.set(celsius(18));
  assert.deepEqual([shown().value, shown().state, shown().unit], [18, "heating", "°C"]);
  assert.equal([...claims.values()][0]?.wanted?.do, "on");
  assert.ok(act("bathroom/bathroom", { do: "target", to: 17 }));
  assert.equal([...claims.values()][0]?.wanted?.do, "off");
  assert.deepEqual(values.get("bathroom/bathroom")?.map(({ name, value }) => [name, value]), [["Temperature", 18], ["Target temperature", 17], ["Is heating", false]]);
  assert.deepEqual(devices.of(Thermostat), [bathroom]);

  bathroom.dispose();
  assert.equal(claims.size, 0);
  assert.deepEqual(devices.of(Thermostat), []);
});

test("a scene sets several devices, for people, buttons and rules", () => {
  hear([lamp(false), { id: "b", name: "Remote", as: "remote", rows: [row("b/1", "Remote", "sensor", { what: "button" })] }]);
  const { movieNight } = run("movie", () => {
    const sofa = deviceAs("sofaLamp") as DimmableLight;
    const movieNight = new VirtualScene("Movie night", () => {
      sofa.dimTo(percent(20));
      if (sofa.level().equals(percent(99))) throw new Error("Too bright");
    });
    whenever((deviceAs("remote") as unknown as Button).pressed, () => movieNight.start());
    return { movieNight };
  });
  assert.ok(movieNight instanceof Scene && movieNight instanceof Device);
  const { kind, can } = published.get("movie/movieNight")!;
  assert.deepEqual([kind, can], ["scene", ["run"]]);
  assert.equal(act("movie/movieNight", { do: "run" }), true);
  const level = ["lamp/1", "level", 20, "movie"];
  const on = ["lamp/1", "on", undefined, "movie"];
  const asked = () => ordered.splice(0).map(({ row, command, origin }) => [row, command.do, command.to, origin?.file]);
  assert.deepEqual(asked(), [level, on], "the hub knows which file did it");
  happened("b", "b/1", "pressed");
  assert.deepEqual(asked(), [level, on]);

  hear([lamp(true, { level: 99 })]);
  assert.equal(act("movie/movieNight", { do: "run" }), "Too bright", "whoever starts it gets to know that it failed");
  assert.match(logged.join(), /Too bright/);
});

test("a room reaches its temperature with what heats it", (context) => {
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 1_000_000 });
  const pump = (target: number, mode = "heat", state = "idle") => ({
    id: "pump", name: "Heat pump", as: "heatPump",
    rows: [row("pump/1", "Heat pump", "climate", { value: 19, target, unit: "°C", mode, state, is_on: mode !== "off", can: ["target", "mode"], details: { modes: ["heat", "cool", "off"] } })],
  });
  const plug = (is_on: boolean) => ({ id: "plug", name: "Heater", as: "heater", rows: [row("plug/1", "Heater", "switch", { what: "outlet", is_on, can: ["on", "off"] })] });
  const sensor = (value: number, reachable = true) => ({ id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value, unit: "°C", reachable })] });
  hear([pump(20), plug(false), sensor(19.5)]);
  const heater = deviceAs("heater") as Switch;
  const [heatPump, sensors] = [deviceAs("heatPump") as Thermostat, [deviceAs("sensor") as TemperatureSensor]];
  const wanted = () => [...claims.values()].map(({ row, state, wanted }) => `${row} ${state} ${wanted ? [wanted.do, wanted.to].filter((one) => one !== undefined).join(" ") : wanted}`);

  // A heater on a plug alone.
  const { small } = run("small", () => ({ small: new RoomThermostat("Small", { sensors, heatWith: [heater] }) }));
  assert.deepEqual(wanted(), ["plug/1 isOn on"]);
  assert.equal([...claims.values()][0]!.failSafe, "off");
  hear([sensor(20.2)]);
  assert.deepEqual(wanted(), ["plug/1 isOn on"], "it goes on until it is a bit warmer");
  hear([sensor(20.3)]);
  assert.deepEqual(wanted(), ["plug/1 isOn off"]);
  hear([sensor(19.8)]);
  assert.deepEqual(wanted(), ["plug/1 isOn off"], "and waits until it is a bit colder");
  hear([sensor(19.8, false)]);
  assert.deepEqual(wanted(), ["plug/1 isOn undefined"], "nobody knows it, so the plug goes off after a while");
  hear([sensor(19.6)]);
  const shown = () => published.get("small/small")!;
  assert.deepEqual([shown().kind, shown().mode, shown().details.modes, shown().can], ["climate", "heat", ["heat", "off"], ["target", "mode", "later"]]);
  assert.deepEqual([...published.keys()].filter((key) => key.startsWith("small")), ["small/small"], "it is one device");
  assert.ok(act("small/small", { do: "mode", to: "off" }));
  assert.deepEqual(wanted(), ["plug/1 isOn off"]);
  assert.ok(small instanceof MultiMode && small instanceof Thermostat);
  small.dispose();

  // The heat pump does it, and the heater helps when that isn't enough.
  const { living } = run("living", () => ({ living: new RoomThermostat("Living room", { sensors, heatWith: [heatPump, heater] }) }));
  living.targetTemperature.set(celsius(22));
  assert.deepEqual(wanted(), ["pump/1 targetTemperature target 22", "plug/1 isOn off"]);
  context.mock.timers.tick(29 * 60_000);
  assert.deepEqual(wanted()[1], "plug/1 isOn off");
  context.mock.timers.tick(60_000);
  assert.deepEqual(wanted()[1], "plug/1 isOn on", "half an hour is long enough");
  const through = () => published.get("living/living")!.details.through;
  assert.deepEqual(through(), []);
  hear([pump(22, "heat", "heating"), plug(true)]);
  assert.deepEqual([through(), published.get("living/living")!.state], [["Heat pump", "Heater"], "heating"]);
  hear([sensor(21.5)]);
  assert.deepEqual(wanted()[1], "plug/1 isOn on", "it helps until the room is warm");
  hear([sensor(22.3)]);
  assert.deepEqual(wanted()[1], "plug/1 isOn off");
  hear([sensor(21.5)]);
  assert.deepEqual(wanted()[1], "plug/1 isOn off");
  // In summer it only cools.
  hear([pump(22, "cool")]);
  assert.deepEqual(wanted()[1], "plug/1 isOn on");
  hear([pump(22, "heat")]);
  ordered.length = 0;
  living.mode.set("off");
  assert.deepEqual([ordered.map(({ row, command }) => `${row} ${command.do} ${command.to}`), wanted()], [["pump/1 mode off"], ["pump/1 targetTemperature null", "plug/1 isOn off"]]);
  living.dispose();
  assert.throws(() => run("none", () => ({ it: new RoomThermostat("None", { heatWith: [heater] }) })), /needs a sensor/);
  assert.throws(() => run("none", () => ({ it: new RoomThermostat("None", { sensors }) })), /needs something in heatWith or coolWith/);
});

test("a room is heated or cooled, and never both", (context) => {
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 1_000_000 });
  const climate = (id: string, as: string, can: string[], more: object) => ({
    id, name: as, as, rows: [row(`${id}/1`, as, "climate", { value: 24, target: 21, unit: "°C", state: "idle", is_on: true, can, ...more })],
  });
  const pump = (mode: string, state = "idle") => climate("pump", "heatPump", ["target", "mode"], { mode, state, details: { modes: ["heat", "cool", "auto", "off"] } });
  const plug = (id: string, as: string) => ({ id, name: as, as, rows: [row(`${id}/1`, as, "switch", { what: "outlet", is_on: false, can: ["on", "off"] })] });
  const sensor = (value: number, reachable = true) => ({ id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value, unit: "°C", reachable })] });
  hear([pump("heat"), climate("warm", "warmFloor", ["target"], {}), plug("plug", "heater"), plug("fan", "fan"), sensor(24)]);
  const wanted = () => Object.fromEntries([...claims.values()].map(({ row, wanted }) => [row.split("/")[0], wanted?.to ?? wanted?.do ?? wanted]));
  const modes = () => ordered.splice(0).filter(({ command }) => command.do === "mode").map(({ row, command }) => `${row} ${command.to}`);
  const [heatPump, floor] = [deviceAs("heatPump") as Thermostat, deviceAs("warmFloor") as Thermostat];
  const [heater, fan] = [deviceAs("heater") as Switch, deviceAs("fan") as Switch];
  const sensors = [deviceAs("sensor") as TemperatureSensor];
  const { living } = run("living", () => ({
    living: new RoomThermostat("Living room", { sensors, heatWith: [heatPump, floor, heater], coolWith: [heatPump, fan], target: celsius(21) }),
  }));
  const shown = () => published.get("living/living")!;
  assert.deepEqual([shown().mode, shown().details.modes], ["heat", ["heat", "cool", "off"]]);
  assert.deepEqual(wanted(), { pump: 21, warm: 20, plug: "off", fan: "off" }, "it is warm enough, and nothing cools");
  modes();

  living.mode.set("cool");
  assert.deepEqual(modes(), ["pump/1 cool"]);
  hear([pump("cool", "cooling")]);
  assert.deepEqual(wanted(), { pump: 21, warm: 5, plug: "off", fan: "off" }, "what only heats is turned down");
  assert.deepEqual([shown().state, shown().details.through], ["cooling", ["heatPump"]]);
  context.mock.timers.tick(30 * 60_000);
  assert.equal(wanted().fan, "on", "the fan helps when that isn't enough");
  hear([sensor(20.9)]);
  assert.equal(wanted().fan, "on", "it goes on until it is a bit colder");
  hear([sensor(20.7)]);
  assert.equal(wanted().fan, "off");
  hear([sensor(23), { ...pump("cool"), rows: pump("cool").rows.map((row) => ({ ...row, reachable: false })) }]);
  assert.equal(wanted().fan, "on", "it does it alone when the heat pump is gone");
  hear([sensor(23, false)]);
  assert.equal(wanted().fan, undefined, "nobody knows it, so the fan goes off after a while");
  hear([sensor(23), pump("auto")]);

  modes();
  living.mode.set("heat");
  assert.deepEqual(modes(), [], "a heat pump that decides itself can do both");
  living.mode.set("off");
  assert.deepEqual([modes(), wanted()], [["pump/1 off"], { pump: null, warm: 5, plug: "off", fan: "off" }]);
  living.dispose();
  const { attic } = run("attic", () => ({ attic: new RoomThermostat("Attic", { sensors, coolWith: [fan] }) }));
  assert.deepEqual([attic.mode(), attic.mode.modes, wanted()], ["cool", ["cool", "off"], { fan: "on" }]);
  attic.dispose();
});

test("somebody plans a change, and what comes next is known before", (context) => {
  // It's 01:00 at home.
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 0 });
  const at = (hours: number) => new Date((hours - 1) * 3_600_000);
  const comes = (row: string) => (published.get(row)?.details.later ?? []).map(({ at: when, do: name, to, is_planned }) =>
    `${(Date.parse(when) / 3_600_000) + 1}: ${name} ${String(to)}${is_planned ? ", planned" : ""}`);
  const house = () => {
    const mode = new Mode("House", ["Home", "Vacation"]);
    const warm = observable(celsius(18), { label: "Warm" });
    keep(warm, () => (mode() === "Vacation" ? celsius(14) : time.isBetween("06:00", "22:00") ? celsius(21) : celsius(18)));
    return { mode, warm };
  };
  const before = run("house", house);
  assert.deepEqual([before.warm().celsius, comes("house/warm")], [18, ["6: target 21"]]);
  assert.deepEqual([comes("house/mode"), published.get("house/mode")?.can], [[], ["mode", "later"]]);

  act("house/mode", { do: "mode", to: "Vacation" });
  assert.deepEqual([before.warm().celsius, comes("house/warm")], [14, []]);
  assert.ok(act("house/mode", { do: "later", to: { at: at(20).toISOString(), do: "mode", to: "Home" } }));
  assert.deepEqual([comes("house/mode"), comes("house/warm")], [["20: mode Home, planned"], ["20: target 21"]]);
  assert.deepEqual(before.warm.ahead("24 h")().map(({ at, value }) => [at / 3_600_000 + 1, value.celsius]), [[20, 21], [22, 18]]);
  // What somebody sets by hand holds until the rule wants something else.
  act("house/warm", { do: "target", to: 16 });
  assert.deepEqual([before.warm().celsius, comes("house/warm")], [16, ["20: target 21"]]);

  // A plan is still there after a restart, and can be cancelled.
  stopFile("house");
  const after = run("house", house);
  assert.deepEqual([after.mode(), after.mode.planned(), comes("house/mode")], ["Vacation", [{ at: at(20), value: "Home" }], ["20: mode Home, planned"]]);
  // There can be several, and each can be cancelled.
  const plan = (hours: number, to: string, cancel?: true) => act("house/mode", { do: "later", to: { at: at(hours).toISOString(), do: "mode", to, cancel } });
  plan(40, "Home");
  plan(30, "Vacation");
  plan(30, "Home", true);
  plan(35, "Vacation");
  assert.deepEqual(comes("house/mode"), ["20: mode Home, planned", "35: mode Vacation, planned", "40: mode Home, planned"]);
  act("house/mode", { do: "later" });
  assert.deepEqual([after.mode.planned(), comes("house/mode"), Object.keys(saved.get("house")!)], [[], [], ["mode", "warm"]]);
  assert.equal(act("house/mode", { do: "later", to: { at: at(20).toISOString(), do: "mode", to: "Party" } }), false);

  after.mode.setAt("03:30", "Home");
  assert.throws(() => after.mode.setAt("03:30", "Party" as "Home"), /isn't a mode/);
  context.mock.timers.tick(2.5 * 3_600_000 - 1);
  assert.equal(after.mode(), "Vacation");
  due.length = 0;
  context.mock.timers.tick(1);
  assert.deepEqual([after.mode(), after.warm().celsius, after.mode.planned()], ["Home", 18, []]);
  assert.deepEqual(due, [["house/mode", { do: "mode", to: "Home" }]], "the hub counts it as by hand");

  // What was due while the hub was off happens at the start.
  after.warm.setAt(at(5), celsius(23));
  after.warm.setAt(at(4.5), celsius(25));
  stopFile("house");
  context.mock.timers.setTime(5 * 3_600_000);
  const late = run("house", house);
  context.mock.timers.tick(1);
  assert.deepEqual([late.warm().celsius, late.warm.planned()], [23, []]);
});

test("a room begins to heat early enough to be warm in time", (context) => {
  const HOUR = 3_600_000;
  // It's 01:00 at home.
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 0 });
  const clock = () => new Date(Date.now() + HOUR).toISOString().slice(11, 16);
  const until = (time: string) => {
    while (clock() !== time) context.mock.timers.tick(60_000);
  };
  const sensor = (value: number) => hear([{ id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value, unit: "°C" })] }]);
  hear([{ id: "plug", name: "Heater", as: "heater", rows: [row("plug/1", "Heater", "switch", { what: "heater", is_on: false, can: ["on", "off"] })] }]);
  sensor(18);
  const at = (name: string) => deviceAs(name) as never;
  const { bedroom } = run("heating", () => {
    const bedroom = new RoomThermostat("Bedroom", { sensors: [at("sensor")], heatWith: [at("heater")], target: celsius(18) });
    keep(bedroom.targetTemperature, () => (time.isBetween("06:30", "08:00") || time.isBetween("16:00", "22:00") ? celsius(21) : celsius(18)));
    return { bedroom };
  });
  const isOn = () => [...claims.values()][0]?.wanted?.do === "on";
  const comes = () => published.get("heating/bedroom")?.details.later?.map(({ at, to, starts }) =>
    [at, starts].map((at) => at && new Date(Date.parse(at) + HOUR).toISOString().slice(11, 16)).join(` ${String(to)} `));

  // Nothing is known about the room yet: 3 hours for 3 degrees.
  assert.deepEqual([isOn(), comes()], [false, ["06:30 21 03:30"]]);
  // It loses more when it's cold outside.
  learned("heating/bedroom", { heat: { gain: 3, loss: 0.05 }, outside: -10 });
  assert.deepEqual(comes(), ["06:30 21 04:31"]);
  learned("heating/bedroom", { heat: { gain: 1, loss: 0.05 }, outside: 20 });
  until("03:33");
  assert.equal(isOn(), false);
  until("03:40");
  assert.deepEqual([isOn(), comes()], [true, ["06:30 21 03:34"]]);
  assert.equal(bedroom.targetTemperature().celsius, 18, "people see what counts now");
  sensor(19.5);
  learned("heating/bedroom", null);
  until("04:00");
  assert.equal(isOn(), true, "it goes on, although it would also be enough later");
  sensor(21.4);
  assert.equal(isOn(), false);
  until("06:30");
  assert.deepEqual([bedroom.targetTemperature().celsius, comes()], [21, ["08:00 18 "]]);

  // Whoever sets it by hand in the meantime doesn't want that.
  until("08:00");
  sensor(17.9);
  until("13:00");
  assert.equal(isOn(), true);
  act("heating/bedroom", { do: "target", to: 17 });
  assert.equal(isOn(), false);
  until("15:59");
  assert.equal(isOn(), false);
  until("16:00");
  assert.deepEqual([isOn(), bedroom.targetTemperature().celsius], [true, 21]);

  // A plan counts like a schedule, and a room that never gets so warm begins early.
  until("23:00");
  sensor(18.4);
  sensor(18);
  act("heating/bedroom", { do: "later", to: { at: new Date(20 * HOUR + 24 * HOUR).toISOString(), do: "target", to: 23 } });
  const pace = () => published.get("heating/bedroom")?.details.pace;
  assert.deepEqual(pace(), { work: "heat", per_hour: 1 });
  learned("heating/bedroom", { heat: { gain: 1, loss: 0.1 }, outside: 5 });
  assert.deepEqual([isOn(), pace()], [false, { work: "heat", per_hour: 0, most: 14.5, is_learned: true }]);
  // It takes a whole night to get there.
  learned("heating/bedroom", { heat: { gain: 1, loss: 0.05 }, outside: 2 });
  assert.deepEqual([isOn(), pace()], [true, { work: "heat", per_hour: 0.2, most: 21.5, is_learned: true }]);
  assert.equal(published.get("heating/bedroom")?.details.later?.find(({ to }) => to === 23)?.is_planned, true);
  act("heating/bedroom", { do: "mode", to: "off" });
  assert.equal(isOn(), false);
  gone(["sensor", "plug"]);
});

test("rules know the rooms, and a room knows its devices", () => {
  const sofa = lamp(false);
  const plug = { id: "plug", name: "Heater", as: "heater", rows: [row("plug/1", "Heater", "switch", { what: "outlet", is_on: false, can: ["on", "off"] })] };
  const sensor = { id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value: 19, unit: "°C" })] };
  hear([sofa, plug, sensor]);
  const layout = (name: string, places: Record<string, string>) => ({
    floors: [{ id: "f1", name: "Upstairs", as: "upstairs" }],
    rooms: [{ id: "r1", name, as: "bedroom", floor: "f1" }, { id: "r2", name: "Attic", as: "attic" }],
    places,
  });
  arrange(layout("Bedroom", { "plug/1": "r1", "sensor/1": "r1" }));
  const [bedroom, upstairs, heater] = [roomAs("bedroom"), floorAs("upstairs"), deviceAs("heater")];
  assert.ok(heater.room === bedroom && bedroom.floor === upstairs);
  assert.equal(deviceAs(sofa.as).room, undefined);
  assert.deepEqual([...upstairs.devices].map(({ name }) => name), ["Heater", "Sensor"]);
  assert.deepEqual(upstairs.rooms.map(({ name }) => name), ["Bedroom"]);
  assert.deepEqual([roomAs("gone").name, [...roomAs("gone").devices]], ["Gone", []]);

  const { temperature, count } = run("bedroom", () => ({
    temperature: new RoomThermostat(bedroom, { sensors: [deviceAs("sensor") as TemperatureSensor], heatWith: [heater as Switch], target: celsius(18) }),
    count: computed(() => bedroom.devices.of(Switch).length),
  }));
  const shown = () => published.get("bedroom/temperature")!;
  assert.deepEqual([shown().name, shown().room_id, shown().target, shown().details.through], ["Bedroom", "r1", 18, []]);
  assert.equal(count(), 1);
  assert.ok(temperature.room === bedroom);
  arrange(layout("Leo's room", { "sensor/1": "r1", "bedroom/temperature": "r2" }));
  assert.equal(shown().name, "Leo's room", "it has the name of its room");
  assert.equal(count(), 0);
  assert.ok(temperature.room === roomAs("attic"), "people decide where something is");
  assert.equal(shown().room_id, "r1");
  arrange({ floors: [], rooms: [], places: {} });
  temperature.dispose();
});

test("mistakes are said where they are, and what works goes on", () => {
  hear([lamp(false)]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  const isOn = observable(false);
  run("broken", () => ({
    first: whenever(isOn, () => { throw new Error("Nobody thought of this"); }, { label: "Broken one" }),
    second: whenever(isOn, () => it.turnOn(), { label: "On again" }),
    third: whenever(isOn, () => tell("everyone", "It's on"), { label: "Says so" }),
  }));
  isOn.set(true);
  assert.equal(ordered.length, 1);
  assert.equal(ordered[0]!.origin?.file, "broken");
  assert.deepEqual(told, ["everyone: It's on"]);
  assert.match(logged.join(), /Nobody thought of this/);
  const rule = overview()[0]!.rules[0]!;
  assert.deepEqual([rule.label, rule.times, rule.problem], ["Broken one", 1, "Nobody thought of this"]);
  assert.throws(() => run("worse", () => { keep(it.isOn, () => true); throw new Error("Stops in the middle"); }), /Stops in the middle/);
  assert.equal(claims.size, 0);
});

test("a file elsewhere gets the devices and values of another file, and nothing more", () => {
  hear([
    { id: "plug", name: "Plug", as: "plug", rows: [row("plug/1", "Plug", "switch", { is_on: false, can: ["on", "off"] })] },
    { id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value: 20, unit: "°C" })] },
  ]);
  const [plug, sensor] = [deviceAs("plug") as Switch, deviceAs("sensor") as TemperatureSensor];
  const house = run("house", () => {
    const mode = new Mode("House", ["Normal", "Vacation"]);
    const warm = observable(celsius(21), { label: "Warm enough" });
    const isAway = computed(() => mode() === "Vacation", { label: "Away" });
    const limits = observable([celsius(5), celsius(25)]);
    return { mode, warm, isAway, limits, heating: new RoomThermostat(roomAs("bedroom"), { sensors: [sensor], heatWith: [plug], target: celsius(18) }), help: () => 1, number: 1 };
  });
  const given = JSON.parse(JSON.stringify(lend("house", Object.keys(house)))) as ReturnType<typeof lend>;
  assert.deepEqual(Object.keys(given!), ["mode", "warm", "isAway", "limits", "heating"]);
  assert.equal(lend("nobody", ["mode"]), undefined);
  borrow("house", given!);
  const at = (name: string) => borrowed("house", name);
  const mode = at("mode") as Borrowed<typeof house.mode>;
  const warm = at("warm") as Borrowed<typeof house.warm>;
  const isAway = at("isAway") as Borrowed<typeof house.isAway>;
  assert.deepEqual([mode(), [...mode.modes], isAway(), Number(warm())], ["Normal", ["Normal", "Vacation"], false, 21]);
  assert.ok((at("limits") as Borrowed<typeof house.limits>)()[1]! > warm());
  assert.ok(warm() instanceof Temperature);
  assert.equal("set" in (isAway as object), false);
  assert.equal(at("help"), undefined);
  const heating = at("heating") as Borrowed<typeof house.heating>;
  hear([{ id: "house/heating", name: "Bedroom", as: "", rows: [published.get("house/heating")!] }]);
  assert.ok(at("heating") instanceof Thermostat);
  assert.notEqual(at("heating"), house.heating);
  assert.ok(heating);

  // It asks for what it wants, and hears what has come of it.
  mode.set("Vacation");
  assert.deepEqual([ordered.at(-1)!.row, ordered.at(-1)!.command, mode(), mode.expected()], ["house/mode", { do: "mode", to: "Vacation" }, "Normal", "Vacation"]);
  lent.length = 0;
  act("house/mode", { do: "mode", to: "Vacation" });
  assert.deepEqual(lent.map(([name, value]) => `${name}: ${value}`), ["house/mode: Vacation", "house/isAway: true"]);
  for (const [name, value] of lent) lentNow("house", name.split("/")[1]!, { value });
  answer();
  assert.deepEqual([mode(), mode.expected(), isAway()], ["Vacation", "Vacation", true]);
  lentNow("house", "mode", {});
  assert.equal(mode.ifUnknown("Normal"), "Normal", "nobody says so any more");
  stopFile("house");
  lent.length = 0;
  house.warm.set(celsius(3));
  assert.deepEqual(lent, [], "it has ended");
});

test("a test says what it wants from the home that it runs in, one step after the other", async () => {
  hear([lamp(false), { id: "door", name: "Front door", as: "frontDoor", rows: [row("door/1", "Front door", "sensor", { what: "door", is_on: false, state: "closed" })] }]);
  const it = deviceAs("sofaLamp") as DimmableLight;
  const door = deviceAs("frontDoor") as unknown as ContactSensor;
  run("evening", () => {
    aTest("The lamp turns on", async (home) => {
      await home.setAsync(door.isOpen, true);
      expect(door.isOpen());
      await home.setAsync(it.level, percent(20));
      tell("Anna", "Hello");
      assert.deepEqual(home.messages, [{ to: "Anna", words: "Hello" }]);
      expect(it.isOn());
    });
    aTest("It checks nothing", async () => {}, { on: "2026-12-24" });
    return {};
  });
  assert.deepEqual(testsOf("evening")!.map(({ words, on }) => [words, on]), [["The lamp turns on", undefined], ["It checks nothing", "2026-12-24"]]);
  assert.throws(() => expect(true), /while a test runs/);
  const moment = () => new Promise((done) => setTimeout(done));

  tryTest("evening", 0);
  await moment();
  const [open] = steps.splice(0);
  assert.deepEqual([open!.words, (open!.what as { row: Row }).row.state], ["Front door: Is open = yes", "open"]);
  hear([{ id: "door", name: "Front door", as: "frontDoor", rows: [(open!.what as { row: Row }).row] }]);
  stepped(open!.id);
  await moment();
  const [dim] = steps.splice(0);
  assert.deepEqual([dim!.words, (dim!.what as { command: unknown }).command], ["Sofa lamp: Level = 20%", { do: "level", to: 20 }]);
  assert.equal(tested.length, 0);
  stepped(dim!.id);
  await moment();
  assert.equal(tested.splice(0)[0]?.words, "This isn't true");

  tryTest("evening", 1);
  await moment();
  assert.match(tested.splice(0)[0]!.words, /checks nothing/);
  told.length = 0;
});

test("automations know the weather, and what the forecast says", (context) => {
  const HOUR = 3_600_000;
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 0 });
  const { needsNoWater, temperatures } = run("garden", () => ({
    needsNoWater: computed(() => weather.isWet.ifUnknown(false) || weather.isWet.ahead("6 h").ifUnknown([]).length > 0),
    temperatures: weather.temperature.ahead("24 h"),
  }));
  assert.equal(needsNoWater(), false);
  assert.throws(() => weather.temperature(), /Temperature outside” is still unknown/);
  const hour = (from: number, temperature: number, precipitation = 0) =>
    ({ from: from * HOUR, until: (from + 1) * HOUR, temperature, precipitation, wind: 3, clouds: 40 });
  setWeather([hour(0, 10), hour(1, 12), hour(2, 12), hour(3, 11.5, 0.4)]);
  assert.deepEqual([needsNoWater(), weather.temperature().celsius, `${weather.gusts()}`], [true, 10, "3 m/s"]);
  assert.deepEqual(temperatures().map(({ at, value }) => [at / HOUR, value.celsius]), [[1, 12], [3, 11.5]]);
  context.mock.timers.tick(3 * HOUR);
  assert.deepEqual([weather.isWet(), `${weather.precipitation()}`], [true, "0.4 mm"]);
  context.mock.timers.tick(HOUR);
  assert.equal(weather.isWet.ifUnknown("unknown"), "unknown");
  setWeather([]);
});

test("automations run in the hours when electricity is cheap", (context) => {
  const HOUR = 3_600_000;
  // Clocks at home are an hour ahead, so it's midnight there.
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 23 * HOUR });
  const values = run("water", () => ({
    atNight: computed(() => electricity.isAmongCheapest("3 h", { from: "22:00", until: "06:00" })),
    allDay: computed(() => electricity.isAmongCheapest("2 h")),
    washing: computed(() => electricity.isAmongCheapest("2 h", { from: "08:00", until: "16:00", inOneGo: true })),
    atNightAhead: computed(() => electricity.isAmongCheapest("3 h", { from: "22:00", until: "06:00" })).ahead("24 h"),
  }));
  const hoursWith = (value: () => boolean, hours = 24) => {
    const found: number[] = [];
    for (let hour = 0; hour < hours; hour++) {
      if (value()) found.push(hour);
      context.mock.timers.tick(HOUR);
    }
    return found;
  };
  const prices = (from: number, all: readonly number[]) =>
    all.map((price, index) => ({ from: (from + index) * HOUR, until: (from + index + 1) * HOUR, price }));

  // Nobody knows what it costs, and the water gets warm anyway.
  assert.throws(() => electricity.price(), /Price of electricity” is still unknown/);
  assert.deepEqual([electricity.isCheap.ifUnknown(false), electricity.isExpensive.ifUnknown(false)], [false, false]);
  assert.deepEqual(hoursWith(values.allDay), [0, 1]);

  const day = [2, 2, 1, 0.5, 2, 2, 2, 3, 4, 4, 3, 1, 1.5, 0.9, 2, 3, 4, 5, 4, 3, 2, 2, 1, 1];
  setElectricity({ currency: "NOK", prices: [...prices(47, day), ...prices(71, [1.5, 0.2, 0.3, 1.5, 1.5, 1.5, 1, 1])] });
  assert.equal(`${electricity.price()}`, "2 NOK/kWh");
  const levels: [number[], number[]] = [[], []];
  const seen: [number[], number[], number[]] = [[], [], []];
  for (let hour = 0; hour < 24; hour++) {
    [electricity.isCheap, electricity.isExpensive].forEach((value, index) => void (value() && levels[index]!.push(hour)));
    [values.atNight, values.allDay, values.washing].forEach((value, index) => void (value() && seen[index]!.push(hour)));
    if (hour === 12) assert.deepEqual(values.atNightAhead().map(({ at }) => at / HOUR - 47), [22, 23, 25, 27]);
    context.mock.timers.tick(HOUR);
  }
  assert.deepEqual(levels, [[2, 3, 11, 13, 22, 23], [7, 8, 9, 10, 15, 16, 17, 18, 19]]);
  assert.deepEqual(seen, [[0, 2, 3, 22], [3, 13], [12, 13]]);
  setElectricity({ prices: [] });
});

test("a TV is turned on and off, opens apps and hears its remote control", () => {
  const CAN = ["on", "off", "play", "pause", "mode", "press", "hold", "level", "mute", "app"];
  const tv = (state: string, more = {}, details = {}) => ({
    id: "tv", name: "Living room TV", as: "tv",
    rows: [row("tv", "Living room TV", "media", { what: "tv", state, is_on: state !== "off", level: 20, can: CAN, details: { is_muted: false, ...details }, ...more })],
  });
  hear([tv("playing", {}, { app: "Netflix" })]);
  const device = deviceAs("tv") as Television;
  assert.ok(device instanceof Television && device instanceof Speaker && device instanceof MediaPlayer && device instanceof MultiMode);
  assert.ok(!(device instanceof Switch), "what turns off all switches leaves it alone");
  assert.deepEqual([device.isOn(), device.isPlaying(), device.app(), device.volume().value, device.isMuted()], [true, true, "Netflix", 20, false]);
  assert.match(describeDevices([tv("on")]), /const tv: MultiMode & Television;/);
  device.press("channel_up");
  device.app.set("YouTube");
  device.isMuted.set(true);
  device.pause();
  device.turnOff();
  assert.deepEqual(ordered.map(({ command }) => command), [
    { do: "press", to: "channel_up" }, { do: "app", to: "YouTube" }, { do: "mute", to: true }, { do: "pause" }, { do: "off" },
  ]);
  hear([tv("off")]);
  assert.deepEqual([device.isOn(), device.isPlaying(), deviceAs("tv") === device], [false, false, true]);
});

test("a virtual TV is used like a real one", () => {
  const pressed: string[] = [];
  class Projector extends Television {
    readonly isOn = observable(false);
    readonly isPlaying = observable(false);
    readonly isMuted = observable(false);
    readonly volume = observable(percent(10));
    readonly app = observable("Films");
    play() {}
    pause() {}
    press(button: string) {
      pressed.push(button);
    }
  }
  const { projector } = run("cinema", () => ({ projector: new Projector("Projector") }));
  const shown = () => published.get("cinema/projector")!;
  assert.deepEqual([shown().kind, shown().what, shown().state, shown().is_on], ["media", "tv", "off", false]);
  act("cinema/projector", { do: "press", to: "up" });
  act("cinema/projector", { do: "on" });
  act("cinema/projector", { do: "app", to: "Photos" });
  assert.deepEqual([pressed, shown().state, shown().details.app, projector.app()], [["up"], "on", "Photos", "Photos"]);
});

test("new prices change what is still to come, and not how long something runs", (context) => {
  const HOUR = 3_600_000;
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 23 * HOUR });
  const { boiler } = run("boiler", () => ({ boiler: computed(() => electricity.isAmongCheapest("4 h")) }));
  const prices = (all: readonly number[]) =>
    all.map((price, index) => ({ from: (23 + index) * HOUR, until: (24 + index) * HOUR, price }));
  setElectricity({ prices: prices([1, 3, 3, 1, ...Array(20).fill(2)]) });
  const on: number[] = [];
  for (let hour = 0; hour < 24; hour++) {
    // All hours that are over would have been the cheapest ones.
    if (hour === 6) setElectricity({ prices: prices([1, 1, 1, 1, 1, 1, ...Array(16).fill(3), 2, 2]) });
    if (boiler()) on.push(hour);
    context.mock.timers.tick(HOUR);
  }
  assert.deepEqual(on, [0, 3, 4, 5]);
  setElectricity({ prices: [] });
});

test("a room saves while electricity is expensive, and stores warmth before that", (context) => {
  const HOUR = 3_600_000;
  context.mock.timers.enable({ apis: ["Date", "setTimeout"], now: 23 * HOUR });
  const plug = (id: string) => ({ id, name: id, as: id, rows: [row(`${id}/1`, id, "switch", { what: "outlet", is_on: false, can: ["on", "off"] })] });
  hear([plug("heater"), plug("fan"), { id: "sensor", name: "Sensor", as: "sensor", rows: [row("sensor/1", "Sensor", "sensor", { what: "temperature", value: 20, unit: "°C" })] }]);
  const sensors = [deviceAs("sensor") as TemperatureSensor];
  const [heatWith, coolWith] = [[deviceAs("heater") as Switch], [deviceAs("fan") as Switch]];
  const { living, usual } = run("living", () => {
    const living = new RoomThermostat("Living room", { sensors, heatWith, coolWith, saveWhenExpensive: degrees(1) });
    keep(living.targetTemperature, () => (time.isBetween("06:00", "22:00") ? celsius(21) : celsius(18)));
    return { living, usual: new RoomThermostat("Hall", { sensors, heatWith, target: celsius(19) }) };
  });
  const targets = (hours: number) => {
    const found: number[] = [];
    for (let hour = 0; hour < hours; hour++) {
      found.push(living.becauseOfPrice().valueOf());
      context.mock.timers.tick(HOUR);
    }
    return found;
  };
  // Nobody knows the prices.
  assert.deepEqual(targets(24), Array(24).fill(0));

  const day = [2, 2, 2, 2, 2, 2, 2, 2, 4, 4, 2, 2, 2, 2, 2, 2, 2, 5, 5, 5, 2, 2, 2, 2];
  const prices = (from: number) => day.map((price, index) => ({ from: (from + index) * HOUR, until: (from + index + 1) * HOUR, price }));
  setElectricity({ currency: "NOK", prices: [...prices(47), ...prices(71), ...prices(95)] });
  const saves = [0, 0, 0, 0, 0, 0, 1, 1, -1, -1, 0, 0, 0, 0, 0, 1, 1, -1, -1, -1, 0, 0, 0, 0];
  assert.deepEqual(targets(24), saves);
  living.mode.set("cool");
  assert.deepEqual(targets(9), saves.slice(0, 9).map((saved) => (saved ? -saved : 0)));
  living.mode.set("heat");
  assert.deepEqual([living.becauseOfPrice().valueOf(), living.activeTarget().celsius, usual.activeTarget().celsius], [-1, 20, 19]);
  const shown = (name: string) => published.get(`living/${name}`)!;
  assert.deepEqual([shown("living").target, shown("living").details.by_price, shown("usual").details.by_price], [21, -1, undefined]);

  // Somebody is cold now. They get what they set, until the price is another one.
  living.targetTemperature.set(celsius(23));
  assert.deepEqual([living.activeTarget().celsius, living.becauseOfPrice().valueOf()], [23, 0]);
  context.mock.timers.tick(6 * HOUR);
  assert.deepEqual(targets(4), [1, 1, -1, -1]);
  setElectricity({ prices: [] });
});
