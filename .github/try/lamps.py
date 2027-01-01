"""Uses lamps that aren't smart themselves on Windows, like someone would, and puts pictures into the log."""

import base64, io, os, subprocess, sys, time, traceback

import pyautogui
import uiautomation as auto

pyautogui.FAILSAFE = False
pyautogui.PAUSE = 0.15
auto.SetGlobalSearchTimeout(1)

HERE = os.path.abspath("programs")
TRY = os.path.join(os.environ["RUNNER_TEMP"], "try")
os.makedirs(TRY, exist_ok=True)


def start(name, *arguments, **more):
    log = open(os.path.join(TRY, name + ".log"), "wb")
    program = [os.path.join(HERE, name + ".exe"), *arguments]
    return subprocess.Popen(program, cwd=TRY, stdout=log, stderr=log, env={**os.environ, **more})


def log_of(name):
    with open(os.path.join(TRY, name + ".log"), encoding="utf-8", errors="replace") as log:
        return log.read()


def picture(name, box=None):
    time.sleep(1.2)
    shot = pyautogui.screenshot(region=box)
    out = io.BytesIO()
    shot.convert("RGB").save(out, "JPEG", quality=72)
    print(f"PICTURE {name} {base64.b64encode(out.getvalue()).decode()}", flush=True)


def windows():
    return [one for one in auto.GetRootControl().GetChildren() if one.ProcessId == app.pid]


def everything(control, depth=0):
    yield control, depth
    if depth < 60:
        for child in control.GetChildren():
            yield from everything(child, depth + 1)


def say_all():
    for window in windows():
        print(f"WINDOW {window.Name!r} {window.BoundingRectangle}")
        for control, depth in everything(window):
            if control.Name:
                print("  " * depth, control.ControlTypeName, repr(control.Name), control.BoundingRectangle)


def found(name, window=None, last=False):
    hits = []
    for one in windows():
        if window and window not in one.Name:
            continue
        hits += [control for control, _ in everything(one) if control.Name == name and control.BoundingRectangle.width()]
    return (hits[-1] if last else hits[0]) if hits else None


def where(name, window=None, wait=12, last=False):
    until = time.time() + wait
    while time.time() < until:
        control = found(name, window, last)
        if control:
            box = control.BoundingRectangle
            return box.xcenter(), box.ycenter()
        time.sleep(0.4)
    say_all()
    raise RuntimeError(f"There is no {name!r} in {window!r}")


def click(name, window=None, button="left", last=False):
    x, y = where(name, window, last=last)
    print(f"{button} click on {name!r} at {x}, {y}")
    pyautogui.moveTo(x, y, duration=0.2)
    pyautogui.click(button=button)
    time.sleep(0.8)


HOME = os.path.join(TRY, "home")
CODE = "MT:Y.K9042C00KA0648G00"
home = start("homehub-test-home", "--data", HOME, "--pretend-weather", "--no-photo-search", HOMEHUB_HAS_SMART_HOME="1")
house = None
began = time.time()
while "The test home is ready" not in log_of("homehub-test-home"):
    if home.poll() is not None or time.time() - began > 1500:
        print(log_of("homehub-test-home")[-6000:])
        sys.exit("The test home did not start")
    if not house and os.path.exists(os.path.join(HOME, "this-is-a-test-home")):
        time.sleep(3)
        house = start("hub-pretend-house", HOME)
    time.sleep(1)
print(f"The test home took {time.time() - began:.0f} s")
time.sleep(20)

theme = "dark" if "dark" in sys.argv else "light"
more = {"HOMEHUB_SIGN_IN": "bob:123", "HOMEHUB_APP_DATA": os.path.join(TRY, "app"), "HUB_THEME": theme}
app = start("homehub", **more)
time.sleep(25)
IN = "Smart home"
failed = []


def step(does):
    print(f"STEP {does.__name__}", flush=True)
    try:
        does()
    except Exception:
        failed.append(does.__name__)
        traceback.print_exc()
        picture("failed-" + does.__name__)
        pyautogui.press("escape")
        time.sleep(1)


@step
def its_room():
    click("Smart home")
    time.sleep(3)
    click("Living room", IN)
    time.sleep(2)
    picture("1-room")
    say_all()


@step
def takes_the_lamp_away_and_back():
    click("Christmas tree", IN, button="right")
    picture("2-menu")
    click("Remove lamp")
    picture("3-removed")
    pyautogui.hotkey("ctrl", "z")
    time.sleep(2)
    picture("4-undone")


@step
def controls():
    click("Floor lamp", IN, button="right")
    click("All controls")
    picture("5-controls")
    click("Edit")
    picture("6-edit")
    say_all()
    click("Cancel")


@step
def a_new_heater():
    click("Kitchen", IN)
    click("Add", IN)
    click("New lamp or appliance")
    click("Heater")
    picture("7-new")
    say_all()
    click("Cancel")


@step
def a_plug_that_is_new():
    click("Add", IN)
    click("Add device")
    time.sleep(1)
    pyautogui.write(CODE, interval=0.02)
    pyautogui.press("enter")
    where("Show as lamp or appliance", wait=60)
    picture("8-plug-added")
    click("Show as lamp or appliance")
    picture("9-its-lamp")
    click("Table lamp")
    click("Create")
    time.sleep(2)
    picture("10-made")


print("APP LOG", log_of("homehub")[-3000:])
print("HOUSE LOG", log_of("hub-pretend-house")[-3000:])
for one in [app, house, home]:
    one and one.kill()
print("FAILED", failed)
sys.exit(1 if failed else 0)
