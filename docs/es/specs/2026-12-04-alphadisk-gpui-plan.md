# AlphaDisk con GPUI (pantalla de Buscar, para medir): plan

> **Para agentes:** SUB-SKILL REQUERIDA: superpowers:subagent-driven-development (recomendada) o
> superpowers:executing-plans para ejecutar este plan tarea por tarea. Los pasos usan casillas (`- [ ]`).

**Meta:** un ejecutable `alphadisk-gpui` (Linux) con la pestaña Buscar sobre el motor real, y un script que lo mide
contra la app Tauri (RAM, CPU, GPU, tamaño) para decidir si GPUI vale la pena.

**Arquitectura:** `alphadisk_lib` gana la feature `tauri-app` (por defecto) que encierra todo lo de Tauri; el crate
nuevo `gpui-app/` depende de la lib sin esa feature, implementa `engine::Sink` hacia la ventana GPUI y pasa a Rust la
lógica pura del frontend de Buscar (formatos, celdas, discos, `tipo:`). `scripts/measure-gpui.mjs` corre las apps
con una copia de los datos y lee `/proc`.

**Tecnología:** Rust (rustup, `~/.cargo/bin`), `gpui` 0.2.2 de crates.io (escalera de respaldo en la tarea 1),
Node 22 para el script, vitest/`node --test` para pruebas de JS.

**Diseño:** `docs/es/specs/2026-12-04-alphadisk-gpui-design.md` (leerlo antes de empezar; manda sobre este plan).

## Restricciones globales

- Rama `gpui`, **local**: nada de `git push`. Nunca correr `release.mjs` ni `build-release.sh` en esta rama.
- No tocar `~/.local/share/AlphaDisk` (datos reales) ni `~/.local/share/AlphaDisk/versiones/`: las mediciones usan
  copias en el scratchpad o en `/tmp`, con `ALPHADISK_DATA_DIR`.
- Cargo: `PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=2`, siempre en primer plano.
- Sudo: nunca desde la sesión. Un script `.sh` que se lanza en una ventana nueva de Ptyxis
  (`ptyxis --new-window -- bash <script>`) y el usuario escribe la contraseña ahí.
- El motor no cambia de comportamiento. Lo que se mueve de `commands.rs` se mueve tal cual.
- Colores y medidas de `src/styles.css` (`--bg #0e0e10`, `--lift #18181b`, `--lift-2 #1f1f24`, `--fg #ececef`,
  `--fg-2 #b6b6be`, `--fg-dim #86868f`, `--fg-faint #56565f`, `--ok #3dd68c`, `--warn #f5a524`, `--danger #f31260`,
  `--pad 28px`), colores de categoría de `src/categories.ts`, `ANALYZING_COLOR #3F3F46`, `FREE_COLOR #1E1E22`.
- Ventana 1200×780 (mínimo 720×480), como `lib.rs`.
- Tamaños base 1024 «KB/MB/GB/TB», números `es-UY` («54,6 GB», «896.109»). Textos visibles en español,
  comentarios y nombres de archivo en inglés.
- Commits: asunto corto en español, cierre `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` y
  `Claude-Session: d67d5dfb-ac6a-43f8-ab87-cb83e095f333`.
- Criterio de decisión (del usuario): GPUI convence con **≥ 40 % menos de RAM total (PSS + GPU)** que la app Tauri
  en reposo y buscando, mediana de 3 corridas. CPU (> 10 % peor = contra) y tamaño solo informan.

## Foco de revisión

1. **Búsqueda mientras el índice cambia:** `/` cambia todo el tiempo; con `changed` cada 500 ms la lista se
   refresca como mucho cada 1,5 s y de a una búsqueda por vez (si no, una búsqueda lenta nunca termina). Prueba en
   la tarea 4.
2. **Índice reemplazado (`reset`, R6):** las filas viejas vuelven `deleted`; la lista se rehace y la selección no
   apunta a una fila que ya no existe. Prueba en la tarea 4.
