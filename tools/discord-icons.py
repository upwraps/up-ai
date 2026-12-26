import re, sys, os
src = open(sys.argv[1]).read(); out = sys.argv[2]; os.makedirs(out, exist_ok=True)
starts = [(m.start(), m.group(1)) for m in re.finditer(r'([A-Z][A-Za-z0-9]*Icon):function\(', src)]
ATTRS = ['d','cx','cy','r','rx','ry','x','y','width','height','transform','points','opacity','fillRule','clipRule','strokeWidth','strokeLinecap','strokeLinejoin']
KEBAB = {'fillRule':'fill-rule','clipRule':'clip-rule','strokeWidth':'stroke-width','strokeLinecap':'stroke-linecap','strokeLinejoin':'stroke-linejoin'}
done = 0
for i,(pos,name) in enumerate(starts):
    body = src[pos:(starts[i+1][0] if i+1 < len(starts) else pos+20000)]
    body = body[:body.find('})}') + 3] if '})}' in body else body
    vb = re.search(r'viewBox:"([^"]+)"', body)
    if not vb: continue
    sec = re.search(r'secondaryColor:(\w+)=', body)
    secv = sec.group(1) if sec else None
    els = []
    for m in re.finditer(r'\("(path|circle|rect|ellipse|polygon|g)",\{(.*?)\}\)', body):
        tag, props = m.group(1), m.group(2)
        a = []
        for k in ATTRS:
            mm = re.search(r'(?:^|,)' + k + r':"([^"]*)"', props)
            if mm: a.append(f'{KEBAB.get(k,k)}="{mm.group(1)}"')
        fm = re.search(r'(?:^|,)fill:([^,]+(?:\?[^,:]+:[^,]+)?)', props)
        sm = re.search(r'(?:^|,)stroke:([^,]+(?:\?[^,:]+:[^,]+)?)', props)
        def colour(expr):
            if expr is None: return None
            if secv and re.search(r'\b' + secv + r'\b', expr): return 'none'
            if '"none"' in expr: return 'none'
            return 'white'
        f = colour(fm.group(1) if fm else None)
        st = colour(sm.group(1) if sm else None)
        if f: a.insert(0, f'fill="{f}"')
        elif tag != 'g': a.insert(0, 'fill="white"' if not st else 'fill="none"')
        if st and st != 'none': a.append(f'stroke="{st}"')
        if tag == 'g': continue
        els.append(f'<{tag} ' + ' '.join(a) + '/>')
    if not els: continue
    open(os.path.join(out, name + '.svg'), 'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb.group(1)}">' + ''.join(els) + '</svg>')
    done += 1
print(done)
