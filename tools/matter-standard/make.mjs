// Writes down what the numbers of Matter mean, for crates/hub-matter-standard: the names, types and units of every
// cluster, and which types of devices there are. All of it comes from the model of the standard that matter.js has
// (Apache-2.0). Only names and numbers are taken over and none of the texts of the standard.
//
// The standard says many units only in its texts, so those are in `UNITS` below.

import { writeFileSync } from "node:fs";
import { Matter } from "@matter/model";

/** What a type of the standard means: a unit, and how many of what the device sends make one of it. Two units come in
 * another way: light as a logarithm, and the color of light as a mired, which is a million divided by it. */
const TYPES = {
    temperature: ["celsius", 100],
    percent: ["percent", 1],
    percent100ths: ["percent", 100],
    "power-mW": ["watt", 1000],
    "power-mVA": ["volt_ampere", 1000],
    "power-mVAR": ["volt_ampere_reactive", 1000],
    "voltage-mV": ["volt", 1000],
    "amperage-mA": ["ampere", 1000],
    "energy-mWh": ["kilowatt_hour", 1e6],
    "energy-mVAh": ["kilovolt_ampere_hour", 1e6],
    "energy-mVARh": ["kilovolt_ampere_reactive_hour", 1e6],
    "elapsed-s": ["second", 1],
    "systime-ms": ["second", 1e3],
    "systime-us": ["second", 1e6],
};

/** Points in time, and what they count from. */
const TIMES = { "epoch-s": "seconds_since_2000", "epoch-us": "microseconds_since_2000", "posix-ms": "milliseconds_since_1970" };

/** Numbers that stand for something else in the standard. */
const IDS = { "cluster-id": "cluster", "devtype-id": "device_type", "endpoint-no": "part", "node-id": "device" };

