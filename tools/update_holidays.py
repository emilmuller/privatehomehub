"""Writes crates/hub-dates/data/holidays.json.gz, the public holidays of every country.

Needs the `holidays` package (MIT licence): pip install holidays. Run it again about once a year, because governments
move holidays and the hub only knows the years below.
"""

import gzip
import json
import sys
import warnings
from datetime import date
from pathlib import Path

import holidays
from holidays.registry import COUNTRIES

warnings.filterwarnings("ignore")
YEARS = range(date.today().year - 2, date.today().year + 11)
TARGET = Path(__file__).parent.parent / "crates/hub-dates/data/holidays.json.gz"


def days(country, language, region=None):
    try:
        return holidays.country_holidays(country, subdiv=region, years=YEARS, language=language)
    except NotImplementedError:
        return {}


def rows(country, region=None, without=()):
    local, english = days(country, None, region), days(country, "en_US", region)
    return [
        [day.isoformat(), local[day], english.get(day, local[day])]
        for day in sorted(local)
        if day not in without
    ]


def spaced(name):
    """HongKong becomes Hong Kong."""
    return "".join(f" {c}" if c.isupper() and i and not name[i - 1].isupper() else c for i, c in enumerate(name))


names = {codes[1]: spaced(codes[0]) for codes in COUNTRIES.values()}
result = {}
for code, regions in sorted(holidays.list_supported_countries(include_aliases=False).items()):
    national = days(code, None)
    country = {"name": names.get(code, code), "days": rows(code), "regions": {}}
    if not country["days"]:
        print(f"no holidays for {code}", file=sys.stderr)
        continue
    aliases = {v: k for k, v in getattr(national, "subdivisions_aliases", {}).items()}
    for region in regions:
        # National holidays that a region does not have are rare enough to leave out here.
        extra = rows(code, region, national)
        if extra:
            country["regions"][region] = {"name": aliases.get(region, region), "days": extra}
    result[code] = country

text = json.dumps(result, ensure_ascii=False, separators=(",", ":")).encode()
TARGET.write_bytes(gzip.compress(text, mtime=0))
print(f"{len(result)} countries, {TARGET.stat().st_size // 1024} KB, {YEARS[0]} to {YEARS[-1]}")
