"""Genera las tablas de codificación que incrusta el motor (tablas públicas de Adobe/Unicode)."""
from fontTools.cffLib import cffStandardStrings, cffIExpertStrings, cffExpertSubsetStrings
from fontTools.encodings.StandardEncoding import StandardEncoding
from fontTools import agl
from fontTools.ttLib.standardGlyphOrder import standardGlyphOrder
import sys, re, os
here = os.path.dirname(os.path.abspath(__file__))
def uni2name():
    r = {}
    for n, u in agl.AGL2UV.items():
        if u not in r or len(n) < len(r[u]) and not re.match(r'^(afii|SF|H\d)', n): r[u] = n
    std = set(cffStandardStrings) | set(standardGlyphOrder)
    for n in std:
        if n in agl.AGL2UV: r[agl.AGL2UV[n]] = n
    r[0xa0] = 'space'; r[0xad] = 'hyphen'; r[0x3a9]='Omega'; r[0x394]='Delta'; r[0xb5]='mu'; r[0x3bc]='mu'
    return r
U = uni2name()
def enc(codec):
    v = []
    for i in range(256):
        try: c = ord(bytes([i]).decode(codec))
        except UnicodeDecodeError: c = 0
        v.append(U.get(c, '') if i >= 32 and i != 127 else '')
    return v
win = enc('cp1252')
for i in range(128, 160):
    if not win[i]: win[i] = 'bullet'
win[127] = 'bullet'
mac = enc('mac_roman'); mac[0xdb] = 'currency'; mac[0xca] = 'space'
std = ['' if g == '.notdef' else g for g in StandardEncoding]
from reportlab.pdfbase._fontdata import encodings
sym = [x or '' for x in encodings['SymbolEncoding']]; zapf = [x or '' for x in encodings['ZapfDingbatsEncoding']]
L = {n: u[0] for n, u in agl.LEGACY_AGL2UV.items() if len(u) == 1}
L.update(agl.AGL2UV)
L = {n: u for n, u in L.items() if not 0xf600 <= u < 0xf900}
with open(here + '/enc.txt', 'w') as f:
    for t in (std, win, mac, cffStandardStrings, cffIExpertStrings, cffExpertSubsetStrings, standardGlyphOrder, sym, zapf):
        f.write(' '.join(x or '-' for x in t) + '\n')
    f.write(' '.join(f'{n} {u:x}' for n, u in sorted(L.items(), key=lambda x: x[0].encode())) + '\n')