/** Units that only the texts say. The first line that fits the cluster, and the attribute or field, counts. */
const UNITS = [
    [/^LevelControl$/, /^(CurrentLevel|MinLevel|MaxLevel|OnLevel|StartUpCurrentLevel|Level)$/, ["percent", 2.54]],
    [/^LevelControl$/, /Frequency$/, ["hertz", 1]],
    [/^(LevelControl|ColorControl|OnOff)$/, /^(RemainingTime|OnOffTransitionTime|OnTransitionTime|OffTransitionTime|TransitionTime|OnTime|OffWaitTime)$/, ["second", 10]],
    [/^ColorControl$/, /Mireds$/, ["kelvin", "mired"]],
    [/^ColorControl$/, /^(CurrentHue|Hue)$/, ["degree", 254 / 360]],
    [/^ColorControl$/, /^(EnhancedCurrentHue|EnhancedHue|ColorLoopStartEnhancedHue|ColorLoopStoredEnhancedHue)$/, ["degree", 65535 / 360]],
    [/^ColorControl$/, /(Saturation|Intensity)$/, ["percent", 2.54]],
    [/^ColorControl$/, /^(CurrentX|CurrentY|Primary\dX|Primary\dY|WhitePointX|WhitePointY|ColorPoint[RGB][xy]|ColorX|ColorY)$/, ["share", 65536]],
    [/^ColorControl$/, /^(ColorLoopTime|Time)$/, ["second", 1]],
    [/^TemperatureMeasurement$/, /^Tolerance$/, ["celsius_apart", 100]],
    [/^RelativeHumidityMeasurement$/, /./, ["percent", 100]],
    [/^IlluminanceMeasurement$/, /MeasuredValue$/, ["lux", "logarithm"]],
    [/^PressureMeasurement$/, /^(MeasuredValue|MinMeasuredValue|MaxMeasuredValue|Tolerance)$/, ["kilopascal", 10]],
    [/^FlowMeasurement$/, /./, ["cubic_meter_per_hour", 10]],
    [/^PumpConfigurationAndControl$/, /Pressure$/, ["kilopascal", 10]],
    [/^PumpConfigurationAndControl$/, /Speed$/, ["rotation_per_minute", 1]],
    [/^PumpConfigurationAndControl$/, /Flow$/, ["cubic_meter_per_hour", 10]],
    [/^PumpConfigurationAndControl$/, /Temp$/, ["celsius", 100]],
    [/^PumpConfigurationAndControl$/, /^Capacity$/, ["percent", 100]],
    [/^PumpConfigurationAndControl$/, /^LifetimeRunningHours$/, ["second", 1 / 3600]],
    [/^PumpConfigurationAndControl$/, /^Power$/, ["watt", 1]],
    [/^PumpConfigurationAndControl$/, /^LifetimeEnergyConsumed$/, ["kilowatt_hour", 1]],
    [/^ElectricalPowerMeasurement$/, /^Frequency$/, ["hertz", 1000]],
    [/^ElectricalPowerMeasurement$/, /^PowerFactor$/, ["percent", 100]],
    [/^PowerSource$/, /Voltage$/, ["volt", 1000]],
    [/^PowerSource$/, /Current$/, ["ampere", 1000]],
    [/^PowerSource$/, /Frequency$/, ["hertz", 1]],
    [/^PowerSource$/, /^BatPercentRemaining$/, ["percent", 2]],
    [/^PowerSource$/, /^(BatTimeRemaining|BatTimeToFullCharge)$/, ["second", 1]],
    [/^PowerSource$/, /^BatCapacity$/, ["milliampere_hour", 1]],
    [/^GeneralDiagnostics$/, /^UpTime$/, ["second", 1]],
    [/^GeneralDiagnostics$/, /^TotalOperationalHours$/, ["second", 1 / 3600]],
    [/^(EthernetNetworkDiagnostics)$/, /^TimeSinceReset$/, ["second", 1]],
    [/^SoftwareDiagnostics$/, /Heap/, ["byte", 1]],
    [/^WiFiNetworkDiagnostics$/, /^Rssi$/, ["decibel_milliwatt", 1]],
    [/^ThreadNetworkDiagnostics$/, /(Rssi)$/, ["decibel_milliwatt", 1]],
    [/^WiFiNetworkDiagnostics$/, /^CurrentMaxRate$/, ["bit_per_second", 1]],
    [/^NetworkCommissioning$/, /MaxTimeSeconds$/, ["second", 1]],
    [/^IcdManagement$/, /^(IdleModeDuration|MaximumCheckInBackoff)$/, ["second", 1]],
    [/^IcdManagement$/, /^(ActiveModeDuration|ActiveModeThreshold)$/, ["second", 1000]],
    [/^Identify$/, /^IdentifyTime$/, ["second", 1]],
    [/^(OccupancySensing|AmbientContextSensing)$/, /(Delay|HoldTime|HoldTimeMin|HoldTimeMax|HoldTimeDefault)$/, ["second", 1]],
    [/^DoorLock$/, /^(OpenPeriod|ExpiringUserTimeout)$/, ["second", 1 / 60]],
    [/^DoorLock$/, /^(AutoRelockTime|UserCodeTemporaryDisableTime|Timeout)$/, ["second", 1]],
    [/^Thermostat$/, /^(TemperatureSetpointHoldDuration|ExpirationInMinutes)$/, ["second", 1 / 60]],
    [/^Thermostat$/, /^Amount$/, ["celsius_apart", 10]],
    [/^WaterHeaterManagement$/, /^TankVolume$/, ["liter", 1]],
    [/^MicrowaveOvenControl$/, /^WattRating$/, ["watt", 1]],
    [/^MediaPlayback$/, /^(Duration|SeekRangeEnd|SeekRangeStart|DeltaPositionMilliseconds)$/, ["second", 1000]],
    [/^EnergyEvse$/, /^ApproximateEvEfficiency$/, ["kilometer_per_kilowatt_hour", 1000]],
    [/^CameraAvStreamManagement$/, /^MaxNetworkBandwidth$/, ["bit_per_second", 1]],
];

