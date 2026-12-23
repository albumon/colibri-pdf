"""Pasa al motor PDF dañados a propósito y mutaciones al azar; ninguno debe acabar en señal, cuelgue ni memoria sin tope.
Uso: roturas.py binario_arena carpeta_de_trabajo [pdf_semilla ...]"""
import os, random, subprocess, sys, time, zlib
from multiprocessing.pool import ThreadPool

BIN, DIR, *SEM = sys.argv[1:]
os.makedirs(DIR, exist_ok=True)
C = {}


def pdf(o, raiz=1, cola=b"", xref=None):
    b = bytearray(b"%PDF-1.7\n"); off = {}
    for n in sorted(o): off[n] = len(b); b += b"%d 0 obj\n" % n + o[n] + b"\nendobj\n"
    x = len(b); m = max(o) + 1
    b += xref or b"xref\n0 %d\n0000000000 65535 f \n" % m + b"".join(b"%010d 00000 n \n" % off.get(i, 0) for i in range(1, m))
    return bytes(b + b"trailer<</Size %d/Root %d 0 R%s>>\nstartxref\n%d\n%%%%EOF" % (m, raiz, cola, x))


def fl(d, extra=b"", z=False):
    if z: d = zlib.compress(d); extra += b"/Filter/FlateDecode"
    return b"<<%s/Length %d>>stream\n" % (extra, len(d)) + d + b"\nendstream"


def pag(cont, res=b"", mas={}, caja=b"0 0 200 200", z=False, attr=b""):
    return pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", 2: b"<</Type/Pages/Kids[3 0 R]/Count 1>>", 3: b"<</Type/Page/Parent 2 0 R/MediaBox[%s]/Contents 4 0 R/Resources<<%s>>%s>>" % (caja, res, attr), 4: fl(cont, z=z), **mas})


FORM = b"/Type/XObject/Subtype/Form/BBox[0 0 200 200]/Resources<</XObject<<%s>>/Pattern<<%s>>>>"
C["vacio"] = b""; C["cabecera"] = b"%PDF-1.7\n%%EOF"; C["ruido"] = random.Random(1).randbytes(100000)
C["xref_bucle"] = pag(b"")[:-60].rsplit(b"trailer", 1)[0] + b"trailer<</Size 5/Root 1 0 R/Prev 9>>\nstartxref\n9\n%%EOF"
C["paginas_ciclo"] = pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", 2: b"<</Type/Pages/Kids[2 0 R 3 0 R]/Count 9>>", 3: b"<</Type/Pages/Kids[2 0 R]/Parent 3 0 R/Count 8>>"})
C["paginas_dos"] = pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", **{i: b"<</Type/Pages/Kids[%d 0 R %d 0 R]/Count %d>>" % (i + 1, i + 1, 2 ** min(60 - i, 62)) for i in range(2, 58)}, 58: b"<</Type/Page/MediaBox[0 0 9 9]>>"})
C["cuenta_enorme"] = pag(b"").replace(b"/Count 1", b"/Count 99999999999")
C["cuenta_negativa"] = pag(b"").replace(b"/Count 1", b"/Count -7")
C["padre_ciclo"] = pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", 2: b"<</Type/Pages/Kids[3 0 R]/Count 1/Parent 5 0 R>>", 3: b"<</Type/Page/Parent 5 0 R>>", 5: b"<</Parent 5 0 R>>"})
C["listas"] = pag(b"[" * 3_000_000); C["dics"] = pag(b"<<" * 2_000_000); C["listas_obj"] = pag(b"", res=b"[" * 500_000)
C["bomba"] = pag(b"0 0 1 rg 0 0 9 9 re f " + b" " * 900_000_000, z=True)
C["bomba_doble"] = pag(b"").replace(fl(b""), (lambda d: b"<</Filter[/FlateDecode/FlateDecode]/Length %d>>stream\n" % len(d) + d + b"\nendstream")(zlib.compress(zlib.compress(b"\0" * 1_000_000_000, 9), 9)))
C["pila_q"] = pag(b"q " * 5_000_000, z=True); C["forma_si"] = pag(b"/X Do", b"/XObject<</X 5 0 R>>", {5: fl(b"/X Do /X Do /X Do", FORM % (b"/X 5 0 R", b""))})
C["formas_dag"] = pag(b"/X Do", b"/XObject<</X 5 0 R>>", {i: fl(b"/X Do " * 10, FORM % (b"/X %d 0 R" % (i + 1), b"")) for i in range(5, 28)} | {28: fl(b"0 0 9 9 re f", FORM % (b"", b""))})
C["patron_si"] = pag(b"/Pattern cs /P scn 0 0 200 200 re f", b"/Pattern<</P 5 0 R>>", {5: fl(b"/Pattern cs /P scn 0 0 9 9 re f", b"/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 9 9]/XStep 9/YStep 9/Resources<</Pattern<</P 5 0 R>>>>")})
C["patrones_dag"] = pag(b"/Pattern cs /P scn 0 0 200 200 re f", b"/Pattern<</P 5 0 R>>", {i: fl(b"/Pattern cs /P scn 0 0 5 9 re f /Q scn 5 0 5 9 re f", b"/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 9 9]/XStep 9/YStep 9/Matrix[.9 .1 -.1 .9 0 0]/Resources<</Pattern<</P %d 0 R/Q %d 0 R>>>>" % (i + 1, i + 2)) for i in range(5, 80)})
C["paso_cero"] = pag(b"/Pattern cs /P scn 0 0 200 200 re f", b"/Pattern<</P 5 0 R>>", {5: fl(b"0 0 9 9 re f", b"/PatternType 1/PaintType 1/BBox[0 0 9 9]/XStep 0/YStep 1e-30/Resources<<>>")})
C["smask_ciclo"] = pag(b"/G gs 0 0 99 99 re f", b"/ExtGState<</G<</SMask<</S/Luminosity/G 5 0 R>>>>>>", {5: fl(b"/G gs 0 0 9 9 re f", b"/Subtype/Form/BBox[0 0 99 99]/Group<</S/Transparency>>/Resources<</ExtGState<</G<</SMask<</S/Luminosity/G 5 0 R>>>>>>>>")})
C["type3"] = pag(b"BT /F 20 Tf (aaaa) Tj ET", b"/Font<</F 5 0 R>>", {5: b"<</Type/Font/Subtype/Type3/FontBBox[0 0 9 9]/FontMatrix[1 0 0 1 0 0]/CharProcs<</a 6 0 R>>/Encoding<</Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[9]/Resources<</Font<</F 5 0 R>>>>>>", 6: fl(b"9 0 d0 BT /F 20 Tf (aaaaaaaa) Tj ET")})
C["imagen_enorme"] = pag(b"/I Do", b"/XObject<</I 5 0 R>>", {5: fl(b"x" * 99, b"/Subtype/Image/Width 2000000000/Height 2000000000/ColorSpace/DeviceRGB/BitsPerComponent 8")})
C["imagen_corta"] = pag(b"200 0 0 200 0 0 cm /I Do", b"/XObject<</I 5 0 R>>", {5: fl(b"x" * 99, b"/Subtype/Image/Width 30000/Height 30000/ColorSpace/DeviceRGB/BitsPerComponent 8", True)})
for f in ["DCTDecode", "JPXDecode", "JBIG2Decode", "CCITTFaxDecode", "LZWDecode", "RunLengthDecode", "ASCII85Decode"]:
    C["filtro_" + f] = pag(b"200 0 0 200 0 0 cm /I Do", b"/XObject<</I 5 0 R>>", {5: fl(random.Random(f).randbytes(5000), b"/Subtype/Image/Width 65000/Height 65000/ColorSpace/DeviceGray/BitsPerComponent 1/Filter/" + f.encode())})
