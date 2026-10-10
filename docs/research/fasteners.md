# Metric fastener presets: verification of spec §10.2

Research date: 2026-10-10. Method: checked each column of the spec §10.2 table
against secondary reproductions of the ISO/DIN tables (the standards
themselves are paywalled and were not read) and against the vendors' own
dimension charts for heat-set inserts (Ruthex and CNC Kitchen, read from the
images on their shop pages). Confidence is given per column.

## Corrected table

Values in mm. The ISO columns are nominal reference values with no print
compensation (see "Print fit" below).

| Preset | clearance | tap | head_d (socket) | head_h | csk_d (90°) | nut_af | nut_h | insert_d | insert_depth |
|---|---|---|---|---|---|---|---|---|---|
| `m2`   | 2.4 | 1.6  | 3.8  | 2   | 4.7   | 4   | 1.6 | 3.2 | 5.0  |
| `m2_5` | 2.9 | 2.05 | 4.5  | 2.5 | 5.88  | 5   | 2   | 4.0 | 6.7  |
| `m3`   | 3.4 | 2.5  | 5.5  | 3   | 6.72  | 5.5 | 2.4 | 4.0 | 6.7  |
| `m4`   | 4.5 | 3.3  | 7    | 4   | 8.96  | 7   | 3.2 | 5.6 | 9.1  |
| `m5`   | 5.5 | 4.2  | 8.5  | 5   | 11.2  | 8   | 4.7 | 6.4 | 10.5 |
| `m6`   | 6.6 | 5    | 10   | 6   | 13.44 | 10  | 5.2 | 8.0 | 13.7 |

`insert_depth` here means the **minimum hole depth** (insert length + 1 mm,
which both vendors specify). If the spec meant the field to be the insert
length, keep the length in a separate `insert_len` field (proposed below)
rather than reusing `insert_depth`.

## Differences from the current spec table (old → new)

| Field | Preset | Old | New | Why |
|---|---|---|---|---|
| csk_d | m2 | 4.4 | 4.7 | 4.4 is the theoretical max dk of ISO 2009/7046 (slotted/cross countersunk), not ISO 10642. ISO 10642 has covered M2 to M20 since the 2019 edition; supplier data gives 4.7. |
| csk_d | m2_5 | 5.5 | 5.88 | Same reason as m2 (5.5 is the ISO 2009/7046 value). |
| insert_d | m2_5 | 3.5 | 4.0 | Ruthex and CNC Kitchen both use 4.0 mm for M2.5 (same OD, 4.6 mm, as their M3 insert). Neither sells an insert that fits a 3.5 mm hole. |
| insert_depth | m2 | 4 | 5.0 | Changed to the minimum hole depth (L + 1). Ruthex M2 is 4.0 long. |
| insert_depth | m2_5 | 5 | 6.7 | Ruthex M2.5 is 5.7 long, CNC Kitchen M2.5 is 4.0 long. 5 matched neither. |
| insert_depth | m3 | 5.7 | 6.7 | L + 1 |
| insert_depth | m4 | 8.1 | 9.1 | L + 1 |
| insert_depth | m5 | 9.5 | 10.5 | L + 1 |
| insert_depth | m6 | 12.7 | 13.7 | L + 1 |

All other cells (clearance, tap, head_d, head_h, csk_d for M3 to M6, nut_af,
nut_h, and insert_d for m2, m3, m4, m5, m6) were confirmed unchanged.

If the spec keeps `insert_depth` as the insert length, then the only insert
changes are m2_5: insert_d 3.5 → 4.0 and insert_depth 5 → 5.7 (Ruthex).

## Per-column notes

### clearance: ISO 273, medium series (confidence: high)

ISO 273:1979 (reviewed and confirmed 2024) gives three series:

| | M2 | M2.5 | M3 | M4 | M5 | M6 |
|---|---|---|---|---|---|---|
| fine (close)  | 2.2 | 2.7 | 3.2 | 4.3 | 5.3 | 6.4 |
| **medium**    | 2.4 | 2.9 | 3.4 | 4.5 | 5.5 | 6.6 |
| coarse (free) | 2.6 | 3.1 | 3.6 | 4.8 | 5.8 | 7.0 |

The spec values are the medium series and are correct.
Sources: https://optimas.com/technical-resources/tapping-sizes/ (close/medium/free
table), https://www.iso.org/standard/4183.html (status). A Chinese
reproduction of the ISO 273 table gives the same values:
https://big5.164580.com/info_64787.html.

Suggestion: expose `clearance_fine` / `clearance_coarse` (or a
`fit: fine|medium|coarse` argument), since the coarse series is a common
choice for printed parts.

### tap: tap drill for ISO metric coarse threads (confidence: high)