3. **Cuadro vacío ↔ con texto:** borrar el texto vuelve a los 100 más grandes sin mostrar resultados de la búsqueda
   anterior que llegan tarde (generación). Prueba en la tarea 4.
4. **Proceso de la app Tauri que muere o se cuelga en la medición:** el script no deja procesos sueltos (cierra por
   PID todo el árbol, también `WebKitWebProcess`) y marca la corrida como fallida. Prueba en la tarea 6.
5. **Volúmenes con 0 de capacidad o sin indexar:** `free_percent`/`allocate_cells` no dividen por cero y el disco
   no indexado no se puede elegir. Prueba en la tarea 3.

---

### Tarea 1: Ventana GPUI que abre en esta PC (hito de viabilidad)

**Archivos:**
- Crear: `scripts/linux-gpui-deps.sh` (sudo, se lanza en Ptyxis)
- Crear: `gpui-app/Cargo.toml`, `gpui-app/src/main.rs`
- Modificar: `.gitignore` (`gpui-app/target/`)

**Interfaces:**
- Produce: crate `alphadisk-gpui` (bin `alphadisk-gpui`), con `[profile.release]` igual al de
  `src-tauri/Cargo.toml` (`opt-level = 3`, `lto = true`, `codegen-units = 1`, `strip = true`).
- Produce: receta de captura de pantalla de una ventana GPUI (anotada en `gpui-app/README.md`), que usan las
  tareas 5 y 7.

- [ ] **Paso 1:** `scripts/linux-gpui-deps.sh`: `apt-get install -y` de `libxkbcommon-x11-dev libvulkan-dev
  libwayland-dev libxcb1-dev libfontconfig-dev libfreetype-dev x11-apps imagemagick` (lo que falte), con `set -e`,
  un mensaje final y `read` para que la ventana no se cierre. Lanzarlo con `ptyxis --new-window -- bash
  scripts/linux-gpui-deps.sh` y esperar a que el usuario diga que terminó.
- [ ] **Paso 2:** `main.rs` mínimo: `Application::new().run(...)` abre una ventana 1200×780 titulada
  «AlphaDisk (GPUI)» con fondo `#0e0e10` y el texto «Buscar» en `#ececef`.
- [ ] **Paso 3:** `cargo build --release` en `gpui-app/` y abrirla en la sesión Wayland real.
  Esperado: la ventana se ve con el texto. Si 0.2.2 no compila o no dibuja: probar un rev fijo de
  `zed-industries/zed` (`gpui = { git, rev }`), y después un fork que dibuje con wgpu/Vulkan en Linux
  (`fc-gpui`). Anotar en `gpui-app/README.md` qué versión quedó y por qué. **Si en un día ninguna dibuja: parar,
  escribir `docs/es/Verification-gpui.md` con «no viable hoy» y los errores, y avisar al usuario.**
- [ ] **Paso 4:** receta de captura: con `Xvfb :99 -screen 0 1200x780x24` + `WAYLAND_DISPLAY=` vacío +
  `DISPLAY=:99` + `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json` (lavapipe), `xwd -root | convert xwd:-
  out.png`. Si GPUI no usa X11 ahí, otra receta que funcione; anotarla.
- [ ] **Paso 5:** commit «Ventana GPUI mínima para AlphaDisk».

### Tarea 2: La lib sin Tauri (feature `tauri-app`)

**Archivos:**
- Modificar: `src-tauri/Cargo.toml` (`tauri` y `tauri-build` opcionales; `[features] default = ["tauri-app"]`,
  `tauri-app = ["dep:tauri", "dep:tauri-build"]`)
- Modificar: `src-tauri/build.rs` (`tauri_build::try_build` solo con `CARGO_FEATURE_TAURI_APP`; `build_info()`
  siempre)
