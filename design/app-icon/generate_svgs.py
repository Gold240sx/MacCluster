import math
def squircle(cx=512, cy=512, half=412, n=5.0, pts=400):
    d=[]
    for i in range(pts):
        t=2*math.pi*i/pts
        c,s=math.cos(t),math.sin(t)
        x=cx+half*math.copysign(abs(c)**(2/n),c)
        y=cy+half*math.copysign(abs(s)**(2/n),s)
        d.append(f"{'M' if i==0 else 'L'}{x:.2f},{y:.2f}")
    return " ".join(d)+" Z"
SQ="M285,100 H739 C841,100 924,183 924,285 V739 C924,841 841,924 739,924 H285 C183,924 100,841 100,739 V285 C100,183 183,100 285,100 Z"
HEAD=f'''<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
<defs>
<filter id="shadow" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="12" stdDeviation="14" flood-color="#000" flood-opacity="0.35"/></filter>
<filter id="glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="10" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>
<filter id="soft" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="8" stdDeviation="10" flood-color="#000" flood-opacity="0.35"/></filter>
<clipPath id="clip"><path d="{SQ}"/></clipPath>
<linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0.22"/><stop offset="0.5" stop-color="#fff" stop-opacity="0"/></linearGradient>
'''
def wrap(defs, bg, body):
    return HEAD+defs+f'''</defs>
<g filter="url(#shadow)"><path d="{SQ}" fill="{bg}"/></g>
<g clip-path="url(#clip)">{body}<path d="{SQ}" fill="url(#sheen)"/></g>
<path d="{SQ}" fill="none" stroke="#fff" stroke-opacity="0.18" stroke-width="3"/>
</svg>'''

# Concept A: Linked Macs — laptop handing work to a big display
A_defs='''<linearGradient id="bgA" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#3b4cca"/><stop offset="1" stop-color="#14185a"/></linearGradient>
<linearGradient id="scr" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e9eefc"/><stop offset="1" stop-color="#b9c4ef"/></linearGradient>
<linearGradient id="arc" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#5ff0ff"/><stop offset="1" stop-color="#9d7bff"/></linearGradient>
'''
A_body='''
<rect x="100" y="100" width="824" height="824" fill="url(#bgA)"/>
<g transform="translate(14,62)">
<g filter="url(#soft)">
 <!-- iMac-ish display -->
 <rect x="430" y="280" width="390" height="290" rx="26" fill="#f4f6fd"/>
 <rect x="452" y="302" width="346" height="222" rx="10" fill="#1d2475"/>
 <rect x="600" y="570" width="50" height="70" fill="#cfd6f2"/>
 <path d="M560 640 h130 l14 22 h-158 z" fill="#e4e8f8"/>
 <!-- laptop -->
 <rect x="200" y="470" width="230" height="150" rx="16" fill="#f4f6fd"/>
 <rect x="214" y="484" width="202" height="122" rx="6" fill="#1d2475"/>
 <path d="M175 620 h280 l-18 26 h-244 z" fill="#e4e8f8"/>
</g>
<!-- workload bars on the big screen -->
<g fill="#5ff0ff"><rect x="480" y="340" width="200" height="22" rx="11"/><rect x="480" y="384" width="270" height="22" rx="11" opacity=".8"/><rect x="480" y="428" width="150" height="22" rx="11" opacity=".6"/><rect x="480" y="472" width="230" height="22" rx="11" opacity=".45"/></g>
<!-- small load on laptop -->
<g fill="#9d7bff"><rect x="236" y="510" width="90" height="14" rx="7"/><rect x="236" y="540" width="60" height="14" rx="7" opacity=".7"/></g>
<!-- offload arc -->
<g filter="url(#glow)">
<path d="M315 455 C 330 260, 420 200, 520 255" fill="none" stroke="url(#arc)" stroke-width="20" stroke-linecap="round"/>
<path d="M500 225 L548 266 L490 284 Z" fill="#9d7bff"/>
</g>
</g>
'''