const NUMBERS = new Set(["integer", "float"]);
/** The types that have parts of their own, by their name. Two clusters can use the same name for different ones. */
const types = {};
const usedUnits = new Set();

/** The nearest type with parts of its own that something is based on, or itself if it has them. */
function withParts(model) {
    for (let at = model; at; at = at.base) {
        if ([...at.children].some(child => child.tag === "field")) return at;
    }
}

function partsOf(kind, cluster, model) {
    const members = [...model.members].filter(member => member.tag === "field");
    if (kind === "enum") {
        // Those without a number are ranges that every maker can use.
        return { choices: Object.fromEntries(members.filter(one => one.id !== undefined).map(one => [one.id, one.name])) };
    }
    if (kind === "bitmap") {
        return { flags: members.map(one => {
            const { value, min, max } = one.constraint;
            const flag = { bit: value ?? min, name: one.title ?? one.name };
            return max === undefined ? flag : { ...flag, to: max };
        }) };
    }
    return { fields: members.map(one => field(one, cluster)) };
}

function field(model, cluster) {
    const made = { id: model.id, name: model.name, type: typeOf(model, cluster) };
    // The standard only says in a text that this number is one of the tags of the cluster.
    const tags = [...(cluster?.children ?? [])].find(one => one.name === "ModeTag");
    if (tags && model.parent?.name === "ModeTagStruct" && model.name === "Value") made.type = typeOf(tags, cluster);
    if (NUMBERS.has(model.effectiveMetatype) && baseNames(model).some(name => /^int\d/.test(name))) made.is_signed = true;
    if (model.effectiveQuality.nullable) made.can_be_null = true;
    if (!["M", undefined, ""].includes(model.effectiveConformance?.toString())) made.is_optional = true;
    const limits = model.effectiveConstraint?.toString();
    if (limits && !["all", "any", "desc"].includes(limits)) made.limits = limits;
    return made;
}

function typeOf(model, cluster) {
    const kind = model.effectiveMetatype;
    if (kind === "array") {
        const entry = model.listEntry;
        return { list: entry ? typeOf(entry, cluster) : "anything" };
    }
    if (["enum", "bitmap", "object"].includes(kind)) {
        const found = withParts(model);
        if (!found) return kind === "object" ? "anything" : "whole";
        // A cluster that is based on another one can add to its types, such as more modes.
        const own = [...(cluster?.children ?? [])].find(one => one.tag === "datatype" && one.name === found.name);
        const parts = found.tag === "datatype" && own ? own : found;
        const at = parts.parent === Matter ? undefined : cluster ?? parts.parent;
        // One that an attribute has only for itself is named after it.
        const name = at && at !== parts ? `${at.name}.${parts.name}` : parts.name;
        if (!(name in types)) {
            types[name] = {};
            types[name] = partsOf(kind, cluster, parts);
        }
        return { one_of: name };
    }
    if (NUMBERS.has(kind)) {
        const unit = UNITS.find(([where, what]) => where.test(cluster?.name ?? "") && what.test(model.name));
        if (unit && !baseNames(model).some(name => name in TYPES)) {
            usedUnits.add(unit);
            return { measured: unit[2] };
        }
        for (const name of baseNames(model)) {
            if (name in TYPES) return { measured: TYPES[name] };
            if (name in TIMES) return { time: TIMES[name] };
            if (name in IDS) return { number_of: IDS[name] };
        }
        return kind === "float" ? "number" : "whole";
    }
    if (kind === "date") return { time: TIMES[baseNames(model).find(name => name in TIMES)] };
    if (kind === "duration") return { measured: ["second", 1] };
    return { boolean: "yes_or_no", string: "text", bytes: "bytes" }[kind] ?? "anything";
}