- Modificar: `src-tauri/src/lib.rs` (`commands`, `run` y lo que use `tauri` detrás de `#[cfg(feature = "tauri-app")]`)
- Modificar: `src-tauri/src/updates.rs` (`start` y los `#[tauri::command]` detrás de la feature; lo puro queda)
- Modificar: `src-tauri/src/main.rs` (si no compila sin la feature: `required-features` del bin)
- Crear: `src-tauri/src/views.rs` (lo de `commands.rs` que no es Tauri y usa Buscar)

**Interfaces:**
- Produce: `alphadisk_lib::views::top_rows(e: &Engine, letter: &str, limit: usize) -> Vec<EntryRow>` (movida
  desde `commands.rs`, misma lógica; `commands.rs` la reexporta o la llama).
- Produce: con `default-features = false` quedan públicos `engine::{Engine, Sink}`, `model::*`, `paths::data_dir`,
  `settings`, `shell::reveal_unelevated`, `categories`, `views`.

- [ ] **Paso 1:** prueba de que no entra Tauri:
  `cargo tree --no-default-features -e normal -i tauri` en `src-tauri/`. Esperado ahora: lo encuentra (falla
  la meta).
- [ ] **Paso 2:** hacer la separación.
- [ ] **Paso 3:** verificar, en `src-tauri/`:
  - `cargo tree --no-default-features -e normal -i tauri` → «did not match any packages» (o error equivalente: no
    está);
  - `cargo test --no-default-features --lib` → pasa;
  - `cargo test` (con la feature) → pasa, mismos tests que antes más los que haya;
  - en la raíz, `npx tauri build --no-bundle` → compila `src-tauri/target/release/alphadisk`.
- [ ] **Paso 4:** commit «La lib de AlphaDisk compila sin Tauri (feature tauri-app)».

### Tarea 3: Lógica pura de Buscar en Rust

**Archivos:**
- Crear: `gpui-app/src/logic/{mod.rs,format.rs,cells.rs,disks.rs,tipo.rs,cats.rs}` (con `#[cfg(test)]` adentro)
- Modificar: `gpui-app/Cargo.toml` (`alphadisk = { path = "../src-tauri", default-features = false }`)

**Interfaces** (puertos 1:1 de TS; los casos de prueba son los de `src/format.test.ts`, `src/grid/cells.test.ts`,
`src/disks.test.ts`, `src/categories.test.ts`, `src/tabs/top.test.ts`, copiados con sus mismos valores):
- `format::format_size(bytes: u64) -> String`, `format_count(n: u64) -> String`,
  `format_relative(mtime: i64, now: i64) -> String`, `abbreviate_path(dir: &str, home: &str) -> String`
  (`src/format.ts`, versión Linux de `platform.ts`).
- `cells::CellKind { Cat(u8), Analyzing, Free }`; `cells::allocate_cells(by_cat: &[u64], capacity: u64, used: u64,
  indexed: u64, cells: usize, with_free: bool) -> Vec<CellKind>`; `cells::columns_for(width: f32) -> usize`
  (`min(70, max(40, floor(width/14)))`).
- `disks::FreeLevel { Ok, Warn, Low }`, `free_level(free, capacity)`, `free_percent(free, capacity) -> u64`,
  `DiskCard { letter: Option<String>, label: String, capacity, used, free, indexed: bool }`,
  `disk_cards(infos: &[VolumeInfo], statuses: &HashMap<String, VolumeStatus>) -> Vec<DiskCard>`.
- `tipo::has_tipo(text: &str, id: u8) -> bool`, `tipo::toggle_tipo(text: &str, id: u8) -> String`.
- `cats::Cat { label, tag, color: u32, query }`, `cats::category(id: u8) -> &'static Cat` (tabla de
  `src/categories.ts`, sin íconos SVG: el ícono se resuelve en la tarea 5).
- `top::merge_top(pages: Vec<Vec<EntryRow>>, limit: usize) -> Vec<EntryRow>` (`src/tabs/top.ts`).