# Concept B: Cluster — linked nodes forming an M-ish constellation in a hex
B_defs='''<radialGradient id="bgB" cx="0.5" cy="0.35" r="0.8"><stop offset="0" stop-color="#2c3340"/><stop offset="1" stop-color="#0c0f14"/></radialGradient>
<radialGradient id="node" cx="0.4" cy="0.35" r="0.7"><stop offset="0" stop-color="#ffffff"/><stop offset="0.35" stop-color="#7ef3c8"/><stop offset="1" stop-color="#11a77a"/></radialGradient>
<radialGradient id="hub" cx="0.4" cy="0.35" r="0.7"><stop offset="0" stop-color="#ffffff"/><stop offset="0.35" stop-color="#ffd36e"/><stop offset="1" stop-color="#f08a1c"/></radialGradient>
'''
pts=[(512,512)]
R=250
for k in range(6):
    a=math.radians(-90+60*k)
    pts.append((512+R*math.cos(a),512+R*math.sin(a)))
def Bbody(LW,LW2,MW,GO):
  lines=""
  for p in pts[1:]:
      lines+=f'<line x1="512" y1="512" x2="{p[0]:.1f}" y2="{p[1]:.1f}" stroke="#7ef3c8" stroke-opacity=".8" stroke-width="{LW}" stroke-linecap="round"/>'
  for i in range(1,7):
      p,q=pts[i],pts[1+i%6]
      lines+=f'<line x1="{p[0]:.1f}" y1="{p[1]:.1f}" x2="{q[0]:.1f}" y2="{q[1]:.1f}" stroke="#7ef3c8" stroke-opacity=".4" stroke-width="{LW2}" stroke-linecap="round"/>'
  nodes="".join(f'<circle cx="{p[0]:.1f}" cy="{p[1]:.1f}" r="62" fill="url(#node)"/>' for p in pts[1:])
  return f'''<rect x="100" y="100" width="824" height="824" fill="url(#bgB)"/>
<g opacity="{GO}" stroke="#fff" stroke-width="2">{"".join(f'<line x1="{x}" y1="100" x2="{x}" y2="924"/>' for x in range(140,924,56))}{"".join(f'<line x1="100" y1="{y}" x2="924" y2="{y}"/>' for y in range(140,924,56))}</g>
<g filter="url(#glow)">{lines}</g>
<g filter="url(#soft)">{nodes}<circle cx="512" cy="512" r="104" fill="url(#hub)"/></g>
<path d="M465 552 V474 L512 516 L559 474 V552" fill="none" stroke="#5a2b00" stroke-width="{MW}" stroke-linecap="round" stroke-linejoin="round" opacity=".85"/>
'''
B_body=Bbody(18,12,18,.08)
B_small=Bbody(30,22,26,0)

# Concept C: Stacked compute slabs with a job block lifting off to another stack
C_defs='''<linearGradient id="bgC" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ff7a59"/><stop offset="1" stop-color="#b8186a"/></linearGradient>
<linearGradient id="slab" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#e7e3f0"/></linearGradient>
<linearGradient id="slabSide" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#c9c1dc"/><stop offset="1" stop-color="#9c90b8"/></linearGradient>
'''
def slab(x,y,w,h=44,d=26):
    return f'<g><rect x="{x}" y="{y+d}" width="{w}" height="{h}" rx="16" fill="url(#slabSide)"/><rect x="{x}" y="{y}" width="{w}" height="{h}" rx="16" fill="url(#slab)"/><circle cx="{x+w-34}" cy="{y+h/2}" r="8" fill="#22d39a"/></g>'
C_body=f'''<rect x="100" y="100" width="824" height="824" fill="url(#bgC)"/>
<g filter="url(#soft)">
{slab(190,640,280)}{slab(190,560,280)}
{slab(560,640,280)}{slab(560,560,280)}{slab(560,480,280)}{slab(560,400,280)}
</g>
<g filter="url(#glow)"><path d="M330 520 C 330 300, 520 220, 640 300" fill="none" stroke="#fff" stroke-width="18" stroke-linecap="round" stroke-dasharray="2 38"/></g>
<g filter="url(#soft)" transform="rotate(-8 700 250)"><rect x="610" y="205" width="180" height="90" rx="22" fill="#fff"/><path d="M648 232 l28 18 l-28 18 M700 270 h50" stroke="#b8186a" stroke-width="13" stroke-linecap="round" stroke-linejoin="round" fill="none"/></g>
'''
for name,(d,b) in {"A":(A_defs,A_body),"B":(B_defs,B_body),"C":(C_defs,C_body)}.items():
    bg={"A":"url(#bgA)","B":"url(#bgB)","C":"url(#bgC)"}[name]
    open(f"concept-{name}.svg","w").write(wrap(d,bg,b))

open("concept-B-small.svg","w").write(wrap(B_defs,"url(#bgB)",B_small))
