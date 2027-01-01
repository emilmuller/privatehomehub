"""Imports lamps that aren't smart themselves from a made-up Home Assistant on Windows, like someone would."""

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


def is_it(control, name):
    # The name of a tile goes on with its state, as in "Floor lamp. 50%".
    return control.Name == name or control.Name.startswith(name + ". ")


def found(name, window=None, last=False):
    hits = []
    for one in windows():
        if window and window not in one.Name:
            continue
        hits += [control for control, _ in everything(one) if is_it(control, name) and control.BoundingRectangle.width()]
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


def typed(name):
    for window in windows():
        for control, _ in everything(window):
            if control.ControlTypeName == "EditControl" and control.Name == name:
                value = control.GetPattern(auto.PatternId.ValuePattern)
                return value.Value if value else ""
    return ""


def click(name, window=None, button="left", last=False):
    x, y = where(name, window, last=last)
    print(f"{button} click on {name!r} at {x}, {y}")
    pyautogui.moveTo(x, y, duration=0.2)
    pyautogui.click(button=button)
    time.sleep(0.8)


HOME = os.path.join(TRY, "home")
BACKUP = os.path.join(TRY, "made-up-home.tar")
subprocess.run([os.path.join(HERE, "hub-pretend-house.exe"), "--backup", BACKUP], check=True)
print(f"The backup has {os.path.getsize(BACKUP)} bytes")
home = start("homehub-test-home", "--data", HOME, "--pretend-weather", "--no-photo-search")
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


IMPORT = "Import from Home Assistant"


LAMPS = ["Ceiling lamp", "Floor lamp", "Christmas tree", "Smart plug by the sofa", "Ceiling lamp 1", "Ceiling lamp 2"]


def lamps():
    """Which of them are in the window of the smart home, and how often."""
    names = [one.Name for window in windows() if IN in window.Name for one, _ in everything(window) if one.Name]
    return {lamp: sum(name == lamp or name.startswith(lamp + ". ") for name in names) for lamp in LAMPS}


def choose_the_backup():
    click("Add", IN)
    click(IMPORT)
    time.sleep(1)
    picture("how-" + str(time.time_ns())[-4:])
    click("Choose backup")
    time.sleep(3)
    picture("file-" + str(time.time_ns())[-4:])
    pyautogui.write(BACKUP, interval=0.02)
    pyautogui.press("enter")
    where("Living room", "Import", wait=90)


@step
def looks_into_it():
    click("Smart home")
    time.sleep(3)
    click("Living room", IN)
    time.sleep(2)
    picture("1-room-before")
    print("BEFORE", lamps())
    choose_the_backup()
    picture("2-found")
    say_all()


@step
def chooses_lamps():
    click("Living room", "Import")
    picture("3-the-group")
    click("Floor lamp", "Import")
    click("Ceiling lamp", "Import")
    picture("4-back")


@step
def imports():
    click("Import", "Import", last=True)
    where("Import complete", wait=90)
    time.sleep(1)
    picture("5-complete")
    say_all()
    click("Done")


@step
def they_come():
    where("Ceiling lamp", IN, wait=90)
    time.sleep(10)
    picture("6-room-after")
    print("AFTER", lamps())
    say_all()


@step
def imports_it_again():
    before = lamps()
    choose_the_backup()
    picture("7-second")
    say_all()
    click("Import", "Import", last=True)
    where("Import complete", wait=90)
    picture("8-second-complete")
    click("Done")
    time.sleep(20)
    picture("9-room-after-second")
    print("AGAIN", lamps())
    if lamps() != before:
        failed.append("it is different after the second import")


@step
def turns_one_on():
    click("Floor lamp", IN, last=True)
    time.sleep(2)
    picture("10-clicked")


print("APP LOG", log_of("homehub")[-3000:])
print("HOUSE LOG", log_of("hub-pretend-house")[-3000:])
for one in [app, house, home]:
    one and one.kill()
print("FAILED", failed)
sys.exit(1 if failed else 0)