- [ ] **Paso 1:** escribir los tests (los casos de vitest pasados a `#[test]`), más los del foco 5:
  `free_percent(0, 0) == 0`, `allocate_cells(&[0;10], 0, 0, 0, 280, true)` devuelve 280 `Free` sin pánico.
- [ ] **Paso 2:** `cargo test` en `gpui-app/` → fallan (no existen).
- [ ] **Paso 3:** implementar los puertos.
- [ ] **Paso 4:** `cargo test` → pasan.
- [ ] **Paso 5:** commit «Lógica de Buscar en Rust para la versión GPUI».

### Tarea 4: Estado de Buscar y puente con el motor

**Archivos:**
- Crear: `gpui-app/src/search.rs` (estado y reglas de refresco, sin GPUI: probable con tests)
- Crear: `gpui-app/src/bridge.rs` (`Sink` → canal → ventana; arranque del motor como `lib.rs::run`)

**Interfaces:**
- `bridge::Event { Progress(VolumeStatus), Changed(String), Reset(String) }`;
  `bridge::ChannelSink(async_channel::Sender<Event>)` implementa `engine::Sink` (o `std::sync::mpsc` + un
  temporizador de 100 ms del lado GPUI, a elección).
- `bridge::start(args: &[String]) -> (Arc<Engine>, Receiver<Event>)`: `paths::data_dir()` (respeta
  `ALPHADISK_DATA_DIR`), `--bench <archivo>` como `lib.rs::bench_path`, `Engine::new(dir, sink, false)`,
  `set_bench`, `start()`. Sin lock de instancia única.
- `search::SearchState { query: String, sort: SortKey, gen: u64, total: u64, rows: Vec<EntryRow>, selected: usize,
  pending: bool, dirty: bool, last_run_ms: u64 }` con:
  - `fn on_query(&mut self, q: String) -> Action` (texto nuevo: búsqueda ya, o top si quedó vacío),
  - `fn on_changed(&mut self, now_ms: u64) -> Action` (respeta 1.500 ms y una sola búsqueda en vuelo),
  - `fn on_result(&mut self, gen: u64, page: SearchPage)` (descarta generaciones viejas),
  - `fn on_reset(&mut self, letter: &str) -> Action` (rehace; la selección se ajusta a `rows.len()`),
  - `enum Action { None, Search { q: String, sort: SortKey }, Top, Later { at_ms: u64 } }`.
- Las búsquedas corren en `cx.background_executor()` con `Engine::search` / `views::top_rows` (por cada letra
  indexada, después `merge_top(…, 100)`) / `Engine::page(gen, offset, 200)`.

- [ ] **Paso 1:** tests de `search.rs`:
  - `changed_within_1500ms_waits` (dos `on_changed` a 0 y 400 ms → el segundo da `Later { at_ms: 1500 }`),
  - `one_search_in_flight` (con `pending`, `on_changed` no lanza otra),
  - `late_result_of_old_query_is_dropped` (`on_query("a")`, `on_query("")`, llega el resultado de "a" → filas
    siguen siendo las del top),
  - `reset_clamps_selection` (selección 50, reset, resultado con 10 filas → `selected == 9`).
- [ ] **Paso 2:** `cargo test search` → fallan.
- [ ] **Paso 3:** implementar `search.rs` y `bridge.rs`.
- [ ] **Paso 4:** `cargo test` → pasan. Prueba a mano: `alphadisk-gpui` con un `ALPHADISK_DATA_DIR` copia de los
  datos imprime (temporalmente, `eprintln!`) los eventos y la cantidad de filas de una búsqueda fija; sacar el
  `eprintln!` después.
- [ ] **Paso 5:** commit «Estado de Buscar y puente con el motor (GPUI)».

### Tarea 5: La pantalla

**Archivos:**
- Crear: `gpui-app/src/ui/{mod.rs,theme.rs,titlebar.rs,header.rs,input.rs,grid.rs,legend.rs,disks.rs,list.rs,footer.rs}`
- Modificar: `gpui-app/src/main.rs` (vista raíz `AppView` que junta todo)

