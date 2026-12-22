"""Casos extremos válidos para medir el motor. Uso: estres.py {arbol,imagen,aristas,recortes,plano,malla,puntos} salida.pdf [tamaño]"""
import random, struct, sys, zlib
import numpy as np

R = random.Random(7)


class PDF:
    def __init__(self, ruta):
        self.f = open(ruta, "wb"); self.f.write(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n"); self.off = {}; self.n = 0

    def nuevo(self):
        self.n += 1; return self.n

    def obj(self, b, n=None):
        n = n or self.nuevo(); self.off[n] = self.f.tell(); self.f.write(b"%d 0 obj\n" % n + b + b"\nendobj\n"); return n

    def flujo(self, datos, dic=b"", n=None, nivel=1):
        """datos: bytes o generador de trozos."""
        n = n or self.nuevo(); lon = self.nuevo(); self.off[n] = self.f.tell()
        self.f.write(b"%d 0 obj\n<<%s/Filter/FlateDecode/Length %d 0 R>>stream\n" % (n, dic, lon)); a = self.f.tell(); z = zlib.compressobj(nivel)
        for t in [datos] if isinstance(datos, bytes) else datos: self.f.write(z.compress(t))
        self.f.write(z.flush()); k = self.f.tell() - a; self.f.write(b"\nendstream\nendobj\n"); self.obj(b"%d" % k, lon); return n

    def pagina(self, contenido, lado=1000, res=b"", extra=b""):
        c = self.flujo(contenido); r = self.nuevo(); p = self.obj(b"<</Type/Page/Parent %d 0 R/MediaBox[0 0 %d %d]/Contents %d 0 R/Resources<<%s>>%s>>" % (r, lado, lado, c, res, extra))
        self.obj(b"<</Type/Pages/Count 1/Kids[%d 0 R]>>" % p, r); self.fin(self.obj(b"<</Type/Catalog/Pages %d 0 R>>" % r))

    def fin(self, raiz):
        x = self.f.tell(); self.f.write(b"xref\n0 %d\n0000000000 65535 f \n" % (self.n + 1))
        self.f.write(b"".join(b"%010d 00000 n \n" % self.off[i] for i in range(1, self.n + 1)))
        self.f.write(b"trailer<</Size %d/Root %d 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (self.n + 1, raiz, x)); self.f.close()


def arbol(ruta, n=1_000_000):
    """Un nivel de árbol por página; diccionarios al azar en flujos de objetos; atributos heredados."""
    p = PDF(ruta); fijo = 8; nodo = lambda i: fijo + 2 * i; hoja = lambda i: fijo + 2 * i + 1; p.n = fijo + 2 * n
    fu = p.obj(b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>", 2)
    cont = [p.flujo(b"BT /F 40 Tf 60 400 Td (Contenido %d) Tj ET %.2f .4 .5 rg 50 50 %d 200 re f" % (k, k / 50, 100 + 8 * k)) for k in range(50)]
    ob = []
    for i in range(n):
        h = b"/MediaBox[0 0 %d %d]" % (R.randint(300, 900), R.randint(300, 900)) if i % 997 == 0 else b""
        if i % 5003 == 0: h += b"/Rotate %d" % R.choice([0, 90, 180, 270])
        if i == 0: h += b"/Resources<</Font<</F 2 0 R>>>>"
        sig = b" %d 0 R" % nodo(i + 1) if i + 1 < n else b""; par = b"/Parent %d 0 R" % nodo(i - 1) if i else b""
        ob.append((nodo(i), b"<</Type/Pages/Count %d%s%s/Kids[%d 0 R%s]>>" % (n - i, par, h, hoja(i), sig)))
        ob.append((hoja(i), b"<</Type/Page/Parent %d 0 R/Contents %d 0 R>>" % (nodo(i), cont[i % 50])))
    cat = p.obj(b"<</Type/Catalog/Pages %d 0 R>>" % nodo(0)); R.shuffle(ob); donde = {}
    for k in range(0, len(ob), 200):
        g = ob[k:k + 200]; cab = []; q = 0
        for num, b in g: cab.append(b"%d %d" % (num, q)); q += len(b) + 1
        cab = b" ".join(cab) + b"\n"; s = p.flujo(cab + b"\n".join(b for _, b in g), b"/Type/ObjStm/N %d/First %d" % (len(g), len(cab)))
        for j, (num, _) in enumerate(g): donde[num] = (s, j)
    x = p.nuevo(); p.off[x] = p.f.tell(); t = bytearray()
    for i in range(p.n + 1):
        t += struct.pack(">BIH", 1, p.off[i], 0) if i in p.off else struct.pack(">BIH", 2, *donde[i]) if i in donde else b"\0" * 7
    z = zlib.compress(bytes(t), 1); p.f.write(b"%d 0 obj\n<</Type/XRef/W[1 4 2]/Size %d/Root %d 0 R/Filter/FlateDecode/Length %d>>stream\n" % (x, p.n + 1, cat, len(z)) + z + b"\nendstream\nendobj\nstartxref\n%d\n%%%%EOF\n" % p.off[x]); p.f.close()


def imagen(ruta, n=30000):
    p = PDF(ruta); x = np.arange(n, dtype=np.uint32)
    def filas():
        for y in range(0, n, 64):
            yy = np.arange(y, min(n, y + 64), dtype=np.uint32)[:, None]; a = np.empty((len(yy), n, 3), np.uint8)
            a[..., 0] = x * 255 // n; a[..., 1] = yy * 255 // n; a[..., 2] = ((x // 1500 + yy // 1500) % 2) * 160 + (x * yy >> 6) % 13; yield a.tobytes()
    im = p.flujo(filas(), b"/Type/XObject/Subtype/Image/Width %d/Height %d/ColorSpace/DeviceRGB/BitsPerComponent 8" % (n, n)); p.pagina(b".1 .1 .2 rg 0 0 1000 1000 re f q 900 0 0 900 50 50 cm /I Do Q", res=b"/XObject<</I %d 0 R>>" % im)


def aristas(ruta, n=333_334):
    """Un único camino con n triángulos finísimos que se cruzan."""
    a = np.arange(n) * 2.399963; b = a * 7 + 1; c = 500 + 480 * np.stack([np.cos(a), np.sin(a), np.cos(a + .0004), np.sin(a + .0004), np.cos(b), np.sin(b)], 1)
    PDF(ruta).pagina(b"0 .3 .5 rg\n" + b"".join(b"%.3f %.3f m %.3f %.3f l %.3f %.3f l h\n" % tuple(t) for t in c) + b"f")


def recortes(ruta, n=100_000):
    k = .5523; o = []
    for i in range(n):
        r = 490 * (1 - i / n) + 4; x = 500 + 6 * np.cos(i * .01); y = 500 + 6 * np.sin(i * .01); q = r * k
        o.append(b"%.3f %.3f m %.3f %.3f %.3f %.3f %.3f %.3f c %.3f %.3f %.3f %.3f %.3f %.3f c %.3f %.3f %.3f %.3f %.3f %.3f c %.3f %.3f %.3f %.3f %.3f %.3f c h W n %.3f %.3f %.3f rg 0 0 1000 1000 re f\n" % (
            x + r, y, x + r, y + q, x + q, y + r, x, y + r, x - q, y + r, x - r, y + q, x - r, y, x - r, y - q, x - q, y - r, x, y - r, x + q, y - r, x + r, y - q, x + r, y, (i % 97) / 97, (i % 31) / 31, i / n))
    PDF(ruta).pagina(b"".join(o))


def plano(ruta, n=1_000_000):
    """n rectángulos en un camino, n rellenos sueltos y n rótulos."""
    p = PDF(ruta); f = p.obj(b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"); m = int(n ** .5); e = 14400 / m
    def tr():
        yield b".9 .9 .85 rg 0 0 14400 14400 re f .2 .2 .3 RG 1 w\n"
        for y in range(m): yield b"".join(b"%.2f %.2f %.2f %.2f re\n" % (x * e, y * e, e, e) for x in range(m))
        yield b"S\n"
        for y in range(m): yield b"".join(b"%.2f .5 .4 rg %.2f %.2f %.2f %.2f re f\n" % (R.random(), x * e + e * .2, y * e + e * .2, e * .5, e * .5) for x in range(m))
        yield b"BT 0 g\n"
        for y in range(m): yield b"".join(b"/F %.2f Tf 1 0 0 1 %.2f %.2f Tm (C%d) Tj\n" % (e * .2, x * e, y * e, x * y % 1000) for x in range(m))
        yield b"ET"
    p.pagina(tr(), 14400, b"/Font<</F %d 0 R>>" % f, b"/UserUnit 100")


def malla(ruta, n=3000):
    p = PDF(ruta); u, v = np.meshgrid(np.linspace(0, 1, n), np.linspace(0, 1, n)); X = .5 + .45 * np.sin(5 * u + 3 * v); Y = .5 + .45 * np.cos(4 * v - 2 * u)
    a = np.zeros(n * n, dtype=[("x", ">u2"), ("y", ">u2"), ("c", "u1", 3)]); a["x"] = (X * 65535).ravel(); a["y"] = (Y * 65535).ravel(); a["c"][:, 0] = (u * 255).ravel(); a["c"][:, 1] = (v * 255).ravel(); a["c"][:, 2] = ((u * v * 8 % 1) * 255).ravel()
    s = p.flujo(a.tobytes(), b"/ShadingType 5/ColorSpace/DeviceRGB/BitsPerCoordinate 16/BitsPerComponent 8/VerticesPerRow %d/Decode[0 1000 0 1000 0 1 0 1 0 1]" % n); p.pagina(b"/S sh", res=b"/Shading<</S %d 0 R>>" % s)


def puntos(ruta, n=5_000_000):
    """Una línea con n vértices diminutos y guiones."""
    t = np.linspace(0, 1, n); x = 500 + 450 * t * np.cos(90 * t); y = 500 + 450 * t * np.sin(90 * t)
    def tr():
        yield b"2 w [3 2] 0 d 0 .2 .6 RG 500 500 m\n"
        for k in range(1, n, 50000): yield b"".join(b"%.4f %.4f l\n" % q for q in zip(x[k:k + 50000], y[k:k + 50000]))
        yield b"S"
    PDF(ruta).pagina(tr())


if __name__ == "__main__":
    globals()[sys.argv[1]](sys.argv[2], *map(int, sys.argv[3:4]))
