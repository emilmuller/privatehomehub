#!/usr/bin/env python3
"""Lets our fonts draw straight apostrophes and single quotes as typographic ones: don’t, the parents’ evening, ‘yes’.

They are only drawn that way, so what people type, copy and search for stays as it is. Fonts for code don't get this.
After a number it stays straight, as in 5' 3". Run it once on fonts that are new or were updated:

    pip install fonttools
    python3 scripts/apostrophes.py crates/hub-ui/fonts/*.ttf
"""

import sys
import unicodedata

from fontTools.otlLib import builder
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables import otTables

STRAIGHT, OPENS, CLOSES = 0x27, 0x2018, 0x2019


def feature(font):
    """The feature for forms that depend on their neighbors, which every program turns on. It is added if it is missing."""
    table = font["GSUB"].table
    records = table.FeatureList.FeatureRecord
    found = [record.Feature for record in records if record.FeatureTag == "calt"]
    if found:
        return {id(one): one for one in found}.values()
    record = otTables.FeatureRecord()
    record.FeatureTag, record.Feature = "calt", otTables.Feature()
    record.Feature.FeatureParams, record.Feature.LookupListIndex = None, []
    # They are sorted by name, and the languages count through them.
    place = sum(one.FeatureTag < "calt" for one in records)
    records.insert(place, record)
    for script in table.ScriptList.ScriptRecord:
        languages = [script.Script.DefaultLangSys, *(one.LangSys for one in script.Script.LangSysRecord)]
        for language in filter(None, languages):
            language.FeatureIndex = [place, *(one + (one >= place) for one in language.FeatureIndex)]
    return [record.Feature]


def turn(before, after, lookup, straight, glyphs):
    """Draws a straight one that stands between these with another lookup."""
    rule = otTables.ChainContextSubst()
    rule.Format = 3
    rule.BacktrackCoverage = [builder.buildCoverage(before, glyphs)] if before else []
    rule.InputCoverage = [builder.buildCoverage({straight}, glyphs)]
    rule.LookAheadCoverage = [builder.buildCoverage(after, glyphs)] if after else []
    record = otTables.SubstLookupRecord()
    record.SequenceIndex, record.LookupListIndex = 0, lookup
    rule.SubstLookupRecord = [record]
    return rule


def add(path):
    font = TTFont(path)
    cmap, glyphs = font.getBestCmap(), font.getReverseGlyphMap()
    straight, opens, closes = cmap[STRAIGHT], {cmap[STRAIGHT]: cmap[OPENS]}, {cmap[STRAIGHT]: cmap[CLOSES]}
    lookups = font["GSUB"].table.LookupList.Lookup
    if any(one.LookupType == 1 and one.SubTable[0].mapping == closes for one in lookups):
        return print(f"{path} has it already")

    def those(kind):
        return {name for code, name in cmap.items() if unicodedata.category(chr(code)).startswith(kind)}

    letters, digits, first = those("L"), those("Nd"), len(lookups)
    # The first that fits counts.
    rules = [
        turn(letters, None, first + 1, straight, glyphs),
        turn(digits, letters, first + 1, straight, glyphs),
        turn(None, letters, first, straight, glyphs),
    ]
    lookups += [builder.buildLookup([builder.buildSingleSubstSubtable(one)]) for one in (opens, closes)]
    lookups.append(builder.buildLookup(rules))
    for one in feature(font):
        one.LookupListIndex.append(first + 2)
    font.save(path)
    print(path)


for path in sys.argv[1:]:
    add(path)