C["jbig2_patrones"] = pag(b"200 0 0 200 0 0 cm /I Do", b"/XObject<</I 5 0 R>>", {5: fl(bytes([0, 0, 0, 0, 16, 0, 1, 0, 0, 0, 7, 0, 0, 1, 199, 255, 255, 255]), b"/Subtype/Image/Width 99/Height 99/ColorSpace/DeviceGray/BitsPerComponent 1/Filter/JBIG2Decode")})
C["numeros"] = pag(b"99999999999999999999999999999999 -9999999999999999999999 1e999 -.-.-5 re f 1e308 1e308 m 1e308 -1e308 l 1e-308 0 0 1e308 0 0 cm S NaN inf nan re f 2147483648 w -2147483649 0 m 4294967296 9 l S")
C["guion_nulo"] = pag(b"[0 0] 0 d 0 0 m 200 200 l S [1e-30] 0 d 0 0 m 200 200 l S [1e-9 1e-9] 1e30 d 0 0 m 1e9 200 l S")
C["caja"] = pag(b"0 0 9 9 re f", caja=b"0 0 1e30 1e-30"); C["caja_inv"] = pag(b"0 0 9 9 re f", caja=b"900 900 -900 -900")
PS = lambda c: pag(b"/S sh", b"/Shading<</S<</ShadingType 1/ColorSpace/DeviceRGB/Domain[0 200 0 200]/Function 5 0 R>>>>", {5: fl(c, b"/FunctionType 4/Domain[0 200 0 200]/Range[0 1 0 1 0 1]", True)})
C["ps_pila"] = PS(b"{" + b"dup " * 3_000_000 + b"}"); C["ps_copia"] = PS(b"{" + b"2 copy 4 copy 8 copy 16 copy 32 copy 64 copy 128 copy 256 copy 512 copy " * 50 + b"}")
C["ps_anidado"] = PS(b"{" * 100000 + b"}" * 100000); C["ps_pop"] = PS(b"{ pop pop pop pop pop 1 0 div }"); C["ps_largo"] = PS(b"{ " + b"dup mul exch dup mul exch " * 1_500_000 + b" 1 }")
C["ps_div"] = PS(b"{ cvi exch cvi exch 0 idiv 0 mod -9223372036854775808 -1 idiv 1 index 99999 bitshift 3 -99 roll }")
C["malla_rota"] = pag(b"/S sh", b"/Shading<</S 5 0 R>>", {5: fl(random.Random(5).randbytes(200000), b"/ShadingType 7/ColorSpace/DeviceRGB/BitsPerCoordinate 32/BitsPerComponent 16/BitsPerFlag 8/Decode[-1e9 1e9 -1e9 1e9 0 1 0 1 0 1]")})
C["funcion_grande"] = pag(b"/S sh", b"/Shading<</S<</ShadingType 2/Coords[0 0 9 9]/ColorSpace/DeviceRGB/Function<</FunctionType 3/Domain[0 1]/Bounds[%s]/Encode[]/Functions[]>>>>>>" % (b".5 " * 100000))
C["indexado"] = pag(b"/C cs 255 sc 0 0 99 99 re f", b"/ColorSpace<</C[/Indexed[/Indexed[/Indexed/DeviceRGB 9<00>]9<00>]999999999<00>]>>")
C["separacion_ciclo"] = pag(b"/C cs 1 sc 0 0 99 99 re f", b"/ColorSpace<</C 5 0 R>>", {5: b"[/Separation/X 5 0 R 5 0 R]"})
C["nombre"] = pag(b"/" + b"A" * 9_000_000 + b" gs"); C["cadena"] = pag(b"(" * 4_000_000); C["recortes"] = pag(b"0 0 199 199 re W n " * 400_000, z=True)
C["objstm_ciclo"] = pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", 5: fl(b"5 0 2 9 <</Type/ObjStm>>", b"/Type/ObjStm/N 99999999/First 8/Extends 5 0 R")})
C["cifrado_roto"] = pdf({1: b"<</Type/Catalog/Pages 2 0 R>>", 2: b"<</Type/Pages/Kids[]/Count 0>>", 3: b"<</Filter/Standard/V 5/R 6/O(x)/U(y)/P -1/CF<</S<</CFM/AESV3>>>>/StmF/S/StrF/S>>"}, cola=b"/Encrypt 3 0 R/ID[()()]")
C["cmap"] = pag(b"BT /F 9 Tf <00010002> Tj ET", b"/Font<</F 5 0 R>>", {5: b"<</Type/Font/Subtype/Type0/BaseFont/X/Encoding 6 0 R/DescendantFonts[7 0 R]/ToUnicode 6 0 R>>", 6: fl(b"1 begincidrange <0000> <ffffffff> 0 endcidrange 1 beginbfrange <00000000> <ffffffff> <0041> endbfrange", b"/Type/CMap"), 7: b"<</Type/Font/Subtype/CIDFontType2/W[0 2147483647 9 1[%s]]/CIDSystemInfo<<>>>>" % (b"1 " * 99999)})


