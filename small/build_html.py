import runpy, io, contextlib, html
with contextlib.redirect_stdout(io.StringIO()):
    g = runpy.run_path('tree2.py')
ch, col, W, H = g['ch'], g['col'], g['W'], g['H']
ANSI = g['ANSI']

def xterm(n):
    if n < 16:
        base=[(0,0,0),(205,0,0),(0,205,0),(205,205,0),(0,0,238),(205,0,205),(0,205,205),(229,229,229),(127,127,127),(255,0,0),(0,255,0),(255,255,0),(92,92,255),(255,0,255),(0,255,255),(255,255,255)]
        r,g_,b = base[n]
    elif n < 232:
        n-=16; lv=[0,95,135,175,215,255]
        r,g_,b = lv[n//36], lv[(n//6)%6], lv[n%6]
    else:
        v=8+10*(n-232); r=g_=b=v
    return '#%02x%02x%02x'%(r,g_,b)

css=[]
for k,v in ANSI.items():
    n=int(v.split(';')[-1]); bold = v.startswith('1;')
    css.append(f".{k}{{color:{xterm(n)}{';font-weight:700' if bold else ''}}}")
LIGHTS={'lR','lY','lB','lG','spark','flake'}
rows=[]; tw=0
for y in range(H):
    out=[]; x=0
    while x<W:
        c=ch[y][x]; k=col[y][x] if c!=' ' else ''
        if k in LIGHTS:
            tw+=1
            out.append(f'<i class="{k} t{tw%5}">{html.escape(c)}</i>'); x+=1; continue
        j=x; s=''
        while j<W and ((col[y][j] if ch[y][j]!=' ' else '')==k) and (k not in LIGHTS):
            s+=ch[y][j]; j+=1
        out.append(f'<i class="{k}">{html.escape(s)}</i>' if k else html.escape(s)); x=j
    rows.append(''.join(out).rstrip())
while rows and not rows[-1].strip(): rows.pop()
tree='\n'.join(rows)

page=f'''<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>ASCII Christmas tree</title>
<meta name="claude:search" content="A Christmas tree drawn entirely from text characters, shaded to look three-dimensional with coloured baubles, tinsel, twinkling lights, a star and wrapped presents. Open it to look at the tree; a button pauses the twinkle. Also called ASCII art, text art or glyph art Christmas tree.">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:wght@600;700&family=JetBrains+Mono:wght@400;700&display=swap">
<style>
/* layout: one centred night-sky panel holding the tree, a short caption row beneath */
:root{{
  --bg:#080c1a; --panel:#0d1428; --ink:#e9edf7; --muted:#8c96b4; --gold:#f3c94f; --line:#1d2745;
  --display:"Bricolage Grotesque",system-ui,sans-serif; --mono:"JetBrains Mono",ui-monospace,Menlo,Consolas,monospace;
  color-scheme:dark;
}}
*{{box-sizing:border-box}}
html,body{{margin:0;background:var(--bg);color:var(--ink)}}
body{{font-family:var(--mono);min-height:100%;display:flex;flex-direction:column;align-items:center;gap:20px;padding:28px 16px 40px}}
header{{width:100%;max-width:760px;display:flex;flex-wrap:wrap;align-items:baseline;justify-content:space-between;gap:8px 24px}}
h1{{font:700 28px/1.1 var(--display);margin:0;text-wrap:balance;letter-spacing:-.01em}}
header p{{margin:0;color:var(--muted);font-size:13px}}
.stage{{background:radial-gradient(ellipse at 50% 0%,#14204a 0%,var(--panel) 55%,#070b17 100%);border:1px solid var(--line);border-radius:14px;padding:18px 12px 8px;max-width:100%;overflow-x:auto}}
pre{{margin:0;font:400 min(15px,calc((100vw - 64px)/42))/1.02 var(--mono);white-space:pre;letter-spacing:0}}
pre i{{font-style:normal}}
.bar{{display:flex;gap:12px;align-items:center;color:var(--muted);font-size:12px}}
button{{font:inherit;color:var(--ink);background:transparent;border:1px solid var(--line);border-radius:8px;padding:8px 14px;cursor:pointer}}
button:hover{{border-color:var(--gold);color:var(--gold)}}
button:focus-visible{{outline:2px solid var(--gold);outline-offset:2px}}
{chr(10).join(css)}
.lR,.lY,.lB,.lG,.spark,.flake{{animation:tw 2.6s ease-in-out infinite}}
.t0{{animation-delay:-.2s}}.t1{{animation-delay:-.7s}}.t2{{animation-delay:-1.2s}}.t3{{animation-delay:-1.7s}}.t4{{animation-delay:-2.2s}}
@keyframes tw{{0%,100%{{opacity:1}}50%{{opacity:.25}}}}
.paused *{{animation-play-state:paused!important}}
@media (prefers-reduced-motion:reduce){{.lR,.lY,.lB,.lG,.spark,.flake{{animation:none}}}}
</style>
</head>
<body>
<header>
  <h1>Christmas tree</h1>
  <p>{W}&times;{len(rows)} characters &middot; light from the upper left</p>
</header>
<div class="stage" id="stage"><pre aria-label="A shaded ASCII Christmas tree with baubles, tinsel, lights, a star and presents">{tree}</pre></div>
<div class="bar"><button id="tw" type="button" aria-pressed="false">Pause twinkle</button></div>
<script>
const s=document.getElementById('stage'),b=document.getElementById('tw');
b.addEventListener('click',()=>{{const p=s.classList.toggle('paused');b.textContent=p?'Resume twinkle':'Pause twinkle';b.setAttribute('aria-pressed',p)}});
</script>
</body>
</html>'''
open('tree.html','w').write(page)
print(len(page), 'bytes', len(rows), 'rows')