Tap drill ≈ d − P: M2×0.4 → 1.6, M2.5×0.45 → 2.05, M3×0.5 → 2.5,
M4×0.7 → 3.3, M5×0.8 → 4.2, M6×1 → 5.0. These are the values for cutting
threads in metal and are correct.
Source: https://optimas.com/technical-resources/tapping-sizes/

For screwing directly into plastic, these holes are too small when printed
(see "Print fit").

### head_d / head_h: ISO 4762 socket head cap screw (confidence: high)

dk max (plain head): 3.80 / 4.50 / 5.50 / 7.00 / 8.50 / 10.00. k max = d.
For a knurled head dk max is 0.18 to 0.22 mm larger (3.98 / 4.68 / 5.68 /
7.22 / 8.72 / 10.22). A counterbore sized from `head_d` alone is a
zero-clearance fit, so a counterbore field (below) is better.
Source: https://www.fasteners.eu/standards/ISO/4762/

### csk_d: ISO 10642 hexagon socket countersunk, 90° (confidence: high for M3 to M6, medium for M2/M2.5)

ISO 10642 tabulates a **theoretical max** dk (a sharp edge, used to size the
countersink) and a smaller **actual min** dk (the real head, which is
truncated at the rim). The countersink must use the theoretical max so the
head sits flush or slightly below the surface.

| | M2 | M2.5 | M3 | M4 | M5 | M6 |
|---|---|---|---|---|---|---|
| dk theoretical max | 4.7* | 5.88* | 6.72 | 8.96 | 11.20 | 13.44 |
| dk actual min | ~3.66* | ~4.66* | 5.54 | 7.53 | 9.43 | 11.34 |
| k max (head height) | 1.35* | 1.69* | 1.86 | 2.48 | 3.10 | 3.72 |

- M3 to M6: the spec values are correct. Engineers Edge's ISO 10642 table
  gives the theoretical max and actual min values, and supplier data
  (Keller & Kalmbach M4 8.96/2.48, M6 13.44/3.72; Accu M3 6.72 +0/−1.18)
  agrees.
  https://engineersedge.com/hardware/bs_en_iso_10642_14583.htm,
  https://www.keller-kalmbach.com/products/fasteners/screws/countersunk-screws/iso-10642-countersunk-head-screw/p/5210642616,
  https://www.accu.co.uk/countersunk-socket-head-screws/5420-SSK-M3-4-A2
- *M2/M2.5: ISO 10642:2004 started at M3. The 2019 edition (and the 2026
  edition 4) covers M2 to M20, per the BSI/ISO abstracts. I could not read
  the standard's table. Accu's ISO 10642 listings give M2 dk 4.7 (+0/−1.04),
  k 1.35 and M2.5 dk 5.88 (+0/−1.22), k 1.69. These are self-consistent
  with a 90° cone (k = (dk − d)/2), but they come from a single supplier.
  https://accu-components.com/us/countersunk-socket-head-screws/5405-SSK-M2-5-A2,
  https://accu-components.com/us/countersunk-socket-head-screws/5413-SSK-M2-5-5-A2,
  https://www.iso.org/standard/90795.html
- The old spec values for M2/M2.5 (4.4 / 5.5) are the theoretical max dk of
  ISO 2009/ISO 7046 slotted/cross-recessed countersunk screws (from memory,
  not re-verified). Those screws are common at M2/M2.5, so an M2 countersink
  of 4.7 also accepts them.
- Watch out: DIN 7991, the older German standard that ISO 10642 replaces,
  has *different* heads (M3 dk 6.0, M4 8.0, M5 10.0, M6 12.0). Some sites,
  e.g. fasteners.eu, show the DIN 7991 table under the ISO 10642 heading:
  https://www.fasteners.eu/standards/ISO/10642/. A countersink sized for
  ISO 10642 also seats DIN 7991 screws, slightly deeper.

### nut_af / nut_h: ISO 4032 hex nut, style 1 (confidence: high)

s (across flats) max 4 / 5 / 5.5 / 7 / 8 / 10. m max 1.6 / 2.0 / 2.4 / 3.2 /
4.7 / 5.2. The spec values are correct.
Across corners e min: 4.32 / 5.45 / 6.01 / 7.66 / 8.79 / 11.05. A printed hex
pocket is sized from s, so e is only needed to compute the pocket's
circumscribed circle.
Source: https://www.fasteners.eu/standards/ISO/4032/

### insert_d / insert_depth: heat-set inserts (confidence: high for the vendor values; the column is only a convention)

Both vendors' charts give the hole diameter, the insert length L, the insert
OD, and a minimum hole depth of **L + 1 mm**, for blind and through holes.