def muta(b, r):
    b = bytearray(b)
    for _ in range(r.choice([1, 3, 10, 40])):
        k = r.randrange(6); i = r.randrange(max(1, len(b)))
        if k == 0: b[i] = r.randrange(256)
        elif k == 1: b[i] ^= 1 << r.randrange(8)
        elif k == 2: del b[i:i + r.randrange(1, 200)]
        elif k == 3: j = r.randrange(max(1, len(b))); b[i:i] = b[j:j + r.randrange(1, 300)]
        elif k == 4:
            n = [j for j in range(i, min(len(b), i + 3000)) if 48 <= b[j] < 58]
            if n: b[n[0]:n[0] + 1] = r.choice([b"0", b"-1", b"99999999999", b"2147483647", b"1e99", b"65536"])
        elif r.random() < .1: del b[i:]
        if not b: b = bytearray(b"%")
    return bytes(b)


def corre(a):
    n, b = a; f = os.path.join(DIR, n + ".pdf"); open(f, "wb").write(b); t = time.time(); m = ""
    try:
        r = subprocess.run([BIN, f, "500", os.path.join(DIR, n), "1", "3"], capture_output=True, timeout=45)
        if r.returncode < 0: m = "SEÑAL %d %s" % (-r.returncode, r.stderr[-200:].decode("latin1"))
        elif b"panicked" in r.stderr: m = "pánico " + r.stderr[:260].decode("latin1").replace("\n", " ")
        elif b"demasiad" in r.stdout: m = "tope " + r.stdout[-60:].decode().strip()
    except subprocess.TimeoutExpired: m = "CUELGUE"
    for p in ("1", "3"):
        try: os.remove(os.path.join(DIR, n) + "_p%s.ppm" % p)
        except OSError: pass
    if not m: os.remove(f)
    return n, m, time.time() - t


if __name__ == "__main__":
    casos = [] if SEM and os.environ.get("SOLO") else list(C.items()); sem = os.environ.get("SEMILLA", "1")
    for s in SEM: b = open(s, "rb").read(); casos += [("m_%s_%d" % (os.path.basename(s)[:-4], k), muta(b, random.Random("%s:%s:%d" % (sem, os.path.basename(s), k)))) for k in range(int(os.environ.get("VECES", 40)))]
    with ThreadPool(4) as q: R = q.map(corre, casos, 1)
    for n, m, t in R:
        if m or t > 5: print("%-24s %5.1f s  %s" % (n, t, m))
    print(len(R), "casos,", sum(bool(m) for _, m, _ in R), "con aviso")
