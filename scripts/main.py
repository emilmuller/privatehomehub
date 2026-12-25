#!/usr/bin/env python3
"""Says whether main works, and which changes broke it.

GitHub builds and tests main after every push (.github/workflows/main.yml). What came out is kept in the repository as
a note on the commit, in refs/notes/tests, so everything that can fetch from it can read it.

    python scripts/main.py            what is broken now
    python scripts/main.py rest       for the workflow: which crates can be tested although others do not build
    python scripts/main.py result     for the workflow: sums up one of its jobs
    python scripts/main.py report     for the workflow: puts the jobs together and writes the note
"""

import argparse
import json
import re
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as xml
from pathlib import Path

NOTES = "refs/notes/tests"
ROOT = Path(__file__).resolve().parent.parent


def git(*arguments, check=True):
    done = subprocess.run(["git", *arguments], cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if check and done.returncode:
        sys.exit(f"git {' '.join(arguments)}: {done.stderr.strip()}")
    return done.stdout.strip() if done.returncode == 0 else None


def last_note(until):
    """The newest commit up to this one that was tested, and what came out."""
    noted = {line.split()[1] for line in (git("notes", f"--ref={NOTES}", "list", check=False) or "").splitlines()}
    for commit in git("rev-list", "--topo-order", until).splitlines():
        if commit in noted:
            return commit, json.loads(git("notes", f"--ref={NOTES}", "show", commit))
    return None, {"broken": [], "by_chance": []}


def crates_below(crate):
    """A crate and all others in this repository that it is built on."""
    found, waiting = set(), [crate]
    while waiting:
        name = waiting.pop()
        manifest = ROOT / "crates" / name / "Cargo.toml"
        if name in found or not manifest.exists():
            continue
        found.add(name)
        content = tomllib.loads(manifest.read_text(encoding="utf-8"))
        parts = [content, *content.get("target", {}).values()]
        for part in parts:
            for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                waiting += [name for name in part.get(kind, {}) if name.startswith("hub-")]
    return sorted(found)


def not_built(log):
    """The crates that do not build, each with the parts of it: a library, or one file with tests."""
    found = {}
    log = Path(log).read_text(encoding="utf-8", errors="replace")
    for crate, part in re.findall(r"could not compile `([^`]+)`(?: \((.+?)\))?", log):
        found.setdefault(crate, set()).add(part)
    return found


def rest(arguments):
    """Cargo tests nothing at all when something does not build, so that is left out."""
    broken = not_built(arguments.log)
    only_tests = {crate for crate, parts in broken.items() if all(re.search(r"test|example", part) for part in parts)}
    if arguments.crate:
        crate = arguments.crate
        if set(crates_below(crate)) & (broken.keys() - only_tests) or any("lib test" in part for part in broken.get(crate, ())):
            return print("nothing")
        files = {file.stem for file in (ROOT / "crates" / crate / "tests").glob("*.rs")}
        files -= {name for part in broken.get(crate, ()) for name in re.findall(r'test "([^"]+)"', part)}
        chosen = " ".join(f"--test {name}" for name in sorted(files))
        return print(f"-p {crate} --lib --bins {chosen}" if broken else f"-p {crate} --tests")
    left_out = set(only_tests)
    for folder in (ROOT / "crates").iterdir():
        if set(crates_below(folder.name)) & (broken.keys() - only_tests):
            left_out.add(folder.name)
    left_out.add("hub-server")
    print("--workspace --tests", *(f"--exclude {name}" for name in sorted(left_out)))


def result(arguments):
    failed, by_chance, ran = [], [], 0
    junit = Path(arguments.junit)
    if junit.exists():
        for suite in xml.parse(junit).getroot().iter("testsuite"):
            for case in suite.iter("testcase"):
                ran += 1
                name = f"{suite.get('name')} {case.get('name')}"
                if case.find("failure") is not None or case.find("error") is not None:
                    failed.append(name)
                elif case.find("flakyFailure") is not None or case.find("flakyError") is not None:
                    by_chance.append(name)
    summary = {"job": arguments.job, "not_built": sorted(not_built(arguments.log)), "failed": failed, "by_chance": by_chance, "ran": ran}
    Path(arguments.to).write_text(json.dumps(summary), encoding="utf-8")
    print(json.dumps(summary, indent=2))


def report(arguments):
    commit = git("rev-parse", "HEAD")
    before, known = last_note("HEAD")
    known = {broken["what"]: broken for broken in known["broken"]}
    jobs = [json.loads(file.read_text(encoding="utf-8")) for file in sorted(Path(arguments.results).rglob("*.json"))]
    broken, by_chance = {}, set()

    def add(what, crate, job):
        first = known.get(what, {"after": before, "since": commit})
        entry = broken.setdefault(
            what, {"what": what, "crate": crate, "on": [], "after": first["after"], "since": first["since"]}
        )
        entry["on"].append(job)

    for job in jobs:
        for crate in job["not_built"]:
            add(f"{crate} does not build", crate, job["job"])
        for test in job["failed"]:
            add(test, re.split(r"::| ", test)[0], job["job"])
        by_chance.update(job["by_chance"])
        # Nothing ran, and nothing says why.
        if not job["ran"] and not job["not_built"]:
            add(f"{job['job']}: no tests ran", None, job["job"])
    for missing in sorted(set(arguments.jobs) - {job["job"] for job in jobs}):
        add(f"{missing}: did not finish", None, missing)

    note = {"broken": list(broken.values()), "by_chance": sorted(by_chance), "run": arguments.run}
    git("notes", f"--ref={NOTES}", "add", "-f", "-m", json.dumps(note, indent=1), commit)
    git("push", "-q", "origin", NOTES)
    text = words(commit, note)
    print(text)
    if arguments.summary:
        Path(arguments.summary).write_text(f"```\n{text}\n```\n", encoding="utf-8")
    if arguments.status:
        names = ", ".join(broken)
        said = f"{len(broken)} broken: {names}" if broken else f"{sum(job['ran'] for job in jobs)} tests passed"
        state = "failure" if broken else "success"
        Path(arguments.status).write_text(f"state={state}\ndescription={said[:139]}\n", encoding="utf-8")


def changes_behind(entry):
    """The changes that came in between, of the crate and what it is built on."""
    paths = [f"crates/{name}" for name in crates_below(entry["crate"])] if entry["crate"] else []
    between = f"{entry['after']}..{entry['since']}" if entry["after"] else entry["since"]
    form = "--format=%h %s%x09%(trailers:key=Claude-Session,valueonly,separator=%x20)"
    lines = git("log", "--no-merges", "-12", form, between, "--", *paths, "Cargo.lock", check=False) or ""
    return [line.rstrip("\t").replace("\t", "\n        ") for line in lines.splitlines()]


def words(commit, note):
    lines = [f"Tested: {git('log', '-1', '--format=%h %s (%cr)', commit)}"]
    if not note["broken"]:
        lines.append("Everything builds and all tests pass.")
    for entry in note["broken"]:
        lines += ["", f"BROKEN: {entry['what']}", f"    on {', '.join(entry['on'])}"]
        if entry["after"]:
            lines.append(f"    since one of these changes, after {entry['after'][:8]}:")
            lines += [f"      {line}" for line in changes_behind(entry)]
    if note["by_chance"]:
        lines += ["", "Failed once and passed the second time:", *(f"    {name}" for name in note["by_chance"])]
    if note.get("run"):
        lines += ["", f"Log: {note['run']}"]
    return "\n".join(lines)


def show(_):
    git("fetch", "-q", "origin", "main", check=False)
    git("fetch", "-q", "origin", f"+{NOTES}:{NOTES}", check=False)
    commit, note = last_note("origin/main")
    if not commit:
        sys.exit("Nothing has been tested yet.")
    print(words(commit, note))
    waiting = git("rev-list", "--count", "--no-merges", f"{commit}..origin/main")
    if waiting != "0":
        print(f"\nNot tested yet: {waiting} newer changes on main")
    sys.exit(1 if note["broken"] else 0)


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.set_defaults(do=show)
    parts = parser.add_subparsers()
    others = parts.add_parser("rest")
    others.add_argument("--log", required=True)
    others.add_argument("--crate", help="only this one, and not all but the server")
    others.set_defaults(do=rest)
    one = parts.add_parser("result")
    one.add_argument("--job", required=True)
    one.add_argument("--log", required=True)
    one.add_argument("--junit", required=True)
    one.add_argument("--to", required=True)
    one.set_defaults(do=result)
    all_of_them = parts.add_parser("report")
    all_of_them.add_argument("results")
    all_of_them.add_argument("--jobs", nargs="+", default=[])
    all_of_them.add_argument("--run")
    all_of_them.add_argument("--summary")
    all_of_them.add_argument("--status")
    all_of_them.set_defaults(do=report)
    arguments = parser.parse_args()
    arguments.do(arguments)


if __name__ == "__main__":
    main()
