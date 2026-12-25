"""Empaqueta en cmaps.bin los CMaps predefinidos de la norma (ISO 32000-1, tabla 118), de Adobe
(BSD, ver LICENSE_CMAPS). Los lee de la copia en JSON que trae pdfminer.six: python3 cmaps.py CARPETA

Formato: nº de CMaps y, por cada uno, nombre (byte de longitud y texto), CMap del que parte (255 si
ninguno), nº de espacios de códigos (bytes, desde, hasta: 1 + 4 + 4) y longitud (4) de sus tramos,
que van todos seguidos detrás. Cada tramo, en Deflate, son tres enteros de 7 en 7 bits con signo:
primer código tras el último del tramo anterior, códigos de más, y CID tras el último."""
import gzip, json, struct, sys, zlib

UTF16 = [(2, 0, 0xD7FF), (2, 0xE000, 0xFFFF), (4, 0xD800DC00, 0xDBFFDFFF)]
RKSJ = [(1, 0, 0x80), (1, 0xA0, 0xDF), (2, 0x8140, 0x9FFC), (2, 0xE040, 0xFCFC)]
EUC = [(1, 0, 0x80), (2, 0xA1A1, 0xFEFE)]
B5 = [(1, 0, 0x80), (2, 0xA140, 0xFEFE)]
UHC = [(1, 0, 0x80), (2, 0x8141, 0xFEFE)]
GBK = [(1, 0, 0x80), (2, 0x8140, 0xFEFE)]
SETS = [
    [("UniJIS-UTF16", UTF16), ("UniJIS-UCS2", UTF16), ("UniJIS-UCS2-HW", UTF16), ("UniJIS2004-UTF16", UTF16), ("90ms-RKSJ", RKSJ),
     ("90msp-RKSJ", RKSJ), ("90pv-RKSJ", RKSJ), ("83pv-RKSJ", RKSJ), ("Add-RKSJ", RKSJ), ("Ext-RKSJ", RKSJ),
     ("EUC", [(1, 0, 0x80), (2, 0x8EA0, 0x8EDF), (2, 0xA1A1, 0xFEFE)]), ("", [(2, 0x2121, 0x7E7E)])],
    [("UniGB-UTF16", UTF16), ("UniGB-UCS2", UTF16), ("GBK-EUC", GBK), ("GBKp-EUC", GBK), ("GBK2K", [(4, 0x81308130, 0xFE39FE39)] + GBK), ("GB-EUC", EUC), ("GBpc-EUC", EUC)],
    [("UniCNS-UTF16", UTF16), ("UniCNS-UCS2", UTF16), ("ETen-B5", B5), ("ETenms-B5", B5), ("B5pc", B5), ("HKscs-B5", [(1, 0, 0x80), (2, 0x8740, 0xFEFE)]),
     ("CNS-EUC", [(4, 0x8EA1A1A1, 0x8EA7FEFE)] + EUC)],
    [("UniKS-UTF16", UTF16), ("UniKS-UCS2", UTF16), ("KSCms-UHC", UHC), ("KSCms-UHC-HW", UHC), ("KSC-EUC", EUC), ("KSCpc-EUC", EUC)],
]


def codes(o, p=b""):
    for k, v in o.items():
        q = p + bytes([int(k)])
        if isinstance(v, dict):
            yield from codes(v, q)
        else:
            yield q, v


def load(name, uni):
    try:
        t = json.load(gzip.open(f"{sys.argv[1]}/{name}.json.gz"))["CODE2CID"]
    except FileNotFoundError:
        return None
    return {ord(k.decode("utf-16-be", "surrogatepass")) if uni else int.from_bytes(k, "big"): v for k, v in codes(t)}


def pack(m):
    out, spans = bytearray(), []
    for c in sorted(m):
        if spans and c == spans[-1][1] + 1 and m[c] == spans[-1][2] + c - spans[-1][0]:
            spans[-1][1] = c
        else:
            spans.append([c, c, m[c]])
    code = cid = 0
    for a, b, v in spans:
        for x in (a - code, b - a, v - cid):
            x = x * 2 if x >= 0 else -x * 2 - 1
            while x > 127:
                out.append(x & 127 | 128)
                x >>= 7
            out.append(x)
        code, cid = b, v + b - a
    return zlib.compress(bytes(out), 9)


done, head, body = [], bytearray(), bytearray()
for s in SETS:
    first = len(done)
    for stem, space in s:
        for way in "HV":
            name = f"{stem}-{way}" if stem else way
            uni = space is UTF16
            m = load(name, uni)
            if m is None:
                continue
            # El vertical parte del horizontal; los demás Unicode, del primero de su juego.
            base = len(done) - 1 if way == "V" and done[-1][0][:-1] == name[:-1] else first if uni and len(done) > first else 255
            d = m if base == 255 else {c: v for c, v in m.items() if done[base][1].get(c) != v}
            whole = m if base == 255 else {**done[base][1], **m}
            done.append((name, whole))
            z = pack(d)
            head += bytes([len(name)]) + name.encode() + bytes([base, len(space)])
            head += b"".join(struct.pack(">BII", *x) for x in space) + struct.pack(">I", len(z))
            body += z
open("cmaps.bin", "wb").write(bytes([len(done)]) + head + body)
print(len(done), "CMaps,", 1 + len(head) + len(body), "bytes")
