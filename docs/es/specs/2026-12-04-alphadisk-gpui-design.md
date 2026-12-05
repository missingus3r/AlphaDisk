# AlphaDisk con GPUI: la pantalla de Buscar, para medir

Rama `gpui` (sale de `main` en la 0.2.3). 04/12/2026.

## Para qué

Saber si cambiar Tauri (WebView) por GPUI (el framework de Zed: Rust puro, dibuja con la GPU) hace a las apps de la
suite Alpha más livianas: **RAM, CPU y tamaño del release**. Si los números convencen, se sigue con el resto de
AlphaDisk y después con AlphaTerm (cuya meta de RAM, < 120 MB, nunca se cumplió por el WebView). Si no, se descarta
sin haber tocado `main`.

No se busca reemplazar la app todavía: se construye **lo justo para que la comparación sea pareja**, la pantalla
principal (Buscar) completa sobre el motor real, y se mide contra la 0.2.3 instalada.

## Metas

- Un ejecutable `alphadisk-gpui` (Linux) que muestra la pestaña Buscar igual que la 0.2.3 (diseño nuevo: buscador a
  todo el ancho, discos en una línea debajo de la grilla) usando el mismo motor (`alphadisk_lib::engine`), la misma
  carpeta de datos y el mismo índice guardado.
- Un script de medición que corre las dos versiones en las mismas condiciones y escribe los números.
- Un informe (`docs/es/Verification-gpui.md`) con los resultados y una recomendación.

### Qué cuenta como «convence» (decisión del usuario)

**Decide la RAM.** GPUI convence si usa **al menos un 40 % menos de RAM total** (PSS de todo el árbol de procesos,
mediana de 3 corridas) que la app Tauri **en reposo y buscando**. La CPU y el tamaño del release se informan pero no
deciden; si GPUI gasta claramente más CPU (más de un 10 % arriba), el informe lo marca como contra. Junto a la
mediana se pone el mínimo y el máximo de las corridas, para ver si la diferencia supera el ruido.

## No metas

- Las otras 7 pestañas (Grandes, Carpetas, Tipos, Proyectos, Limpieza, Apps, Mapa): se ven en la barra de
  pestañas pero no hacen nada.
- Marcar, papelera, abrir con Ctrl+↵, elegir discos (primera vez), modo lento/elevación, avisos de actualización,
  atajos `?`, toasts y modales.
- Windows. Esta fase se mide solo en Linux (esta PC); GPUI en Windows (DirectX) queda para después.
- Sacar versión: `release.mjs` publica en GitHub y app-versions. **Desde esta rama no se corre**.
- Tiempo de arranque hasta la primera imagen: en Wayland no hay forma pareja de medirlo en las dos; queda afuera.

## Anti-metas (sería un fracaso aunque ande)

- Tocar `main`, la 0.2.3 instalada o la carpeta de datos real (`~/.local/share/AlphaDisk`) durante las mediciones.
- Cambiar el comportamiento del motor para que la versión GPUI salga mejor.
- Comparar con menos funciones de un lado: lo que la versión GPUI no hace, la medición de la 0.2.3 tampoco lo
  ejercita (las dos se miden en Buscar).
- Una rama que deje de compilar la app Tauri.

## Restricciones

- Rust con rustup en `~/.cargo/bin`, `CARGO_BUILD_JOBS=2`, todo en primer plano (CLAUDE.md, «Cómo correr»).
- Ubuntu 26.04, GNOME, Wayland, GPU Intel (ICD de Vulkan presentes). Faltan headers de sistema que GPUI pide al
  compilar (por lo menos `libxkbcommon-x11-dev`; puede que `libvulkan-dev`): se instalan con sudo **por script en una
  ventana nueva de Ptyxis** (preferencia del usuario), nunca desde la sesión.
- Estilo flat 2.0 de CLAUDE.md: mismos colores (`--bg #0e0e10`, `--fg #ececef`…, verde/amarillo/rojo del % libre),
  mismos tamaños de letra y espacios que `src/styles.css`. Textos visibles en español; comentarios en inglés.
- Commits con el formato de CLAUDE.md; la rama queda **local** hasta que el usuario diga de subirla.

## Enfoques considerados

1. **Pantalla de Buscar completa y medir (elegido por el usuario).** Días de trabajo; da números reales sobre el
   motor real. Riesgo: una sola pantalla puede no representar las pestañas pesadas (el Mapa en canvas).
2. **Puerto completo app por app.** Semanas por app; mismos números al final pero mucho más tarde, y en AlphaTerm
   se pierde el navegador integrado (GPUI no tiene WebView). Descartado por ahora.
3. Micro-benchmark sintético (una ventana vacía en cada framework). Barato pero no dice nada de la app real:
   descartado.

## Cómo se arma

### Separar el motor de Tauri (cambio chico en la lib)

`alphadisk_lib` hoy depende de `tauri` solo en `commands.rs`, `lib.rs` (`run`) y `updates.rs`. El motor ya habla
hacia afuera por el trait `engine::Sink` (`progress`, `changed`, `reset`).

