# Observable

Values that know what depends on them, and code that runs when something happens. Written in TypeScript, for any program: a website, an app, a server or a smart home.

```ts
const amount = observable(1);
const price = observable(25);
const total = computed(() => amount() * price());

whenever(total.changed, (now) => console.log(`Total: ${now} kr`));

amount.set(3);   // Total: 75 kr
```

You never say what depends on what. `total` reads `amount` and `price`, so it is worked out again when one of them changes.

## All of it at a glance

| Values | |
|---|---|
| `observable(1)` | A value that your code sets |
| `computed(() => …)` | A value that is worked out from others |
| `loaded(async () => …)` | A value that takes time to get, such as an answer from the internet |
| `observableMap()`, `observableSet()` | A `Map` and a `Set` whose entries can be depended on one by one |
| `clock("1 min")` | The time |

| When something happens | |
|---|---|
| `whenever(what, () => …)` | Runs each time |
| `once(what, () => …)` | Runs a single time |
| `await untilAsync(what)` | Waits for it in the middle of a function |
| `await delayAsync("5 min")` | Waits this long |

*What* is an event, or a condition that becomes true:

| Events and conditions | |
|---|---|
| `event()` | An event that your code fires |
| `value.changed` | The value has changed |
| `condition.becameTrue`, `condition.becameFalse` | The condition has changed |
| `every("10 min")` | Again and again |
| `anyOf(one, other)` | Any of these events |
| `isOpen`, `() => amount() > 5` | Conditions |

Everything with the suffix `Async` returns a promise, so write `await` in front of it. Nothing else does.

## Values

```ts
const isOpen = observable(false);

isOpen();             // false
isOpen.set(true);
isOpen.toggle();
amount.update((before) => before + 1);
```

Read a value by calling it. TypeScript finds a forgotten `()` in most places. It can't find it after `!`, as in `!isOpen`, because that is right for any function.

A `computed` only works something out. It can't set a value or start anything, and says so if you try. It is worked out when somebody needs it and not again before something has changed.

Two objects or lists with the same content count as the same value, so setting one instead of the other changes nothing. That is why a value can't be changed in place:

```ts
const list = observable(["milk"]);

list.set([...list(), "bread"]);   // Right
list().push("bread");             // Error: the list is read-only
```

Objects of your own classes are the same if their method `equals(other)` says so. Without one, each object is different.

### Unknown

Some values aren't there yet, such as the temperature before the sensor has reported. Everything that depends on one is then unknown, too, so you don't have to check for it anywhere.

```ts
const temperature = observable<number>();
const isWarm = computed(() => temperature() > 25);

whenever(isWarm, () => fan.start());   // Waits until there is a temperature

temperature.ifUnknown(20);        // 20, until there is one
temperature.isKnown();     // false
temperature.set(unknown);  // The sensor is offline
```

Reading an unknown value anywhere else is an error.

### Changing several values as one step

```ts
batch(() => {
  amount.set(3);
  price.set(20);
});
```

Whatever depends on both sees only the end. The functions that you give to `whenever` and `once` work like this automatically, up to their first `await`.

## When something happens

```ts
const doorbell = event();
doorbell.fire();

whenever(doorbell, () => light.turnOn());
whenever(() => temperature() > 25, () => fan.start());
once(user.isKnown, () => showWelcome());
```

If a condition is true already, `whenever`, `once` and `untilAsync` don't wait. To react only to the change, use the event: `whenever(isWarm.becameTrue, …)`.

An event can come with a value, and `changed` also knows the value before:

```ts
const keyPressed = event<string>();

whenever(keyPressed, (key) => console.log(key));
whenever(keyPressed.where((key) => key === "Enter"), () => send());
whenever(temperature.changed, (now, { before }) => console.log(before, now));
```

### Waiting

```ts
whenever(button.pressed, async () => {
  valve.open();
  try {
    const isWet = await untilAsync(soil.isWet, { maxWait: "30 min" });
    if (!isWet) tell("The soil is still dry");
  } finally {
    valve.close();
  }
});
```

`untilAsync` returns `true`, or what the event came with. It returns `false` after `maxWait`, or if `stopWhen` happens first.

If the button is pressed again during the wait, nothing happens. `ifRunning` changes that:

| | |
|---|---|
| `"skip"` | Ignore it |
| `"restart"` | Cancel the run and start again |
| `"queue"` | Run it again afterwards |
| `"parallel"` | Run it at the same time |

### How long and how often

```ts
whenever(isOpen.hasBeenTrueFor("5 min"), () => tell("The door is still open"));
whenever(searchText.debounced("300 ms").changed, () => search());
whenever(every("10 min"), () => checkMail());
whenever(doorbell, () => tell("Someone is at the door"), { atMostEvery: "1 min" });

const shownProgress = progress.atMostEvery("1 s");
```

| | |
|---|---|
| `isOpen.hasBeenTrueFor("5 min")` | True after it has been true for five minutes without a break |
| `hasMotion.hasBeenFalseFor("5 min")` | True after it has been false for five minutes without a break |
| `searchText.debounced("300 ms")` | Changes after there was no change for 300 ms |
| `progress.atMostEvery("1 s")` | Changes at most once a second, and never misses the last value |

