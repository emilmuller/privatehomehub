"""Makes towns.tsv from a package on PyPI, unpacked: python3 -I make.py <geonamescache> towns.tsv

It holds data of GeoNames (https://www.geonames.org), CC BY 4.0. A line has a town, its country and its time zone, and the
largest town comes first. Every time zone has the town that it is named after, however small that is.
"""

import collections, json, pathlib, sys

cache, out = map(pathlib.Path, sys.argv[1:])
data = next(cache.rglob("cities15000.json")).parent
countries = json.loads((data / "countries.json").read_text())
states = json.loads((data / "us_states.json").read_text())
towns = list(json.loads((data / "cities15000.json").read_text()).values())
towns.sort(key=lambda town: (-town["population"], town["geonameid"]))
LARGE = 300_000

namesake = lambda town: town["timezone"].split("/")[-1].replace("_", " ")
is_namesake = lambda town: namesake(town) in [town["name"], *town["alternatenames"]]
of_zone = collections.defaultdict(list)
for town in towns:
    of_zone[town["timezone"]].append(town)
first = {zone: next(filter(is_namesake, there), there[0])["geonameid"] for zone, there in of_zone.items()}

chosen = [town for town in towns if town["population"] >= LARGE or first[town["timezone"]] == town["geonameid"]]
zones_of = collections.defaultdict(set)
for town in chosen:
    zones_of[town["name"], town["countrycode"]].add(town["timezone"])
lines = {}
for town in chosen:
    country = countries[town["countrycode"]]["name"]
    name = town["name"].replace("New York City", "New York")
    if len(zones_of[town["name"], town["countrycode"]]) > 1 and town["countrycode"] == "US":
        name += ", " + states[town["admin1code"]]["name"]
    lines.setdefault("\t".join([name.replace("’", "'"), country, town["timezone"]]))
out.write_text("\n".join(lines) + "\n")
print(len(lines), "towns,", len(of_zone), "time zones,", out.stat().st_size, "bytes")
labels = collections.Counter(line.rsplit("\t", 1)[0] for line in lines)
print("the same name twice:", [label for label, count in labels.items() if count > 1])
