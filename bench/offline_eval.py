#!/usr/bin/env python3
"""
offline_eval.py - sweep scoring guards and thresholds in seconds, without re-running OCR.

A Python port of crates/mxsort-core/src/plate.rs (scoring + decision), of the escalation
rule in run.rs and of the verdict rule of `mxsort eval`, driven by two hit dumps:

    export MXSORT_MODELS=$PWD/models
    ./target/release/mxsort analyze --json --threads 6 --no-escalate --limit-side 960  test-data/raw/*.jpg > bench/out/hits_960.json
    ./target/release/mxsort analyze --json --threads 6 --no-escalate --limit-side 1600 test-data/raw/*.jpg > bench/out/hits_1600.json
    ./target/release/mxsort eval --labels test-data/labels.json --raw test-data/raw --json > bench/out/eval_ref.json

    python3 bench/offline_eval.py --validate bench/out/eval_ref.json      # must print 0 mismatches
    python3 bench/offline_eval.py --curve                                 # threshold curve
    python3 bench/offline_eval.py --guards '{"single_digit_factor": 0.3}' # try a variant

The port must stay in step with plate.rs: after any change there, re-dump and re-validate
before trusting a sweep. Round 2 (2026-09) validated with 0 mismatches on 360 photos.
"""
import argparse
import json
import math
import os

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# ---- constants mirrored from plate.rs ----
CONFUSABLE_FACTOR = 0.85
START_LIST_EXACT = 1.3
START_LIST_NEAR = 0.8
START_LIST_MISS = 0.2
START_LIST_ADOPT_MAX_CONF = 0.9
SCORE_CAP = 1.5
REFERENCE_TEXT_HEIGHT = 0.03
LONG_LINE_TOKENS = 3
LONG_LINE_FACTOR = 0.5
ROTATED_BOX_ASPECT = 1.5
LOW_CONF, LOW_CONF_FACTOR = 0.8, 0.4
MID_CONF, MID_CONF_FACTOR = 0.9, 0.7
MAX_TEXT_HEIGHT = 0.14
SINGLE_DIGIT_FACTOR = 0.4
EDGE_MARGIN, EDGE_FACTOR = 0.02, 0.5
COLUMN_MIN_HITS = 3
CONFLICT_MIN_SCORE = 0.33   # fixed, not scaled by the threshold
DEMOTED_FACTOR = 0.05       # banner-height text and number columns: kept for review, never sorted
# det.rs
MAX_UPSCALE = 2.5
MAX_DET_PIXELS = 4.0e6

# Guard knobs (defaults = plate.rs). Override with --guards to test variants.
DEFAULT_GUARDS = dict(
    low_conf=LOW_CONF, low_conf_factor=LOW_CONF_FACTOR, mid_conf=MID_CONF, mid_conf_factor=MID_CONF_FACTOR,
    max_text_height=MAX_TEXT_HEIGHT, single_digit_factor=SINGLE_DIGIT_FACTOR, single_digit_min_hits=2,
    edge_margin=EDGE_MARGIN, edge_factor=EDGE_FACTOR, column_min_hits=COLUMN_MIN_HITS,
    reject_zero=True, conflict_rule=True, conflict_min_score=CONFLICT_MIN_SCORE, demoted_factor=DEMOTED_FACTOR,
)


def threshold_for_strictness(strictness):
    s = min(strictness, 100) / 100.0
    if s <= 0.6:
        return 0.50 + (0.66 - 0.50) * (s / 0.6)
    return 0.66 + (1.12 - 0.66) * ((s - 0.6) / 0.4)


def is_plate_pattern(s):
    if not s or len(s) > 4:
        return False
    digits = 0
    for c in s:
        if c.isascii() and c.isdigit():
            digits += 1
        else:
            break
    if digits == 0 or digits > 3:
        return False
    rest = len(s) - digits
    return rest == 0 or (rest == 1 and s[digits].isascii() and s[digits].isupper())


def strip_leading_zeros(s):
    digits = 0
    for c in s:
        if c.isascii() and c.isdigit():
            digits += 1
        else:
            break
    num, suffix = s[:digits], s[digits:]
    t = num.lstrip('0') or '0'
    return t + suffix


def parse_number_token(t):
    t = t.strip()
    if not t or len(t) > 4:
        return None
    up = t.upper()
    return strip_leading_zeros(up) if is_plate_pattern(up) else None


