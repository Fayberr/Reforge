#!/usr/bin/env python3
"""Fit composition candidates to runtime glyph coverage and captured RGB pairs.

Input is pairs.csv from text-recipe.exe ref.png pairs. No image or label-specific
lookup table is emitted. Only general blend functions and surface parameters are fit.
"""
import collections
import csv
import itertools
import math
import sys

GROUPS = ("command", "crumb", "search", "tab")
rows = collections.Counter(
    (r["group"], *(int(r[k]) for k in ("raw", "corrected", "bg", "fg", "observed")))
    for r in csv.DictReader(open(sys.argv[1], encoding="utf-8"))
)


def errors(predict):
    bad = collections.Counter()
    for (group, raw, corrected, bg, fg, observed), count in rows.items():
        value = predict(group, raw, corrected, bg, fg)
        if value != observed:
            bad[group] += count
    return tuple(bad[g] for g in GROUPS)


def mul(a, b, bias=127):
    return (a * b + bias) // 255


def opacity(group):
    return 197 if group == "search" else 255


def single(group, _raw, c, bg, _fg):
    a = mul(c, opacity(group))
    return a + mul(bg, 255 - a)


def surface(c, brush_opacity, source, alpha, backdrop, final_bias=128):
    a = mul(c, brush_opacity)
    rgb = a + mul(source, 255 - a)
    alpha = a + mul(alpha, 255 - a)
    return rgb + mul(backdrop, 255 - alpha, final_bias)


print("Mismatch columns:", ", ".join(GROUPS))
print("Single surface, separate premultiplied rounding:", errors(single))
for bias in (0, 127, 128, 254):
    print("Final affine bias", bias, errors(lambda g, r, c, b, f:
          (255 * mul(c, opacity(g)) + b * (255 - mul(c, opacity(g))) + bias) // 255))
for bits in (4, 8):
    levels = (1 << bits) - 1
    print("Coverage quantization", bits, errors(lambda g, r, c, b, f:
          single(g, r, round(round(c * levels / 255) * 255 / levels), b, f)))
for power in (1.0, 1.4, 1.8, 2.2):
    print("Raw coverage power", power, errors(lambda g, r, c, b, f:
          round(b + (255 - b) * (r / 255) ** (1 / power) * opacity(g) / 255)))
for contrast in (0.0, 0.5, 1.0, 2.0):
    print("Raw contrast", contrast, errors(lambda g, r, c, b, f:
          round(b + (255 - b) * ((r / 255) * (1 + contrast) / (1 + r / 255 * contrast)) * opacity(g) / 255)))
for gamma in (1.0, 2.2):
    print("Blend light-space gamma", gamma, errors(lambda g, r, c, b, f:
          round(((b / 255) ** gamma * (1 - c / 255 * opacity(g) / 255)
                 + c / 255 * opacity(g) / 255) ** (1 / gamma) * 255)))

# Hold the measured reference row backdrop fixed. Fit one surface for all field text.
field_rows = [(g, c, o, n) for (g, r, c, b, f, o), n in rows.items() if g in ("crumb", "search")]
fits = []
for source, alpha, bias in itertools.product(range(45), range(256), (127, 128)):
    if source > alpha or surface(0, 255, source, alpha, 31, bias) != 44:
        continue
    bad = sum(n for g, c, o, n in field_rows if surface(c, opacity(g), source, alpha, 31, bias) != o)
    fits.append((bad, source, alpha, bias))
print("Best shared field surfaces (errors, premult RGB, alpha, final bias):", sorted(fits)[:8])

def selected(g, r, c, b, f):
    if g == "command":
        return single(g, r, c, b, f)
    source, alpha = (26, 211) if g == "tab" else (39, 213)
    return surface(c, opacity(g), source, alpha, 31)

print("Selected two-stage recipe:", errors(selected))
for group in GROUPS:
    values = collections.defaultdict(collections.Counter)
    for (g, r, c, b, f, observed), n in rows.items():
        if g == group:
            values[(r, c, b, f)][observed] += n
    lower_bound = sum(sum(v.values()) - max(v.values()) for v in values.values())
    print(group, "deterministic coverage/color lower bound:", lower_bound)
