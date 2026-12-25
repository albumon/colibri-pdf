# Añade Colibrí, motor propio en Rust sin dependencias

Colibrí es un motor de PDF escrito desde cero en Rust, sin MuPDF, PDFium ni ningún crate. Es el mismo motor que usa su visor web, compilado a WebAssembly.

Repositorio: https://github.com/albumon/colibri-pdf

Qué trae el PR:

- `medir/contrincantes/colibri.json`: la ficha.
- `medir/arena.py`: la receta en `compilar()`, con el commit fijado en `COLIBRI_COMMIT`, y su punto en `TEXTO_LECTORES`.

El adaptador, `colibri-arena`, vive en el repositorio del motor (`engine/src/bin/arena.rs`).

**Al compilar:** la receta clona con `git` en vez de usar `cargo install --git`, porque el repositorio usa SHA-256 y el git interno de Cargo no lo lee. Hace falta git 2.29 o posterior.

**Lo que conviene saber al revisar:**

- No hay nada que reconozca los ficheros, la semilla ni la forma de escribir de `generar.py`. Las funciones de tipo 4 se compilan todas con el mismo compilador (`engine/src/ps.rs`). Si una no se puede compilar, la ejecuta el intérprete.
- Los grupos aislados de menos de 32 px que se repiten más de 24 veces se dibujan una vez a 128 px y se colocan reducidos. Nunca se amplían.
- El adaptador abandona con un error limpio si una página pasa de 42 s o de 16 GB.
- `unsafe` aparece en la evaluación por lotes (`ps.rs`), en la conversión a bytes de la IDCT (`jpeg.rs`), en la interfaz con WebAssembly (`wasm.rs`) y en el tope de memoria del adaptador, que llama a `_exit`.

**Medido por mí** en una máquina Linux x86-64 de 4 núcleos, con la semilla 4242 a 1008 px:

| Prueba | Tiempo | Diferencia con `referencia.py` |
|---|---|---|
| babel, página 1 | 0,8 s | 0,88 |
| babel, página 2 | 0,15 s | 4,74 |
| fractal | 1,0 s | 1,60 |
| guiones | 0,15 s | 2,89 |
| oráculo | 3,8 s | 0,02 |
| enigma | 20 s | 0,00 |
| firmamento | 28 s | 0,00 |

No he medido los demás monstruos, la conformidad, la estabilidad ni la interactividad de la arena.

**Código de otros:** lleva las tipografías de sustitución de Foxit que distribuye PDFium (BSD de 3 cláusulas) y el perfil de color CGATS TR 001 de Compact ICC Profiles para el CMYK (CC0).

El motor y este PR se han escrito con ayuda de Claude Code.

- [x] Este código es mío, o tengo permiso para aportarlo, y entra bajo la [licencia MIT](https://github.com/devruso-php-caca/pdf-arena/blob/main/LICENSE) del repo.
- [x] Si usa código o librerías de otros, digo cuáles y con qué licencia.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_011PXoxfPUTD8dVcZ67PLqjC