def normalize_set(numbers):
    return sorted({x for x in (parse_number_token(n) for n in numbers) if x is not None})


def is_single_edit(a, b):
    if a == b:
        return False
    if len(a) == len(b):
        return sum(1 for x, y in zip(a, b) if x != y) == 1
    if abs(len(a) - len(b)) == 1:
        short, long_ = (a, b) if len(a) < len(b) else (b, a)
        i = 0
        while i < len(short) and short[i] == long_[i]:
            i += 1
        return short[i:] == long_[i + 1:]
    return False


CONF_MAP = {'O': '0', 'Q': '0', 'D': '0', 'I': '1', 'L': '1', '|': '1', 'Z': '2', 'S': '5', 'B': '8', 'G': '6', 'T': '7'}


def confusable(c):
    if c in CONF_MAP:
        return CONF_MAP[c]
    return c if (c.isascii() and c.isdigit()) else None


def punctuation_bound(token):
    if any(c in ':$€£%()' for c in token):
        return True
    chars = list(token)
    for i in range(1, max(len(chars) - 1, 0)):
        if chars[i] in '.,-/' and chars[i - 1].isascii() and chars[i - 1].isalnum() and chars[i + 1].isascii() and chars[i + 1].isalnum():
            return True
    return False


def normalize_token(token, allow_letters=False, digits_only_confusables=True):
    """(number, factor) or None - as plate.rs normalize_token_opts"""
    if punctuation_bound(token):
        return None
    cleaned = ''.join(c.upper() for c in token if (c.isascii() and c.isalnum()) or c == '|')
    if not cleaned or len(cleaned) > 4:
        return None
    has_letter = any(not (c.isascii() and c.isdigit()) for c in cleaned)
    if is_plate_pattern(cleaned) and (not has_letter or allow_letters):
        return strip_leading_zeros(cleaned), 1.0
    if not any(c.isascii() and c.isdigit() for c in cleaned):
        return None
    if not digits_only_confusables and allow_letters and cleaned[-1].isalpha():
        head, tail = cleaned[:-1], cleaned[-1:]
    else:
        head, tail = cleaned, ''
    mapped = []
    for c in head:
        m = confusable(c)
        if m is None:
            return None
        mapped.append(m)
    mapped = ''.join(mapped)
    if not mapped or len(mapped) > 3:
        return None
    return strip_leading_zeros(mapped + tail), CONFUSABLE_FACTOR


def split_tokens(text):
    out, cur = [], ''
    for c in text:
        if c.isspace() or c in '#№':
            if cur:
                out.append(cur)
            cur = ''
        else:
            cur += c
    if cur:
        out.append(cur)
    return out


def dist(a, b):
    return math.hypot(a[0] - b[0], a[1] - b[1])


def text_height(q, chars):
    vertical = (dist(q[0], q[3]) + dist(q[1], q[2])) / 2.0
    horizontal = (dist(q[0], q[1]) + dist(q[3], q[2])) / 2.0
    return horizontal if (chars >= 2 and vertical >= ROTATED_BOX_ASPECT * horizontal) else vertical


def size_factor(h, img_h):
    return 1.0 if img_h == 0 else min(max(h / img_h / REFERENCE_TEXT_HEIGHT, 0.2), 1.5)


def position_factor(c, w, h):
    if w == 0 or h == 0:
        return 1.0
    half_diag = math.hypot(w, h) / 2.0
    return min(max(1.0 - 0.5 * (math.hypot(c[0] - w / 2.0, c[1] - h / 2.0) / half_diag), 0.5), 1.0)


def confidence_factor(conf, g):
    if conf < g['low_conf']:
        return g['low_conf_factor']
    if conf < g['mid_conf']:
        return g['mid_conf_factor']
    return 1.0


def edge_factor(q, w, h, g):
    if w == 0 or h == 0:
        return 1.0
    mx, my = g['edge_margin'] * w, g['edge_margin'] * h
    return g['edge_factor'] if any(p[0] < mx or p[1] < my or p[0] > w - mx or p[1] > h - my for p in q) else 1.0