**Interfaces:**
- `theme.rs`: constantes de color de las restricciones globales y tamaños: título 14 px peso 500, cifras de disco
  22 px peso 600, etiquetas 11,5 px, leyenda 12,5 px, fila de lista 56 px (`ROW_H`), cuadro de búsqueda 42 px de
  alto, radio 8 px, `--pad` 28 px.
- `input.rs`: cuadro de texto de una línea (sobre el ejemplo `input.rs` de GPUI: escribir, borrar, flechas,
  selección, pegar, Ctrl+A), siempre con foco; emite `on_change(String)`.
- `list.rs`: `uniform_list` de `SearchState.rows`; pide la página siguiente (`Engine::page`) al acercarse al final.
- Comportamiento exacto: ver «Qué se ve» en el diseño (orden: barra de pestañas, encabezado, cuadro, grilla,
  leyenda, discos, cabecera de la lista con «N resultados» u «Los N archivos más grandes» y «ordenar por», lista,
  barra de atajos con `v<versión>-gpui`). ↑↓ mueve, ↵ llama `shell::reveal_unelevated(ruta)` en segundo plano. Clic
  en la leyenda: `toggle_tipo` sobre el cuadro. Clic en un disco indexado o en el menú: cambia la letra elegida
  (grilla, leyenda y top). Íconos de categoría: un cuadrado de color de 8 px (los SVG quedan afuera; lo dice el
  informe).
- Fuente: la que da `fc-match system-ui` en esta PC.

- [ ] **Paso 1:** armar las vistas en ese orden, compilando y mirando la ventana a cada paso.
- [ ] **Paso 2:** captura con la receta de la tarea 1 a 1200×780 con una búsqueda fija (`tipo:video`) y la misma
  búsqueda en la app Tauri (la demo: `chromium --headless=new --screenshot … demo.html?tab=search&q=tipo%3Avideo`
  con Vite en 1431, como en la sesión de hoy). Guardarlas en el scratchpad, mirarlas lado a lado y corregir lo que
  difiera en orden, tamaños o colores.
- [ ] **Paso 3:** `cargo test` pasa; `cargo build --release` sin warnings nuevos.
- [ ] **Paso 4:** commit «Pantalla de Buscar en GPUI».

### Tarea 6: Búsquedas de medición y el script

**Archivos:**
- Modificar: `src-tauri/src/commands.rs` (comando `measure_queries() -> Option<Vec<String>>`, detrás de la feature;
  lee `--measure-queries <archivo>` de los argumentos) y registrarlo en `lib.rs`
- Modificar: `src/api.ts` (`measureQueries()`), `src/tabs/SearchTab.tsx` o `src/App.tsx` (si hay lista: cuando
  algún volumen está `ready`, escribe cada búsqueda en el cuadro cada 2 s con `setFilter("search", q)`; al
  terminar, vacía el cuadro)
- Modificar: `gpui-app/src/main.rs` (mismo argumento, mismo ritmo, escribe en el cuadro)
- Crear: `scripts/measure-queries.txt` (12 búsquedas fijas: `a`, `e`, `txt`, `tipo:video`, `tamaño:>100mb`,
  `fecha:semana`, `en:Descargas`, `.rs`, `node_modules`, `config`, `ext:pdf`, `lib`)
- Crear: `scripts/measure-lib.mjs` + `scripts/measure-lib.test.mjs` (`node --test`)
- Crear: `scripts/measure-gpui.mjs`

**Interfaces:**
- `measure-lib.mjs`: `processTree(rootPid) -> number[]` (por `PPid` de `/proc/*/status`), `pssKb(pid)` (de
  `smaps_rollup`, línea `Pss:`), `rssKb(pid)`, `gpuKb(pid)` (suma de `drm-total-*` o, si no hay, de
  `drm-memory-*` en `/proc/<pid>/fdinfo/*`, contando cada `drm-client-id` una vez), `cpuTicks(pid)` (campos 14+15
  de `/proc/<pid>/stat`), `median(xs)`, `summarize(samples) -> { pss, gpu, total, cpuPct }` por fase.
