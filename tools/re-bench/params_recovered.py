#!/usr/bin/env python3
"""Phase 4 acceptance metric (concept docs/design/reverse-engineering.md §7):
the share of an example's params whose values appear among a cleaned
draft's params, names ignored.

    python3 -I tools/re-bench/params_recovered.py EXAMPLES_DIR DRAFT_DIR NAME...

For each NAME, EXAMPLES_DIR/NAME.shift is the original and
DRAFT_DIR/NAME.clean.shift the draft after `propose` and `intents
--reference --apply all` (DRAFT_DIR/NAME.draft.shift is the draft before).
Counted: top-level params whose value is a plain number with a length or
angle unit (mm, cm, in, deg); counts, tuples, strings and fastener names are
left out. A value matches within 1e-3 (mm or deg). Prints a Markdown row
per example and the total.
"""
import re
import sys

NUM = r'(-?\d+(?:\.\d+)?)(mm|cm|in|deg)?'


def conv(v, u):
    return float(v) * {'cm': 10.0, 'in': 25.4}.get(u or 'mm', 1.0)


def params(path, units_only):
    out = []
    for line in open(path, encoding='utf-8'):
        m = re.match(r'\s*param\s+(\w+)\s*=\s*' + NUM + r'(\s|$)', line)
        if m and (m.group(3) or not units_only):
            out.append((m.group(1), conv(m.group(2), m.group(3))))
    return out


def main():
    examples, drafts, names = sys.argv[1], sys.argv[2], sys.argv[3:]
    total = found = 0
    print('| Example | Params | Recovered | Missed | Draft params | Cleaned params |')
    print('|---|---|---|---|---|---|')
    for n in names:
        orig = params(f'{examples}/{n}.shift', True)
        draft = [v for _, v in params(f'{drafts}/{n}.draft.shift', False)]
        clean = [v for _, v in params(f'{drafts}/{n}.clean.shift', False)]
        hit = [p for p in orig if any(abs(abs(v) - p[1]) < 1e-3 for v in clean)]
        miss = [p[0] for p in orig if p not in hit]
        total += len(orig)
        found += len(hit)
        print(f'| {n} | {len(orig)} | {len(hit)} | {", ".join(miss) or "—"} '
              f'| {len(draft)} | {len(clean)} |')
    print(f'| **all** | {total} | {found} ({100.0 * found / max(total, 1):.0f} %) | | | |')


if __name__ == '__main__':
    main()
