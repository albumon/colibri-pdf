# Colibrí

Lector de PDF con motor propio. El motor está escrito en Rust sin ninguna dependencia y se compila a WebAssembly y a un binario nativo. El visor es un único archivo HTML de unos 1,4 MB que funciona sin conexión y sin servidor.

## Usarlo

Abre `dist/colibri.html` en un navegador de 2023 o posterior. El archivo que abras no sale del dispositivo.

Desde la terminal:

```bash
engine/target/release/colibri info archivo.pdf
engine/target/release/colibri texto archivo.pdf
engine/target/release/colibri dibuja archivo.pdf --paginas 1-3 --escala 2 --salida pagina-
```

## Compilar

Hace falta Rust con el destino `wasm32-unknown-unknown` y Python 3. Si `wasm-opt` está en el PATH, el resultado ocupa un poco menos.

```bash
./construye.sh
```

## Cómo está hecho

| Carpeta | Qué contiene |
|---|---|
| `engine/src/doc.rs`, `obj.rs`, `crypt.rs`, `filter.rs` | Objetos, tabla de referencias y su reparación, cifrado RC4 y AES, descompresión |
| `engine/src/interp.rs`, `raster.rs`, `shade.rs`, `color.rs` | Órdenes de dibujo, relleno por área exacta, degradados, mezclas, color |
| `engine/src/ps.rs`, `par.rs` | Compilador de funciones PostScript a código por lotes; reparto de una página entre hilos |
| `engine/src/font.rs`, `cff.rs`, `type1.rs`, `truetype.rs`, `cmap.rs` | Tipografías |
| `engine/src/jpeg.rs`, `jpx.rs`, `jbig2.rs`, `ccitt.rs`, `image.rs` | Imágenes |
| `engine/src/text.rs`, `api.rs`, `wasm.rs` | Texto, índice, enlaces y la interfaz con JavaScript |
| `web/motor.js` | Worker: una instancia del motor por hilo, con lecturas a trozos del archivo |
| `web/visor.js` | Desplazamiento virtual, teselas, búsqueda, vista de lectura |
| `web/demo.js` | Genera los documentos de muestra al vuelo |

De dónde sale la velocidad:

- El archivo se lee en bloques, y solo los que hacen falta. Para enseñar la primera página de uno de 10 000 páginas y 35 MB basta con leer 1 MB; el tamaño de las demás se completa después, en segundo plano.
- Cada letra se dibuja una vez por tamaño y se reutiliza.
- Las imágenes se decodifican ya reducidas al tamaño en que se van a ver.
- Las funciones PostScript se compilan a código de registros que evalúa 64 puntos a la vez.
- Los grupos y mosaicos que se repiten a tamaño diminuto se pintan una vez y se reutilizan.
- La lista de trabajo se recalcula en cada paso. Lo que deja de verse no se pinta.

## Novedades de la 1.3.0

Texto:

- Los superíndices ¹, ² y ³ y las ligaduras fi y fl se dibujan, se buscan y se copian bien en todas las fuentes. En muchas faltaban: «m²» salía como «m».
- Los textos chinos, japoneses y coreanos que solo dicen qué tabla de letras usan se leen con las tablas de Adobe, que van dentro. De ahí viene casi todo lo que crece el archivo.
- Las letras hechas de pocos puntos, las versalitas de fuentes de expertos, algunas fuentes TrueType asiáticas y las fuentes con tablas mal escritas salen como deben.

Dibujo:

- Los colores CMYK usan un perfil de imprenta de verdad, y los perfiles ICC que trae el documento se respetan.
- Las líneas mucho más finas que un píxel se oscurecen en proporción a su grosor.
- Los mosaicos dentro de mosaicos no dejan ver el fondo entre piezas.
- El papel ya no cuenta en las mezclas de la página, y el color de fondo de los degradados no asoma por los bordes.
- Una imagen incrustada en el contenido ya no puede comerse el resto de la página.

Velocidad, en la versión nativa y frente a la 1.2.3:

- Ampliar una página a 4000 píxeles tarda casi la tercera parte, y abrir un documento, un 30 % menos (muestra de los mil PDF públicos que usa pdf-arena). Lo que más gana son las fotos, las capas transparentes y los escaneos grandes.
- Un plano de 127 MB pasa de 4,8 a 2,4 s y usa un 30 % menos de memoria.

## Novedades de la 1.2.3

- Las líneas punteadas con remate redondo muestran los puntos enteros, también el primero.
- Las líneas más finas que un píxel solo se engordan cuando están sueltas: en un trazado muy apretado conservan su grosor real y ya no forman una mancha.
- Un símbolo de líneas finas que se repite muchas veces sale igual de oscuro siempre.

## Novedades de la 1.2.2

- El relleno y el trazo de una misma orden, con transparencia, se dibujan como un solo objeto.
- Las tablas de Huffman de JBIG2 admiten miles de símbolos.
- Las imágenes enormes con paleta se reducen promediando los colores, no sus números.
- Los guiones miden lo que deben aunque la página escale distinto en horizontal y en vertical.
- Los grupos de transparencia no aislados tienen en cuenta las mezclas de los formularios que llevan dentro.
- Las mallas de color ya no dejan puntos claros en los bordes de los triángulos.
- Los grosores descomunales, los glifos compuestos en cadena y los flujos de objetos encadenados tienen tope.
- Las páginas con muchísimo contenido tardan bastante menos en la versión nativa: un plano de 553 MB pasa de 5,9 s a 3,4 s.

## Novedades de la 1.2.1