- `measure-gpui.mjs [--runs 3]`: para cada app (`tauri` = `src-tauri/target/release/alphadisk` de la rama,
  copiado a `/tmp/alphadisk-measure/tauri/`; `gpui` = `gpui-app/target/release/alphadisk-gpui`; `tauri-0.2.3` =
  `~/.local/share/AlphaDisk/versiones/0.2.3/alphadisk`, solo reposo): copia `~/.local/share/AlphaDisk/` sin
  `webview*` a una carpeta temporal nueva, lanza con `ALPHADISK_DATA_DIR`, `APP_VERSIONS_HOME=<carpeta vacía>`,
  `--bench <tmp>/bench.jsonl` y `--measure-queries scripts/measure-queries.txt` (no a la 0.2.3); espera la línea
  `"event":"index / walk"` en el bench (tope 120 s) + 5 s; fases: **reposo** 60 s (las búsquedas empiezan recién
  después: el script crea el archivo de búsquedas en ese momento o la app espera la señal; a elección, pero la
  fase reposo no puede tener búsquedas), **búsqueda** 12 × 2 s, **después** 30 s; muestrea cada 1 s.
  Cierra con SIGTERM al PID raíz y SIGKILL a todo el árbol a los 5 s. Escribe
  `/tmp/alphadisk-measure/results.json` y una tabla Markdown por stdout. Tamaños: `stat` del ejecutable y `ldd`
  con el tamaño de cada biblioteca que una app usa y la otra no.

- [ ] **Paso 1:** `scripts/measure-lib.test.mjs` con `/proc` simulado (carpeta temporal con archivos de
  ejemplo): `processTree` encuentra nietos (como `WebKitWebProcess`), `gpuKb` no cuenta dos veces el mismo
  `drm-client-id`, `median([3,1,2]) === 2`, `summarize` da `total = pss + gpu`. Y el foco 4: `killTree(pid)`
  sobre un `sleep` con un hijo deja los dos muertos.
- [ ] **Paso 2:** `node --test scripts/measure-lib.test.mjs` → falla; implementar; → pasa.
- [ ] **Paso 3:** el argumento en las dos apps; `cargo test` (src-tauri, con y sin feature), `npx tsc --noEmit`,
  `npx vitest run` pasan; `npx tauri build --no-bundle` compila.
- [ ] **Paso 4:** corrida corta de prueba: `node scripts/measure-gpui.mjs --runs 1`. Esperado: tabla con las tres
  filas y sin procesos sueltos después (`pgrep -f alphadisk` vacío).
- [ ] **Paso 5:** commit «Script para medir AlphaDisk Tauri contra GPUI».

### Tarea 7: Medir e informar

**Archivos:**
- Crear: `docs/es/Verification-gpui.md`
- Modificar: `CLAUDE.md` (sección corta «Rama gpui»: qué es, cómo compilar y medir, resultado)

- [ ] **Paso 1:** cerrar AlphaDisk si está abierta (preguntando al usuario) y correr
  `node scripts/measure-gpui.mjs --runs 3` con la PC quieta.
- [ ] **Paso 2:** comprobar el control: `tauri-0.2.3` y `tauri` en reposo dan lo mismo dentro del rango
  mínimo–máximo; si no, investigarlo antes de seguir.
- [ ] **Paso 3:** escribir el informe: tabla por fase (PSS, GPU, total, CPU %; mediana, mín., máx.), tamaños
  (ejecutable y bibliotecas propias), cómo se midió, qué le falta a la versión GPUI (7 pestañas, íconos, marcas,
  papelera…), capturas lado a lado (de la tarea 5), y el veredicto con el criterio del usuario (≥ 40 % menos de RAM
  total en reposo y buscando) más qué significa para AlphaTerm.
- [ ] **Paso 4:** commit «Mediciones de AlphaDisk GPUI contra Tauri».