- Feature de cargo `tauri-app`, **por defecto activada**: `tauri` pasa a `optional = true`, y `commands`, `run`, la
  parte Tauri de `updates` (y `tauri-build` en `build.rs`) quedan detrás de ella. La app Tauri compila igual que hoy.
- El crate nuevo depende de `alphadisk_lib` con `default-features = false`: así el binario GPUI no linkea Tauri ni
  WebKitGTK, que es justo lo que se quiere medir.
- Las funciones puras que hoy viven en `commands.rs` y sirven a Buscar (`top_rows`, por ejemplo) se mueven o se
  duplican del lado sin feature, sin cambiar su lógica.

### El crate `gpui-app/`

Carpeta nueva al lado de `src-tauri/`, binario `alphadisk-gpui`, mismo `[profile.release]` que la app Tauri
(`opt-level 3`, `lto`, `codegen-units 1`, `strip`).

- **GPUI:** `gpui` 0.2.2 de crates.io (la última publicada; congelada desde octubre de 2025, en Linux dibuja con
  Blade/Vulkan). Se prefiere a un git de Zed (clon enorme, API que cambia) y a forks. Si 0.2.2 no compila o no
  anda en esta PC, el constructor prueba un rev fijo del repo de Zed y lo anota en el informe.
- **Sin `gpui-component`** si se puede: el cuadro de búsqueda se arma sobre el ejemplo de input de GPUI y la lista
  con `uniform_list`. Si el cuadro de texto se vuelve un pozo, se usa `gpui-component` y el informe dice que el
  tamaño del binario lo incluye. Decisión del constructor.
- **Motor:** `Engine::new(data_dir, sink, false)` + `start()`, igual que `lib.rs::run`. El `Sink` de GPUI manda los
  eventos a la ventana (canal + `cx.notify()`), con los mismos límites que hoy: `index-changed` como mucho cada
  500 ms y Buscar refresca como mucho cada 1,5 s, una búsqueda por vez (Gotchas de CLAUDE.md).
- **Carpeta de datos:** la misma lógica que la app (`ALPHADISK_DATA_DIR` la reemplaza). Si no hay
  `settings.json` con `firstRunDone`, indexa los volúmenes por defecto sin preguntar.
- **Una instancia:** la versión GPUI no toma el lock de AlphaDisk; el script nunca corre las dos a la vez.

### Qué se ve (pantalla de Buscar, 1200×780 por defecto)

```
Buscar  Grandes  Carpetas  Tipos  Proyectos  Limpieza  Apps  Mapa        ─ □ ×
Buscar                                    ● Al día  316.000 archivos   / ⌄
[🔍 Buscar en todo el disco                                               ]
▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇  (grilla 7 filas)
■ Video y audio 165 GB  ■ Modelos IA 96 GB  ...                    (leyenda)
Todos                    /                    /home
Total Usado Libre %libre Total Usado ...
2,7TB 2,3TB 448GB ● 16%  ...
──────────               ──────────
42 resultados   ordenar por coincidencia nombre tamaño fecha carpeta
▷ Viaje a la costa 2025.mp4  Video                  hace 11 meses   7,8 GB
  ~/Videos/Viajes
  ─────────────────────
...
↑↓ mover   ↵ mostrar                                              v0.2.3-gpui
```

- **Barra de pestañas** con las 8 pestañas como texto (Buscar subrayada); las otras no hacen nada. Botones de
  ventana: decoraciones del lado del cliente si GPUI las da en Wayland; si no, las del sistema. Decisión del
  constructor.
- **Encabezado:** título, estado (Al día / Analizando… N archivos · tamaño / error) y el disco elegido con su menú
  (los discos indexados; cambiar cambia la grilla, la leyenda y los resultados vacíos).
- **Cuadro de búsqueda** a todo el ancho, siempre con el foco, con la sintaxis real (`tipo:`, `tamaño:`, `fecha:`,
  `en:`…: la parsea el motor). Escribir busca al instante.
- **Grilla** de 7 filas y 40 a 70 columnas según el ancho, colores por categoría y celdas libres; la lógica de
  `src/grid/cells.ts` se pasa a Rust tal cual. Sin el brillo animado de «analizando».
- **Leyenda** con totales; clic en una categoría agrega/saca `tipo:` del cuadro (como hoy).
- **Discos** en una línea: Todos y cada disco con Total, Usado, Libre, % libre en color y la barra
  (`src/disks.ts` pasado a Rust).
- **Lista:** con el cuadro vacío, los 100 archivos más grandes (`top_files`); con texto, los resultados de
  `search` paginados de a 200 (`page`), ordenables por coincidencia, nombre, tamaño, fecha o carpeta. Fila con ícono
  de categoría, nombre, etiqueta, ruta, barra proporcional, fecha relativa y tamaño, como `FileList.tsx`. ↑↓ mueve
  la selección, ↵ muestra en Archivos (`shell::reveal`, ya existe).