function baseNames(model) {
    const names = [];
    for (let at = model; at; at = at.base) names.push(at.type, at.tag === "datatype" ? at.name : undefined);
    return names.filter(Boolean);
}

const GLOBAL = new Set([0xfff8, 0xfff9, 0xfffa, 0xfffb, 0xfffc, 0xfffd]);
const byId = (one, other) => one.id - other.id;

function cluster(model) {
    const attributes = [...model.attributes].filter(one => one.id !== undefined && !GLOBAL.has(one.id)).sort(byId);
    const commands = [...model.commands].filter(one => one.id !== undefined);
    const features = [...model.attributes].find(one => one.name === "FeatureMap");
    const fields = one => [...one.members].filter(member => member.tag === "field").map(member => field(member, model));
    const made = { id: model.id, name: model.name };
    if (model.classification !== "application") made.is_utility = true;
    if (features) made.features = partsOf("bitmap", model, features).flags;
    made.attributes = attributes.map(one => {
        const { is_optional, ...made } = field(one, model);
        if (one.effectiveAccess.writable) made.can_be_changed = true;
        if (one.effectiveQuality.fixed) made.is_fixed = true;
        if (one.effectiveQuality.changesOmitted) made.is_silent = true;
        return made;
    });
    made.commands = commands.filter(one => one.direction !== "response").sort(byId).map(one => {
        const made = { id: one.id, name: one.name, fields: fields(one) };
        if (one.effectiveAccess.timed) made.is_timed = true;
        const answer = commands.find(other => other.direction === "response" && other.name === one.response);
        if (answer) made.answer = fields(answer);
        return made;
    });
    made.events = [...model.events].filter(one => one.id !== undefined).sort(byId)
        .map(one => ({ id: one.id, name: one.name, fields: fields(one) }));
    return made;
}

const clusters = [...Matter.clusters].filter(one => one.id !== undefined).sort(byId).map(cluster);
const device_types = [...Matter.children].filter(one => one.tag === "deviceType" && one.id !== undefined).sort(byId)
    .map(one => {
        const needs = [...one.children].filter(need => need.tag === "requirement" && need.element === "serverCluster");
        const known = needs.map(need => clusters.find(cluster => cluster.name === need.name)).filter(Boolean);
        const made = { id: one.id, name: one.name, clusters: known.map(cluster => cluster.id).sort((a, b) => a - b) };
        if (one.classification !== "simple") made.is_utility = true;
        return made;
    });
const tags = [...Matter.children].filter(one => one.tag === "semanticNamespace" && one.id !== undefined).sort(byId)
    .map(one => ({
        id: one.id,
        name: one.name,
        tags: Object.fromEntries([...one.children].filter(tag => tag.id !== undefined).map(tag => [tag.id, tag.title ?? tag.name])),
    }));

for (const unit of UNITS) {
    if (!usedUnits.has(unit)) console.warn(`This unit fits nothing any more: ${unit[0]} ${unit[1]}`);
}

/** One line for each thing, so that a new version of the standard shows what it has changed. */
function lines(value, depth = 0) {
    const text = JSON.stringify(value);
    if (text.length < 160 || typeof value !== "object" || value === null) return text;
    const [open, close] = Array.isArray(value) ? "[]" : "{}";
    const inside = Array.isArray(value)
        ? value.map(one => lines(one, depth + 1))
        : Object.entries(value).filter(([, one]) => one !== undefined).map(([name, one]) => `${JSON.stringify(name)}:${lines(one, depth + 1)}`);
    return `${open}\n${inside.join(",\n")}\n${close}`;
}

const sorted = Object.fromEntries(Object.entries(types).sort(([one], [other]) => (one < other ? -1 : 1)));
writeFileSync(process.argv[2], `${lines({ clusters, types: sorted, device_types, tags })}\n`);
console.log(`${clusters.length} clusters, ${device_types.length} types of devices, ${Object.keys(types).length} types`);
