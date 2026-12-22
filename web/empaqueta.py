"""Une HTML, estilos, scripts, tipografía y motor en un único archivo sin dependencias."""
import base64, gzip, pathlib, sys

aqui = pathlib.Path(__file__).parent
wasm, salida = sys.argv[1:3]
lee = lambda n: (aqui / n).read_text("utf-8")
b64 = lambda b: base64.b64encode(b).decode()

html = lee("index.html")
fuente = b64((aqui / "InstrumentSans.woff2").read_bytes())
for marca, texto in {
    "/*ESTILO*/": lee("estilo.css").replace("/*FUENTE*/", fuente),
    "/*WASM*/": b64(gzip.compress(pathlib.Path(wasm).read_bytes(), 9, mtime=0)),
    "/*MOTOR*/": lee("motor.js"),
    "/*DEMO*/": lee("demo.js"),
    "/*VISOR*/": lee("visor.js"),
}.items():
    assert html.count(marca) == 1, marca
    html = html.replace(marca, texto)
pathlib.Path(salida).write_text(html, "utf-8")
print(f"{salida}: {len(html) / 1024:.0f} KB")
