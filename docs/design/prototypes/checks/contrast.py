# WCAG 2.2 contrast check for the palette in css/tokens.css. Run: python3 contrast.py
def lum(h):
    h=h.lstrip('#'); r,g,b=[int(h[i:i+2],16)/255 for i in (0,2,4)]
    f=lambda c: c/12.92 if c<=.03928 else ((c+.055)/1.055)**2.4
    return .2126*f(r)+.7152*f(g)+.0722*f(b)
def cr(a,b):
    x,y=lum(a),lum(b); x,y=max(x,y),min(x,y); return (x+.05)/(y+.05)
def mix(a,b,p):  # a with p of b
    a=a.lstrip('#');b=b.lstrip('#')
    return '#'+''.join('%02x'%round(int(a[i:i+2],16)*(1-p)+int(b[i:i+2],16)*p) for i in (0,2,4))
P={'light':dict(ground='#eceff2',view='#ffffff',line='#d3d9df',ink='#1a2027',ink2='#536070',accent='#2d5686',onacc='#ffffff',ok='#2c7548',warn='#8a5a00',danger='#b0343a',ondanger='#ffffff'),
'dark':dict(ground='#1d2227',view='#161a1e',line='#2b3239',ink='#e6e9ed',ink2='#9aa5b0',accent='#8aaad0',onacc='#0f151c',ok='#7bbd95',warn='#d2a85a',danger='#e38d8d',ondanger='#1a0c0d')}
rows=[]
for n,p in P.items():
    bar=mix(p['ground'],p['ink'],.06 if n=='light' else .10)
    well=mix(p['view'],p['ink'],.04 if n=='light' else .05)
    sel=mix(p['ground'],p['accent'],.13 if n=='light' else .2)
    pairs=[('ink on view',p['ink'],p['view'],4.5),('ink on ground',p['ink'],p['ground'],4.5),('ink on bar',p['ink'],bar,4.5),('ink-2 on view',p['ink2'],p['view'],4.5),('ink-2 on ground',p['ink2'],p['ground'],4.5),('ink-2 on bar',p['ink2'],bar,4.5),('ink-2 on well',p['ink2'],well,4.5),
    ('accent text on view',p['accent'],p['view'],4.5),('accent text on ground',p['accent'],p['ground'],4.5),('on-accent on accent (button)',p['onacc'],p['accent'],4.5),('ink on selected row (ground+accent)',p['ink'],sel,4.5),
    ('ok on view',p['ok'],p['view'],4.5),('warn on view',p['warn'],p['view'],4.5),('danger on view',p['danger'],p['view'],4.5),('on-danger on danger',p['ondanger'],p['danger'],4.5),
    ('line on view (UI boundary)',p['line'],p['view'],1.5),('accent focus ring on view',p['accent'],p['view'],3.0),('accent focus ring on ground',p['accent'],p['ground'],3.0)]
    for name,a,b,need in pairs: rows.append((n,name,a,b,cr(a,b),need))
for r in rows: print(f"{r[0]:5} {r[1]:38} {r[2]} / {r[3]}  {r[4]:5.2f}  need {r[5]}  {'OK' if r[4]>=r[5] else 'FAIL'}")
