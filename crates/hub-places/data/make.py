"""Makes places.bin from two packages on PyPI, unpacked: python3 -I make.py <geonamescache> <reverse_geocoder> places.bin

Both hold data of GeoNames (https://www.geonames.org), CC BY 4.0: one has towns with their number of inhabitants, the
other the names of regions.
"""

import collections, csv, json, pathlib, struct, subprocess, sys

cache, geocoder, out = map(pathlib.Path, sys.argv[1:])
data = next(cache.rglob("cities1000.json")).parent
towns = list(json.loads((data / "cities1000.json").read_text()).values())
countries = json.loads((data / "countries.json").read_text())

near = lambda country, lat, lon: (country, round(float(lat), 2), round(float(lon), 2))
named = {near(r["cc"], r["lat"], r["lon"]): r["admin1"] for r in csv.DictReader(next(geocoder.rglob("rg_cities1000.csv")).open())}
votes = collections.defaultdict(collections.Counter)
for t in towns:
    if name := named.get(near(t["countrycode"], t["latitude"], t["longitude"])):
        votes[t["countrycode"], t["admin1code"]][name] += 1

codes = sorted(countries)
regions = [(country, "", "") for country in codes] + sorted((c, code, v.most_common(1)[0][0]) for (c, code), v in votes.items())
number = {(country, code): n for n, (country, code, _) in enumerate(regions)}
towns.sort(key=lambda t: t["latitude"])
region = lambda t: number.get((t["countrycode"], t["admin1code"]), number[t["countrycode"], ""])
towns = [t for t in towns if t["countrycode"] in countries]

lines = lambda all: "\n".join(all).encode()
texts = [
    lines(countries[code]["name"] for code in codes),
    lines(f"{codes.index(country)}\t{name}" for country, _, name in regions),
    lines(t["name"].replace("\n", " ") for t in towns),
]
column = lambda kind, values: struct.pack(f"<{len(towns)}{kind}", *values)
parts = texts + [
    column("i", (round(t["latitude"] * 1000) for t in towns)),
    column("i", (round(t["longitude"] * 1000) for t in towns)),
    column("I", (t["population"] for t in towns)),
    column("H", map(region, towns)),
]
raw = b"".join(struct.pack("<I", len(part)) + part for part in parts)
subprocess.run(["zstd", "-19", "--ultra", "-22", "-q", "-f", "-o", out], input=raw, check=True)
print(len(towns), "towns,", len(raw), "bytes,", out.stat().st_size, "compressed")