| Size | Ruthex hole (d3) | Ruthex L | Ruthex OD | CNC Kitchen hole (D2) | CNC Kitchen L | CNC Kitchen OD | min wall W |
|---|---|---|---|---|---|---|---|
| M2   | 3.2 | 4.0  | 3.6 | 3.2 | 3.0  | 3.6 | 1.3 |
| M2.5 | 4.0 | 5.7  | 4.6 | 4.0 | 4.0  | 4.6 | 1.6 |
| M3   | 4.0 | 5.7  | 4.6 | 4.0 | 5.7  | 4.6 | 1.6 |
| M3 short | 4.0 | 4.0 | 4.6 | 4.0 | 3.0 | 4.6 | 1.6 |
| M3×5×4 (Voron) | 4.4 | 4.0 | 5.0 | 4.4 | 4.0 | 5.0 | 1.3 / 1.6 |
| M4   | 5.6 | 8.1  | 6.3 | 5.7 | 8.1  | 6.3 | 2.1 |
| M5   | 6.4 | 9.5  | 7.1 | 6.5 | 9.5  | 7.1 | 2.6 |
| M6   | 8.0 | 12.7 | 8.7 | 8.1 | 12.7 | 8.7 | 3.3 |

How far they disagree:
- **Hole diameter:** they agree exactly for M2, M2.5 and M3. CNC Kitchen is
  0.1 mm larger for M4, M5 and M6, which is well below FDM hole-size scatter.
  The table uses Ruthex. Ruthex sells drills in exactly these sizes
  (3.2 / 4.0 / 5.6 / 6.4 / 8.0), and its standard M3 to M6 lengths match the
  old spec.
- **Length:** they agree for M3 to M6. For the small sizes they don't: M2 is
  4.0 (Ruthex) or 3.0 (CNC Kitchen), and M2.5 is 5.7 or 4.0. The spec value
  of 5 for M2.5 matched neither, and neither vendor has a 3.5 mm M2.5 hole.
- **Other vendors:** the generic industrial and moulding tables (e.g. Pencom,
  thermoplastic boss: M3 4.5 to 4.6, M4 5.8 to 5.9) and service-bureau specs
  (JLC3DP: M3 hole 3.6) are for different insert geometries and don't match
  the maker inserts. Presets should name the insert family they assume.

Sources:
- Ruthex dimension chart (image on every insert product page):
  https://www.ruthex.de/en/products/ruthex-gewindeeinsatz-m3-100-stuck-rx-m3x5-7-messing-gewindebuchsen,
  image https://cdn.shopify.com/s/files/1/0567/7019/9760/files/1Tabelle.PT05_eb2a30fa-5c34-46f8-b557-a6c432354560.jpg
- Ruthex drill set (3.2 / 4 / 5.6 / 6.4 / 8 mm for M2, M2.5, M3, M4, M5, M6):
  https://www.ruthex.de/en/products/ruthex-hss-bohrer-set-5-tlg-fur-gewindeeinsatze-m2-m2-5-m3-m4-m5-m6-din-338-bohrer-3-2-4-0-5-6-6-4-8-0-mm-fur-kunststoff-stahl-alu-kupfer-messing-uvm
- CNC Kitchen "Dimensions & Design Guidelines, metric":
  https://cnckitchen.store/products/heat-set-insert-m3-x-5-7-100-pieces,
  image https://cnckitchen.store/cdn/shop/files/table_metric.png
- Generic (non-maker) comparisons: https://www.pencomsf.com/?p=87703,
  https://jlc3dp.com/help/article/threaded-insert-service

## Print fit (separate from the ISO reference values)

The ISO and vendor values above should stay the canonical preset values.
FDM holes come out undersized, holes with a vertical axis more than
horizontal ones, and by an amount that depends on the printer, slicer and
material. Print compensation therefore belongs in a separate layer: a
`printing` variant of each preset, or a global `fit`/`hole_offset` setting
applied to hole-type fields. It should not be baked into the table.

What makers do, with sources:

- **Self-tapping machine screws into plastic** use a hole well above the
  metal tap drill. Bambu Lab's community guide (MakerWorld account, tuned
  for X1/P1/A1) gives these hole sizes for machine screws:

  | Filament / orientation | M2 | M2.5 | M3 | M4 |
  |---|---|---|---|---|
  | PLA, horizontal | 2.10 | 2.50 | 2.90 | 3.75 |
  | PLA, vertical   | 1.84 | 2.30 | 2.72 | 3.55 |
  | PETG HF, horizontal | 1.95 | 2.45 | 2.90 | 3.75 |
  | PETG HF, vertical   | 1.70 | 2.15 | 2.60 | 3.40 |

  https://forum.bambulab.com/t/how-to-design-screw-holes-for-3d-printing/217352
  (also https://makerworld.com/ja/community/post/1182854). That is about
  0.9·d, compared with the metal tap drill of about 0.83·d. The guide also
  recommends at least 2 to 3 perimeters around such holes.
- **Clearance holes:** the usual advice is to add 0.1 to 0.3 mm on top of
  the nominal, or to use the ISO 273 coarse series.
  https://b3dkit.readthedocs.io/en/latest/bolt_fittings/ (M3 shaft 3.3, head
  6.2; "+0.2 to 0.3 mm" for loose fits).