def stacked_numeric_hits(hits, g):
    geo = []
    for hh in hits:
        if not any(c.isdigit() for c in hh['text']):
            geo.append(None)
            continue
        chars = max(1, sum(1 for c in hh['text'] if c.isascii() and c.isalnum()))
        q = hh['quad']
        geo.append((min(p[0] for p in q), min(p[1] for p in q), text_height(q, chars)))
    stacked = [False] * len(hits)
    for i, gi in enumerate(geo):
        if gi is None:
            continue
        l, t, h = gi
        col = [i]
        for j, gj in enumerate(geo):
            if j == i or gj is None:
                continue
            l2, t2, h2 = gj
            dt = abs(t - t2)
            if abs(l - l2) <= 0.5 * h and abs(h - h2) <= 0.25 * h and 0.5 * h <= dt <= 4.0 * h:
                col.append(j)
        if len(col) >= g['column_min_hits']:
            for j in col:
                stacked[j] = True
    return stacked


class StartList:
    def __init__(self, numbers):
        self.members = normalize_set(numbers)
        self.set = set(self.members)

    def __len__(self):
        return len(self.members)

    def contains(self, n):
        return n in self.set

    def unique_neighbor(self, n):
        found = None
        for m in self.members:
            if is_single_edit(n, m):
                if found is not None:
                    return None
                found = m
        return found



def apply_start_list(number, lst, strong, g):
    if lst is None or len(lst) == 0:
        return number, 1.0
    if lst.contains(number):
        return number, START_LIST_EXACT
    if not strong:
        m = lst.unique_neighbor(number)
        return (m, START_LIST_NEAR) if m is not None else (number, START_LIST_MISS)
    return number, START_LIST_MISS  # a strong off-list read is what it says: review


def analyze(hits, img_w, img_h, threshold, multi_threshold, start_list=None, guards=None, allow_letters=False):
    """plate::analyze. Returns dict(candidates, numbers, status, top)."""
    g = dict(DEFAULT_GUARDS)
    if guards:
        g.update(guards)
    stacked = stacked_numeric_hits(hits, g)
    zero_allowed = start_list is not None and start_list.contains('0')
    agg = {}
    for i, hit in enumerate(hits):
        text = hit['text']
        chars = sum(1 for c in text if c.isascii() and c.isalnum())
        q = hit['quad']
        height = text_height(q, chars)
        banner = img_h > 0 and height / img_h > g['max_text_height']
        demotion = g['demoted_factor'] if (stacked[i] or banner) else 1.0
        cx = sum(p[0] for p in q) / 4.0
        cy = sum(p[1] for p in q) / 4.0
        geom = size_factor(height, img_h) * position_factor((cx, cy), img_w, img_h)
        guard_factor = confidence_factor(hit['conf'], g) * edge_factor(q, img_w, img_h, g) * demotion
        tokens = split_tokens(text)
        line_factor = LONG_LINE_FACTOR if len(tokens) >= LONG_LINE_TOKENS else 1.0
        in_hit = {}  # number -> (score, raw, single_read)
        for tok in tokens:
            r = normalize_token(tok, allow_letters, True)
            if r is None:
                continue
            number, factor = r
            if number == '0' and g['reject_zero'] and not zero_allowed:
                continue
            single_read = sum(1 for c in number if c.isdigit()) == 1
            strong = factor >= 1.0 and hit['conf'] >= START_LIST_ADOPT_MAX_CONF
            number, list_factor = apply_start_list(number, start_list, strong, g)
            raw = hit['conf'] * factor * geom * line_factor * list_factor
            score = raw * guard_factor
            if number not in in_hit or score > in_hit[number][0]:
                in_hit[number] = (score, raw, single_read)
        for number, (score, raw, single_read) in in_hit.items():
            a = agg.setdefault(number, dict(sum=0.0, raw=0.0, best=-1.0, best_hit=i, hs=[], single=0, full=0))
            a['sum'] += score
            a['raw'] += raw
            a['hs'].append((i, score))
            if single_read:
                a['single'] += 1
            if demotion >= 1.0:
                a['full'] += 1   # a demoted box (column / banner) does not corroborate
            if score > a['best']:
                a['best'], a['best_hit'] = score, i
    cands = []
    for number, a in agg.items():
        s = min(a['sum'], SCORE_CAP)
        ndigits = sum(1 for c in number if c.isdigit())
        if a['full'] < g['single_digit_min_hits'] and (ndigits == 1 or a['single'] == len(a['hs'])):
            s *= g['single_digit_factor']
        cands.append(dict(number=number, score=s, raw_score=min(a['raw'], SCORE_CAP), hits=[h for h, _ in a['hs']], hs=a['hs'], best_hit=a['best_hit'], ndigits=ndigits))
    cands.sort(key=lambda c: (-c['score'], c['number']))
    res = dict(candidates=cands, numbers=[], status='unknown', top=cands[0]['score'] if cands else 0.0)
    if not cands or cands[0]['score'] < threshold:
        return res
    best = cands[0]
    best_hits = set(best['hits'])
    if g['conflict_rule']:
        floor = g['conflict_min_score']
        if any(c['score'] >= floor and c['number'] != best['number'] and best['number'] in c['number'] for c in cands[1:]):
            return res
    numbers = [best['number']]
    for c in cands[1:]:
        if c['score'] < multi_threshold:
            break
        exclusive = min(sum(s for h, s in c['hs'] if h not in best_hits), SCORE_CAP)
        if exclusive < multi_threshold:
            continue
        if g['conflict_rule'] and c['number'] in best['number']:
            continue
        numbers.append(c['number'])
    res['numbers'] = numbers
    res['status'] = 'multi' if len(numbers) > 1 else 'sorted'
    return res