- Las imágenes de más de 536 millones de píxeles se dibujan también si llevan filtros PNG.
- Los trazos de longitud cero con remate cuadrado ya no pintan nada, como manda la norma.
- Los rellenos con muchísimas aristas que se solapan dentro de un píxel ya no salen más oscuros de la cuenta.
- Las funciones PostScript con `and`, `or` y `xor` usan 32 bits cuando es demostrablemente exacto. Una con 100 000 rondas pasa de 83 s a 13 s en la versión nativa.
- La descompresión de los flujos (Flate) es unas 3,5 veces más rápida en la versión nativa.
- Los grupos de transparencia knockout se dibujan como manda la norma.
- Las fuentes escritas dentro de los recursos de la página se leen una sola vez.
- Los degradados en malla y los planos con millones de puntos tardan bastante menos en la versión nativa.

## Novedades de la 1.2.0

- JPEG 2000 más rápido: entre 3,7 y 5 veces en la versión nativa, que reparte los bloques entre hilos, y entre 1,2 y 1,8 en el navegador.
- La primera búsqueda en un documento largo tarda poco más de la mitad: 10 000 páginas pasan de unos 3 s a menos de 2 s.
- Las funciones PostScript con aritmética entera usan 32 bits cuando es demostrablemente exacto. Las muy pesadas tardan alrededor de la mitad.
- Las páginas con muchísimo contenido se leen una sola vez y se reparten entre los hilos (solo en la versión nativa).
- Un diccionario de patrones JBIG2 dañado ya no puede reservar memoria sin límite.

## Mediciones

Las tablas de este apartado y del siguiente son de la versión 1.1.0.

Página 1 de cada PDF del corpus de pruebas de pdf.js, a 1,5×, en una máquina virtual de 4 núcleos. Mejor de 2 repeticiones (3 en el navegador). Tiempo de abrir más pintar.

En el mismo Chromium sin GPU, cada motor en su worker, 276 archivos (uno de cada cuatro, repartidos por el corpus):

| | Mediana | p95 | Suma |
|---|---|---|---|
| Colibrí | 9,1 ms | 74 ms | 4,9 s |
| pdf.js 6.5 | 14,8 ms | 139 ms | 9,4 s |

Colibrí es más rápido en 224 de 276.

Fuera del navegador, 1093 archivos:

| | Mediana | p95 | Suma |
|---|---|---|---|
| Colibrí (WebAssembly, Node) | 1,4 ms | 50 ms | 12,5 s |
| MuPDF 1.28 (WebAssembly, Node) | 2,1 ms | 71 ms | 23,9 s |
| PDFium (nativo) | 2,0 ms | 40 ms | 14,1 s |

Tamaño comprimido: Colibrí 0,63 MB, pdf.js 0,51 MB (sin contar sus tipografías, tablas ni decodificadores aparte), MuPDF 4,7 MB.

Fidelidad frente a PDFium en 1103 archivos (diferencia media por canal, de 0 a 255, en la página 1): mediana 0,08; por encima de 3 en 53 archivos. Muchas de esas diferencias son de color CMYK o calibrado, letras no incrustadas y archivos donde PDFium falla.

`banco/` guarda los guiones de medida. Las rutas son las de la máquina donde se midió y hay que ajustarlas.

## Casos extremos

`banco/estres.py` genera PDF válidos pero desmedidos. Tiempo de dibujar una página a 992 px en la misma máquina de 4 núcleos:

| Caso | Tiempo |
|---|---|
| Árbol de páginas de 1 000 000 de niveles: abrir | 0,6 s |
| El mismo: saltar a la página 982 335 | 3,3 s |
| Imagen de 30 000 × 30 000 píxeles (2,7 GB sin comprimir) | 6,0 s |
| Un camino de 1 000 000 de aristas que se cruzan | 2,1 s |
| 100 000 recortes circulares anidados | 4,0 s |
| 1 000 000 de rectángulos, otros tantos rellenos y rótulos | 1,6 s |
| Malla de 18 millones de triángulos | 2,2 s |

`banco/roturas.py` hace lo contrario: 51 PDF dañados a propósito y miles de mutaciones al azar de archivos reales. Ninguno acaba en cierre, cuelgue ni consumo de memoria sin tope.

`colibri-arena` es el adaptador para [pdf-arena](https://pdf-arena.com): `colibri-arena archivo.pdf LADO_PX PREFIJO PAGINA...`. Corta con un error si una página pasa de 42 s o de 16 GB.

## Lo que no hace

- Editar, firmar, rellenar formularios o ejecutar JavaScript de los PDF.
- Reconocer texto en documentos escaneados.
- JPEG 2000 funciona, pero en el navegador tarda entre dos y tres veces más que PDFium nativo.
- Falta el filtro Brotli de PDF 2.0.
- Las letras chinas, japonesas, coreanas o cirílicas que el PDF no incruste salen con una tipografía del sistema: en el navegador las dibuja él, y la herramienta de terminal las busca en las carpetas de fuentes de macOS, Windows o Linux. Si no hay ninguna que sirva, quedan en blanco.

## Licencia

El código de Colibrí tiene licencia MIT (`LICENSE`).

## Material de terceros

- Tipografías de sustitución de Foxit, tomadas de PDFium: BSD de 3 cláusulas (`engine/data/LICENSE_FOXIT`).
- Perfil de color CGATS TR 001 para el CMYK, de Compact ICC Profiles: dominio público, CC0 (`engine/data/LICENSE_CMYK`).
- Instrument Sans: SIL Open Font License 1.1 (`web/LICENSE_INSTRUMENT_SANS`).
- CMaps predefinidos chinos, japoneses y coreanos de Adobe: BSD de 3 cláusulas (`engine/data/LICENSE_CMAPS`).
