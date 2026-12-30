# WCAG 2.2 contrast check for the palette in css/tokens.css, including hover, pressed and selected surfaces.
# Run: python3 contrast.py [--md]
import sys
def lum(h):
    h = h.lstrip('#'); r, g, b = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    f = lambda c: c / 12.92 if c <= .03928 else ((c + .055) / 1.055) ** 2.4
    return .2126 * f(r) + .7152 * f(g) + .0722 * f(b)
def cr(a, b):
    x, y = lum(a), lum(b); x, y = max(x, y), min(x, y); return (x + .05) / (y + .05)
def mix(a, b, p):  # p of b over a
    a = a.lstrip('#'); b = b.lstrip('#')
    return '#' + ''.join('%02x' % round(int(a[i:i + 2], 16) * (1 - p) + int(b[i:i + 2], 16) * p) for i in (0, 2, 4))
P = {
 'light': dict(ground='#eceff2', view='#ffffff', line='#d3d9df', ink='#1a2027', ink2='#4a5766', accent='#2d5686', onacc='#ffffff', ok='#276a41', warn='#7a5100', danger='#a52f35', ondanger='#ffffff', hover=.06, press=.10, sel=.10, s=['#1f3f66', '#4f86b8', '#6f7d8b', '#1f7a74']),
 'dark': dict(ground='#1d2227', view='#161a1e', line='#2b3239', ink='#e6e9ed', ink2='#a9b3bd', accent='#8aaad0', onacc='#0f151c', ok='#7bbd95', warn='#d2a85a', danger='#e38d8d', ondanger='#1a0c0d', hover=.07, press=.12, sel=.16, s=['#d3e0f0', '#8aaad0', '#5a7da6', '#c9b27a'])}
rows = []
for n, p in P.items():
    edge = mix(p['view'], p['ink2'], .75)
    for base in ('ground', 'view'):
        b0 = p[base]
        surf = {'rest': b0, 'hover': mix(b0, p['ink'], p['hover']), 'pressed': mix(b0, p['ink'], p['press']), 'selected': mix(b0, p['accent'], p['sel'])}
        for sn, sv in surf.items():
            for fn in ('ink', 'ink2', 'accent', 'ok', 'warn', 'danger'):
                rows.append((n, f'{fn} on {base} {sn}', p[fn], sv, cr(p[fn], sv), 4.5))
    rows += [(n, 'on-accent on accent (suggested button)', p['onacc'], p['accent'], cr(p['onacc'], p['accent']), 4.5),
             (n, 'on-danger on danger (destructive button)', p['ondanger'], p['danger'], cr(p['ondanger'], p['danger']), 4.5)]
    for bn in ('view', 'ground'):
        rows.append((n, f'edge (input border, switch track) on {bn}', edge, p[bn], cr(edge, p[bn]), 3.0))
        rows.append((n, f'accent focus ring on {bn}', p['accent'], p[bn], cr(p['accent'], p[bn]), 3.0))
    rows.append((n, 'switch thumb on accent track', p['onacc'], p['accent'], cr(p['onacc'], p['accent']), 3.0))
    for i, c in enumerate(p['s']):
        rows.append((n, f'chart series {i + 1} on view', c, p['view'], cr(c, p['view']), 3.0))
bad = [r for r in rows if r[4] < r[5]]
if '--md' in sys.argv:
    print('| Theme | Pair | Foreground | Background | Ratio | Needs | Result |\n|---|---|---|---|---|---|---|')
    for r in rows: print(f"| {r[0]} | {r[1]} | `{r[2]}` | `{r[3]}` | {r[4]:.2f} | {r[5]} | {'pass' if r[4] >= r[5] else 'FAIL'} |")
print(f'{len(rows)} pairs, {len(bad)} failures')
for r in bad: print('FAIL', r[0], r[1], f'{r[4]:.2f}', 'needs', r[5])
sys.exit(1 if bad else 0)