def round32(v):
    return max(round(math.trunc(v) / 32.0) * 32, 32)  # Python round = ties-to-even, like Rust round_ties_even


def network_input_size(w, h, limit):
    ratio = min(limit / min(w, h), MAX_UPSCALE)
    area = w * h * ratio * ratio
    if area > MAX_DET_PIXELS:
        ratio *= math.sqrt(MAX_DET_PIXELS / area)
    return round32(w * ratio), round32(h * ratio)


def load_dump(path):
    return {os.path.basename(e['file']): e for e in json.load(open(path))}


def simulate(file, dumps, sides, threshold, multi_threshold, start_list, guards, escalate=True, allow_letters=False):
    """run.rs process_photo_inner: first pass; escalate when unknown (but not when the
    unknown is a veto: top candidate already at the threshold) and the size differs."""
    e1 = dumps[sides[0]][file]
    w, h = e1['width'], e1['height']
    a1 = analyze(e1['hits'], w, h, threshold, multi_threshold, start_list, guards, allow_letters)
    vetoed = a1['status'] == 'unknown' and a1['top'] >= threshold
    if a1['status'] == 'unknown' and not vetoed and escalate and len(sides) > 1 and sides[1] > sides[0]:
        if network_input_size(w, h, sides[0]) != network_input_size(w, h, sides[1]):
            e2 = dumps[sides[1]][file]
            a2 = analyze(e2['hits'], w, h, threshold, multi_threshold, start_list, guards, allow_letters)
            if a2['status'] != 'unknown' or a2['top'] > a1['top']:
                a2['escalated'] = True
                return a2
    return a1


def strip_letters(numbers, allow_letters):
    if allow_letters:
        return sorted(set(numbers))
    return sorted({n.rstrip('ABCDEFGHIJKLMNOPQRSTUVWXYZ') for n in numbers})


def evaluate(labels, dumps, sides=(960, 1600), threshold=None, strictness=60, guards=None, start_list_mode=None, escalate=True, allow_letters=False):
    """The verdict rule of `mxsort eval` (round 2: unsure + letter-tolerant truth)."""
    thr = threshold if threshold is not None else threshold_for_strictness(strictness)
    mt = thr + 0.1
    sl = None
    if start_list_mode == 'auto':
        allnums = []
        for l in labels:
            allnums += l['numbers'] + l['uncertain_numbers']
        sl = StartList(allnums)
    elif start_list_mode:
        sl = StartList(start_list_mode.split())
    R = dict(pos=0, neg=0, correct=0, wrong=0, unknown=0, neg_correct=0, neg_wrong=0, unsure=0, escalated=0, threshold=thr, cases=[])
    for l in labels:
        f = l['file']
        if f not in dumps[sides[0]]:
            continue
        a = simulate(f, dumps, list(sides), thr, mt, sl, guards, escalate, allow_letters)
        if a.get('escalated'):
            R['escalated'] += 1
        truth = strip_letters(normalize_set(l['numbers']), allow_letters)
        unc = strip_letters(normalize_set(l['uncertain_numbers']), allow_letters)
        allowed = set(truth) | set(unc)
        pred = a['numbers']
        if not truth:
            R['neg'] += 1
            if not pred:
                R['neg_correct'] += 1
                v = 'correct'
            elif unc and all(p in allowed for p in pred):
                R['unsure'] += 1
                v = 'unsure'
            else:
                R['neg_wrong'] += 1
                v = 'wrong'
        else:
            R['pos'] += 1
            if not pred:
                R['unknown'] += 1
                v = 'unknown'
            elif all(p in allowed for p in pred) and any(p in truth for p in pred):
                R['correct'] += 1
                v = 'correct'
            elif all(p in allowed for p in pred):
                R['unsure'] += 1
                v = 'unsure'
            else:
                R['wrong'] += 1
                v = 'wrong'
        R['cases'].append(dict(file=f, verdict=v, pred=pred, truth=truth, unc=unc, top=a['top'], readable=l.get('plate_readable')))
    n = max(R['pos'] + R['neg'], 1)
    R['all_wrong_pct'] = 100.0 * (R['wrong'] + R['neg_wrong']) / n
    R['all_correct_pct'] = 100.0 * (R['correct'] + R['neg_correct']) / n
    R['pos_correct_pct'] = 100.0 * R['correct'] / max(R['pos'], 1)
    return R


