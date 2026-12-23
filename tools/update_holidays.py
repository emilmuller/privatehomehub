"""Writes crates/hub-dates/data/holidays.bin and the index to it, holidays.json: the public holidays of every country and region, and whatever else is
known to be special there, such as optional holidays and extra working days.

Needs the `holidays` package (MIT licence): pip install holidays. Run it again about once a year, because governments
move holidays and the hub only knows the years below. `official_holidays.json` has the lists that a government has
published and that the package has wrong. They win.
"""

import gzip
import json
import re
import sys
import unicodedata
import warnings
from datetime import date
from pathlib import Path

import holidays
from holidays.registry import COUNTRIES

warnings.filterwarnings("ignore")
YEARS = range(date.today().year - 2, date.today().year + 11)
HERE = Path(__file__).parent
DATA = HERE.parent / "crates/hub-dates/data"
OFFICIAL = json.loads((HERE / "official_holidays.json").read_text())

# Islamic months begin when somebody sees the new moon, so nobody knows these days for certain before.
SEEN = re.compile(r"\b(Eid|Ramadan|Ashura|Muharram|Arafah?|Islamic New Year|Prophet|Isra'?|Laylat|Bara'?at|Jumu)", re.I)
ESTIMATED = re.compile(r" ?\((observed, )?estimated\)")


def days(country, language, region=None, category="public"):
    make = lambda **more: holidays.country_holidays(
        country, subdiv=region, years=YEARS, language=language, categories=category, **more
    )
    try:
        return make()
    except NotImplementedError:
        return {}


def without_mark(local, english):
    """The mark is in the language of the country, but always in the last brackets."""
    if not ESTIMATED.search(english):
        return local
    return "; ".join(re.sub(r"\s*[(（][^()（）]*[)）]$", "", name) for name in local.split("; "))


def row(day, local, english):
    is_open = bool(ESTIMATED.search(english) or SEEN.search(english))
    found = [day, without_mark(local, english), ESTIMATED.sub("", english)]
    return found + [1] if is_open else found


def rows(country, region=None, category="public"):
    local, english = days(country, None, region, category), days(country, "en_US", region, category)
    found = {day.isoformat(): row(day.isoformat(), local[day], english.get(day, local[day])) for day in sorted(local)}
    official = OFFICIAL.get(country, {}).get(region or "", {}).get(category, {})
    for year, list_ in official.items():
        found = {day: known for day, known in found.items() if not day.startswith(year)}
        for day, name, *_ in list_["days"]:
            found[f"{year}-{day}"] = row(f"{year}-{day}", name, name)
    return [found[day] for day in sorted(found)]


def spaced(name):
    """HongKong becomes Hong Kong."""
    return "".join(f" {c}" if c.isupper() and i and not name[i - 1].isupper() else c for i, c in enumerate(name))


def region_name(country, name):
    """The library writes the states of India with the signs scholars use, as in Rājasthān. The states themselves do not."""
    return "".join(c for c in unicodedata.normalize("NFD", name) if not unicodedata.combining(c)) if country == "IN" else name


names = {codes[1]: spaced(codes[0]) for codes in COUNTRIES.values()} | {"AX": "Åland Islands"}
result = {}
for code, regions in sorted(holidays.list_supported_countries(include_aliases=False).items()):
    known = holidays.country_holidays(code)
    others = [category for category in known.supported_categories if category != "public"]
    country = {"name": names.get(code, code), "days": rows(code), "regions": {}}
    if not country["days"]:
        print(f"no holidays for {code}", file=sys.stderr)
        continue
    country["more"] = {category: found for category in others if (found := rows(code, None, category))}
    aliases = {v: k for k, v in getattr(known, "subdivisions_aliases", {}).items()}
    national = {tuple(day[:2]) for day in country["days"]}
    for region in regions:
        whole = rows(code, region)
        whole_days = {tuple(day[:2]) for day in whole}
        entry = {
            "name": region_name(code, aliases.get(region, region)),
            "days": [day for day in whole if tuple(day[:2]) not in national],
            # National days that this region does not have, or calls something else.
            "without": sorted(day for day, name in national if (day, name) not in whole_days),
            "more": {
                category: found
                for category in others
                if (found := rows(code, region, category)) and found != country["more"].get(category)
            },
        }
        entry = {key: value for key, value in entry.items() if value}
        if len(entry) > 1:
            country["regions"][region] = entry
    result[code] = {key: value for key, value in country.items() if value or key in ("name", "days")}

# Each country is packed on its own, because a home needs a few of them and all together take much memory.
packed, index = b"", []
for code, country in result.items():
    entry = {
        "code": code,
        "name": country["name"],
        "regions": [[region, known["name"], list(known.get("more", {}))] for region, known in country.get("regions", {}).items()],
        "more": list(country.get("more", {})),
        "at": len(packed),
    }
    packed += gzip.compress(json.dumps(country, ensure_ascii=False, separators=(",", ":")).encode(), mtime=0)
    index.append(entry | {"end": len(packed)})
(DATA / "holidays.bin").write_bytes(packed)
(DATA / "holidays.json").write_text(json.dumps(index, ensure_ascii=False, separators=(",", ":")))
regions = sum(len(country["regions"]) for country in index)
print(f"{len(index)} countries, {regions} regions, {len(packed) // 1024} KB, {YEARS[0]} to {YEARS[-1]}")
