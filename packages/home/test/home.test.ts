import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import {
  celsius, computed, devices, fahrenheit, keep, Mode, observable, percent, unknown, whenever, Light, Plug, PowerMeter, Thermostat,
  Button, ColorLight, DimmableLight, Heater, MultiMode, RoomThermostat, Switch, watts, Temperature, type TemperatureSensor,
  type BatteryPowered, type Borrowed, type ContactSensor, Device, expect, tell, test as aTest,
} from "../src/index.ts";
import {
  act, answer, arrange, borrow, borrowed, claims, describeDevices, deviceAs, floorAs, gone, happened, hear, lend, lent, lentNow, logged, namesFor, ordered, overview, published, roomAs, row, run, saved, stopFile,
  stepped, steps, tested, testsOf, told, tryTest, unheard, values,
} from "./pretend.ts";
import type { Row } from "../src/host.ts";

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
  assert.deepEqual([shown().kind, shown().target, shown().value, shown().can], ["climate", 21, undefined, ["target"]]);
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
  assert.deepEqual([shown().kind, shown().mode, shown().details.modes, shown().can], ["climate", "heat", ["heat", "off"], ["target", "mode"]]);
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
  arrange(layout("Oscar's room", { "sensor/1": "r1", "bedroom/temperature": "r2" }));
  assert.equal(shown().name, "Oscar's room", "it has the name of its room");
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