def fmt(R):
    return (f"pos C/W/U {R['correct']}/{R['wrong']}/{R['unknown']} of {R['pos']} | neg C/W {R['neg_correct']}/{R['neg_wrong']} unsure {R['unsure']}"
            f" | ALL correct {R['all_correct_pct']:.1f}% wrong {R['all_wrong_pct']:.2f}% | thr {R['threshold']:.3f} esc {R['escalated']}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--labels', default=f'{REPO}/test-data/labels.json')
    ap.add_argument('--dump960', default=f'{REPO}/bench/out/hits_960.json')
    ap.add_argument('--dump1600', default=f'{REPO}/bench/out/hits_1600.json')
    ap.add_argument('--validate', help='mxsort eval --json output to compare verdicts against')
    ap.add_argument('--strictness', type=int, default=60)
    ap.add_argument('--threshold', type=float)
    ap.add_argument('--start-list', default=None, help="'auto' or a space separated list")
    ap.add_argument('--guards', default='{}', help='JSON object overriding DEFAULT_GUARDS')
    ap.add_argument('--no-escalate', action='store_true')
    ap.add_argument('--allow-letters', action='store_true')
    ap.add_argument('--curve', action='store_true', help='threshold curve 0.46..1.44')
    ap.add_argument('--list-wrong', action='store_true')
    a = ap.parse_args()
    labels = json.load(open(a.labels))
    dumps = {960: load_dump(a.dump960), 1600: load_dump(a.dump1600)}
    guards = json.loads(a.guards)
    common = dict(guards=guards, start_list_mode=a.start_list, escalate=not a.no_escalate, allow_letters=a.allow_letters)
    if a.curve:
        print('thr   posC posW posU negW unsure  ALLwrong%  ALLcorrect%  esc')
        for i in range(50):
            t = round(0.46 + 0.02 * i, 2)
            R = evaluate(labels, dumps, threshold=t, **common)
            print(f"{t:.2f}  {R['correct']:4d} {R['wrong']:4d} {R['unknown']:4d} {R['neg_wrong']:4d} {R['unsure']:5d}   {R['all_wrong_pct']:6.2f}     {R['all_correct_pct']:6.1f}   {R['escalated']}")
        return
    R = evaluate(labels, dumps, threshold=a.threshold, strictness=a.strictness, **common)
    print(fmt(R))
    if a.list_wrong:
        for c in R['cases']:
            if c['verdict'] == 'wrong':
                print(f"  W {c['file']:48s} pred {c['pred']} truth {c['truth']} unc {c['unc']} {c['readable']} top {c['top']:.2f}")
    if a.validate:
        ref = json.load(open(a.validate))
        refv = {c['file']: ('wrong', c['predicted']) for c in ref['wrong_cases']}
        refv.update({c['file']: ('unknown', c['predicted']) for c in ref['unknown_cases']})
        refv.update({c['file']: ('unsure', c['predicted']) for c in ref.get('unsure_cases', [])})
        mism = 0
        for c in R['cases']:
            rv = refv.get(c['file'], ('correct', None))
            if rv[0] != c['verdict'] or (rv[1] is not None and sorted(rv[1]) != sorted(c['pred'])):
                mism += 1
                print('MISMATCH', c['file'], 'offline', c['verdict'], c['pred'], 'rust', rv)
        print(f"validation: {mism} mismatches; rust C/W/U {ref['correct']}/{ref['wrong']}/{ref['unknown']} negC/W/unsure {ref['negatives_correct']}/{ref['negatives_wrong']}/{ref.get('negatives_unsure')}")


if __name__ == '__main__':
    main()