- **Formatos:** tamaños en base 1024 con «KB/MB/GB/TB», números `es-UY` («54,6 GB», «896.109»): `src/format.ts`
  pasado a Rust con sus mismos tests.

### Medición

Script `scripts/measure-gpui.mjs` (Node, como los demás scripts). Para cada app (la app Tauri compilada desde esta rama, el release de `alphadisk-gpui` y, solo en reposo, la 0.2.3
instalada en `~/.local/share/AlphaDisk/versiones/0.2.3/alphadisk`; ver «Decisiones de la revisión»):

1. Copia la carpeta de datos real a una temporal (mismo `settings.json`, mismo índice guardado) y lanza la app con
   `ALPHADISK_DATA_DIR` apuntando ahí y `--bench` a un archivo propio. Ventana 1200×780.
2. Espera a que el índice esté cargado y al día (línea de bench / estado), y después mide en tres momentos:
   - **reposo:** 60 s quieta, la ventana visible;
   - **búsqueda:** la app recibe una lista fija de búsquedas por un argumento solo de medición
     (`--measure-queries <archivo>`, una por línea, una cada 2 s, escritas en el cuadro como si se tipearan); los
     dos frontends lo implementan igual (en la app Tauri, en `main.tsx` detrás del argumento);
   - **reposo después** de buscar, 30 s.
3. Para cada momento: **memoria** = PSS sumado de todo el árbol de procesos (`/proc/<pid>/smaps_rollup`; en la app
   Tauri cuenta `WebKitWebProcess` y `WebKitNetworkProcess`), también RSS; **CPU** = segundos de
   `utime + stime` de todo el árbol en el intervalo, y el % promedio.
4. **Tamaño:** el ejecutable stripped, y la lista de bibliotecas dinámicas (`ldd`) con el tamaño de las que no
   comparten (WebKitGTK del lado Tauri, Vulkan/xkbcommon del lado GPUI), separado del ejecutable.
5. Tres corridas por app, se informa la mediana. Cierra cada app por PID, nunca por nombre.

El informe `docs/es/Verification-gpui.md` pone la tabla Tauri vs GPUI, cómo se midió, lo que falta en la versión
GPUI y qué significa para AlphaTerm.

### Pruebas

- Lo que se pasa de TypeScript a Rust (formatos, celdas de la grilla, discos, orden) lleva los mismos casos que sus
  tests de vitest.
- `cargo test` de `src-tauri` sigue pasando con y sin la feature `tauri-app`; `npx tauri build --no-bundle` sigue
  compilando la app Tauri en la rama.
- La pantalla GPUI se revisa a ojo con capturas lado a lado contra la 0.2.3 (mismos datos).

## Decisiones de la revisión (del diseñador, el usuario puede corregirlas)

- **Qué Tauri se mide:** la 0.2.3 instalada no tiene `--measure-queries`. Se compila la app Tauri **desde esta rama**
  (0.2.3 + el argumento de medición + la feature `tauri-app`) en una carpeta temporal fuera de `versiones/`, y esa
  es la que se compara con GPUI en los tres momentos. Para mostrar que separar la feature no cambió nada, la 0.2.3
  instalada se mide también, **solo en reposo**, y tiene que dar lo mismo que la de la rama (dentro del ruido). El
  argumento llega a `main.tsx` por un comando nuevo detrás de la feature. Durante la medición, `APP_VERSIONS_HOME`
  apunta a una carpeta vacía para que el chequeo de actualizaciones no corra.
- **Memoria de la GPU:** en esta GPU Intel integrada la memoria de video sale de la RAM y PSS no la ve toda. El
  script lee además los `drm-*` de `/proc/<pid>/fdinfo` de cada proceso del árbol y los informa en una columna
  aparte («GPU»), y una columna «total» = PSS + GPU. El criterio del 40 % se aplica sobre ese total.
- **Si GPUI no anda en esta PC:** se prueba en orden `gpui` 0.2.2, un rev fijo de Zed y un fork (`fc-gpui` u otro
  que dibuje con wgpu/Vulkan en Linux). Si en **un día de trabajo** ninguno abre una ventana que dibuje, se para y
  el informe dice que no es viable hoy y por qué. Primer hito del plan: una ventana GPUI vacía que abra en esta PC,
  antes de separar el motor de Tauri.

## Lo que queda para el constructor

- Cómo partir `commands.rs` / `updates.rs` para la feature, mientras la app Tauri quede igual.
- Si `gpui` 0.2.2 alcanza o hace falta un rev de Zed; si se usa `gpui-component`.
- Fuente: la que resuelva fontconfig para `system-ui` en esta PC (la que usa hoy el WebView), para que las capturas
  se parezcan.
- Detalles de la lista virtual (alto de fila, scroll), mientras se vea como `FileList.tsx`.
- Cómo detecta el script que el índice está «al día» en cada app.