- **Nut traps:** add 0.2 to 0.3 mm across flats. A University of York FDM
  guide (Stratasys F170, ASA) uses 5.8 for an M3 nut (5.5 nominal):
  https://uoy.atlassian.net/wiki/x/OYDcAg, and b3dkit uses 5.6 to 5.8.
- **Heat-set inserts:** the vendor holes are already meant for printed parts.
  Ruthex notes that printed holes shrink and sells drills to open them up
  afterwards. Don't add clearance here: the insert needs plastic to melt into.

Proposed `print` defaults (starting points that a calibration offset can
override):

| Preset | tap_print (self-tap, PLA) | clearance_print | nut_af_print |
|---|---|---|---|
| m2   | 1.9 | 2.6 | 4.3 |
| m2_5 | 2.4 | 3.1 | 5.3 |
| m3   | 2.8 | 3.6 | 5.8 |
| m4   | 3.6 | 4.8 | 7.3 |
| m5   | 4.5† | 5.8 | 8.3 |
| m6   | 5.4† | 7.0 | 10.3 |

tap_print is the midpoint of Bambu's horizontal and vertical PLA values.
†M5/M6 are extrapolated at about 0.9·d with no direct source. clearance_print
is the ISO 273 coarse series. nut_af_print is s + 0.3.

## Suggested additional fields

| Field | M2 | M2.5 | M3 | M4 | M5 | M6 | Source / confidence |
|---|---|---|---|---|---|---|---|
| `insert_len` (Ruthex standard) | 4.0 | 5.7 | 5.7 | 8.1 | 9.5 | 12.7 | vendor charts, high |
| `insert_od` | 3.6 | 4.6 | 4.6 | 6.3 | 7.1 | 8.7 | vendor charts, high |
| `insert_wall` (min wall) | 1.3 | 1.6 | 1.6 | 2.1 | 2.6 | 3.3 | vendor charts, high |
| `nut_e` (across corners, min) | 4.32 | 5.45 | 6.01 | 7.66 | 8.79 | 11.05 | ISO 4032, high |
| `nylock_h` (ISO 10511 / DIN 985 h max) | – | – | 4 | 5 | 5 | 6 | fasteners.eu ISO 10511, high. M2/M2.5 are not in ISO 10511 or the DIN 985 table I read; AF is the same as ISO 4032 |
| `csk_h` (ISO 10642 k max) | 1.35 | 1.69 | 1.86 | 2.48 | 3.10 | 3.72 | M3 to M6 high, M2/M2.5 medium |
| `washer_d` (ISO 7089 d2 max) | 5 | 6 | 7 | 9 | 10 | 12 | fasteners.eu ISO 7089, high |
| `washer_h` (ISO 7089 nominal) | 0.3 | 0.5 | 0.5 | 0.8 | 1.0 | 1.6 | same, high |
| `cbore_d` (counterbore for ISO 4762, DIN 974-1) | 4.4 | 5.5 | 6.5 | 8 | 10 | 11 | from memory, **not verified** (DIN 974-1 is paywalled). Alternative rule: head_d + 0.5 to 1 |
| `hex_key` (ISO 4762 socket s) | 1.5 | 2 | 2.5 | 3 | 4 | 5 | fasteners.eu ISO 4762, high |
| `pitch` | 0.4 | 0.45 | 0.5 | 0.7 | 0.8 | 1.0 | high |

Also worth deciding:
- `insert_depth` semantics: minimum hole depth (L + 1) or insert length.
  This report recommends both fields, `insert_len` and `insert_depth = insert_len + 1`.
- A preset family selector for inserts (`standard` / `short` / `voron`),
  since M3 short (L 4.0) and the M3×5×4 Voron insert (hole 4.4) are very
  common.
- Whether `clearance` should take a series argument (fine/medium/coarse).

## Confidence summary

- clearance, tap, head_d, head_h, nut_af, nut_h: **high**. Several
  independent reproductions agree, and all match the old spec.
- csk_d M3 to M6: **high**. csk_d M2/M2.5 (4.7 / 5.88): **medium**, from a
  single supplier's ISO 10642 data, consistent with a 90° cone. The ISO
  10642:2019/2026 table itself was not seen.
- insert_d: **high** that it matches what Ruthex and CNC Kitchen publish.
  insert_depth: **high** for the vendor L and the L + 1 rule. Whether the
  field should hold L or L + 1 is a spec decision.
- Print-fit numbers: **low to medium**. They are community and vendor
  guidance for specific printers, and the M5/M6 self-tap values are
  extrapolated.
- cbore_d: **low** (from memory, unverified).