Write times like `"300 ms"`, `"30 s"`, `"5 min"`, `"2 h"` or `"1 day"`.

## Cancelling

`whenever` and `once` return something that you can cancel. That also ends what they are doing: `untilAsync` and `delayAsync` throw, `finally` runs, and nothing after it does. A cancelled function isn't reported as an error.

```ts
const watering = whenever(button.pressed, waterAsync);

watering.cancel();
```

`AbortSignal`, which JavaScript has for this, cancels any number of things at once:

```ts
const evening = new AbortController();

whenever(hall.motion, () => light.turnOn(), { signal: evening.signal });
await untilAsync(washer.isDone, { signal: evening.signal });

evening.abort();
```

`scope` does it without passing anything around. It cancels everything that was started in it, even later:

```ts
const page = scope(() => {
  whenever(searchText.changed, () => search());
  once(user.isKnown, () => showWelcome());
});

page.cancel();
```

`page.run(() => …)` adds more to the scope later.

Your function gets a `signal` of its own, for everything else that takes one:

```ts
whenever(searchText.changed, async (text, { signal }) => {
  const answer = await fetch(`/search?for=${text}`, { signal });
  results.set(await answer.json());
}, { ifRunning: "restart" });
```

### Nothing stays subscribed

**A computed** has nothing to dispose of. It subscribes to what it reads only while something is waiting for it, and unsubscribes when the last one is cancelled. You can still read it afterwards, and it is right.

**What a function starts** ends when the function runs again, and when the `whenever` around it is cancelled. So here one ring sends one message, however many evenings there have been:

```ts
whenever(evening.begins, () => {
  whenever(doorbell, () => tell("Someone is at the door"), { stopWhen: evening.ends });
});
```

If each run is about something else and should go on next to the others, use `ifRunning: "parallel"`:

```ts
whenever(fileAdded, (file) => {
  whenever(file.changed, () => save(file));
}, { ifRunning: "parallel" });
```

## Loading something

```ts
const city = observable("Oslo");

const weather = loaded(async ({ signal }) => {
  const answer = await fetch(`/weather/${city()}`, { signal });
  return await answer.json() as { degrees: number };
});

const isCold = computed(() => weather().degrees < 5);
```

`weather` is unknown until the answer is there. It loads again when something changes that the function reads before its first `await`, here `city`. It keeps the old value until the new one is there. There is also `weather.isLoading()`, `weather.reload()` and `weather.cancel()`.

## Maps and sets

```ts
const prices = observableMap([["milk", 20], ["bread", 35]]);
const milk = computed(() => prices.get("milk"));

prices.set("bread", 40);   // Doesn't touch milk
whenever(prices.changed, (name) => console.log(`${name} has a new price`));
```

They work like the `Map` and `Set` of JavaScript. Reading one entry depends on this entry alone.

## Errors

- **An error in one function doesn't affect the others.** Errors in `whenever` and `once` go to the console, or to the functions that you give to `onError`.
- **A computed that fails** throws its error wherever it is read. It works again as soon as a value that it has read changes.
- **A computed that depends on itself** is an error that names the whole circle: `This depends on itself: “a” → “b” → “a”`. If the circle is longer than 50, it names only one of them.
- **Reactions that keep causing each other** are stopped after 1,000 runs in a row, with an error that names them. The next change starts them again. This doesn't notice a circle with an `await` in it, which goes on without blocking anything. `atMostEvery` slows it down.
- **Runs that never end** can't pile up. With `"queue"` and `"parallel"`, nothing more starts while 1,000 runs haven't ended, and an error says so.
- **A forgotten `await`** in front of `untilAsync` or `delayAsync` is reported when the function ends.

## Showing it in an app

Give a `label` to what people should see:

```ts
const isDark = computed(() => !isSunUp(), { label: "It's dark" });
```

`explain(isDark)` says what the value is, since when, and what it comes from, down to the values that your code has set. It also works for events and for what `whenever` and `once` return. For these it says what they are waiting for in the middle of the function, and until when.

`onActivity` tells you each time that one of them starts, finishes, fails, is skipped or is cancelled.

## Where it runs

In browsers, Node.js, Deno, Bun and QuickJS. It needs `setTimeout`, `queueMicrotask` and `AbortController`, which QuickJS leaves to the program around it. It uses [alien-signals](https://github.com/stackblitz/alien-signals) to find out what is outdated.

A program that adds values and events of its own finds what it needs in `observable/inside`. `rememberConditions` is for one that ends and starts again while the world goes on: a condition that was true at the end hasn't become true just because of that.

Times are measured with the clock of the computer. If someone sets it to another time, what is being waited for right then can come too early or too late.

Browsers can't tell yet which function the code after an `await` belongs to. So cancelling reaches a wait there only if every `await` before it was for `untilAsync` or `delayAsync` themselves. After any other `await`, pass the `signal` on.

## Working on it

```
npm install
npm run check
npm test
```
