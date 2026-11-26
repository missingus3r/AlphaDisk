# AlphaDisk — plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Construir AlphaDisk 0.1.0, un buscador de archivos instantáneo con vista de uso de disco para Windows,
con la interfaz de `Desktop\2026-11-23 15_09_28-Greenshot.png`.

**Architecture:**
- Rust (Tauri 2) mantiene un índice en memoria por volumen, con la forma de *struct-of-arrays*.
- Ese índice lo llena una de dos fuentes:
  - **modo rápido:** MFT + USN journal, cuando la app corre como admin;
  - **modo lento:** recorrido de carpetas + `ReadDirectoryChangesW`, sin admin.
- El índice se guarda en disco y responde comandos de búsqueda y de pestañas.
- Solid dibuja la grilla, la lista virtualizada y las pestañas, y escucha los eventos de progreso.

**Tech Stack:**
- Backend: Tauri 2.12, Rust 1.99 (edition 2021), rayon 1, memchr 2, notify 8.2, winreg 0.56,
  windows 0.62 (misma familia que el `windows-core 0.62` de AlphaTerm).
- Interfaz: Vite 8.3.8 + TypeScript 7.0.2 + SolidJS 1.9.19.
- Tests: vitest 5.1.0; en Rust, tempfile 3 y flate2 1 como dev-dependencies.

**Spec:** `docs/es/specs/2026-11-24-alphadisk-design.md`. Leerlo antes de cada tarea: este plan se apoya en él.

## Global Constraints

**Identidad del programa**
- Nombre `AlphaDisk`; exe `alphadisk.exe`; crate `alphadisk`, lib `alphadisk_lib`; identificador Tauri
  `uy.alphadisk.app`; versión inicial `0.0.0` (la primera release la sube a 0.1.0).

**Rutas de datos**
- Datos en `%LOCALAPPDATA%\AlphaDisk\`: `settings.json`, `index\<serie-hex>.bin`, `webview\` (sin admin) y
  `webview-admin\` (elevado).
- `ALPHADISK_DATA_DIR` reemplaza esa carpeta (pruebas).
- Instalación en `%LOCALAPPDATA%\AlphaDisk\versiones\<v>`. Sin tarea programada.

**Elevación y disco**
- Manifiesto `asInvoker`. Al abrir sin elevación, la app se relanza con `runas`.
- `ALPHADISK_NO_ELEVATE=1` o `--no-elevate` lo evitan: usarlo siempre en desarrollo y en los tests.
- El entorno **no pasa** al proceso elevado: todo lo que deba llegarle va por argumentos (`--cdp-port N`,
  `--bench <archivo>`, `--replace`).
- El disco se abre solo para lectura. Lo único que modifica archivos del usuario es la papelera.

**Papelera**
- `IFileOperation` con `FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING`.
- Nunca borrar para siempre, nunca vaciar la papelera, nunca ejecutar desinstaladores.
- Abrir archivos y mostrarlos en el Explorador **siempre sin elevación** (`IShellDispatch2::ShellExecute`
  del shell del escritorio). Si falla, avisar; nunca caer a un `ShellExecute` elevado.

**Metas de rendimiento**
- Índice completo de C: por MFT en < 15 s.
- Datos en pantalla con el índice guardado en < 2 s.
- Búsqueda p95 < 50 ms con 1,5 M de entradas.
- Cambio en el disco visible en < 2 s.
- Índice < 150 MB para 1,5 M de entradas; app completa < 400 MB.

**Tiempos**
- `index-progress` como mucho 10 por segundo por volumen; `index-changed` como mucho cada 500 ms.
- Páginas de 200 filas.
- Índice guardado al cerrar y cada 10 min. Sin USN journal: reindexado cada 10 min. Google Drive: nueva
  pasada cada 15 min si los cambios en vivo fallan.

**Interfaz**
- Grilla de 7 filas y 40 a 70 columnas según el ancho.
- Umbrales de Limpieza: temporales > 1 día, Descargas ≥ 90 días, dependencias ≥ 60 días.
- Tamaños en base 1024 con etiquetas «KB/MB/GB/TB»; números y decimales en `es-UY` («54,6 GB»,
  «896.109»).
- **Estilo visual (pedido del usuario, 25/11): limpio, «flat design 2.0», sin tanta caja.**
  - Nada de cajas ni bordes alrededor de secciones, tarjetas o paneles. Se separa con espacio, tamaño y
    peso de letra.
  - Colores planos, sin degradados, y como mucho una sombra muy suave en lo que flota (menús, modal).
  - Cuadro de búsqueda sin contorno: fondo apenas más claro que el de la app o solo una línea abajo. Se
    realza al tener foco.
  - Filas de lista sin tarjeta ni separador marcado. La barra fina proporcional es el único adorno.
  - Pestañas como texto: la activa con más peso y una marca chica; sin «pastillas» con borde.
  - Botones planos (texto, o un fondo de color sólido para la acción principal), sin borde.
  - La grilla de cuadraditos es el elemento con más color; todo lo demás, sobrio.
  - La captura es la guía del orden de las zonas, no de los bordes.
  - En las tareas de interfaz, cargar la skill `frontend-design:frontend-design`.
- Todos los textos visibles en español dentro de `t()`/`k()` (módulo copiado de AlphaTerm). Comentarios y
  nombres de archivo en inglés.
- Nunca `window.confirm`: usar `askConfirm`. Nunca atajos con Ctrl+Alt.

**Identificadores estables**
- Los ids de entrada **no se reutilizan** mientras la app está abierta. Las bajas quedan marcadas y se
  compactan solo al cargar un índice guardado.

**Entorno de trabajo**
- Rust fuera del PATH. Comando de tests de Rust, abreviado **R** en este plan:
  `cd src-tauri && PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=2 cargo test` (Git Bash), siempre en
  primer plano.
- Interfaz: `npx vitest run <archivo>` y `npx tsc --noEmit`.
- Pasos marcados **(UAC: a mano)**: se corren con `node scripts/run-elevated.mjs …` (tarea 8) y el usuario acepta
  el aviso de Windows. Avisarle en el chat antes.

**Commits**
- Asunto corto en español.
- Autor `missingus3r <17792815+missingus3r@users.noreply.github.com>`, ya configurado en el repo.
- Cierre:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` y
  `Claude-Session: https://claude.ai/code/session_01Ct6meWDhzN8dQQsTXR4dt2`.

## Review Focus

1. **Unicode y rutas largas** (ñ, tildes, emojis, más de 260 caracteres): se buscan sin distinguir mayúsculas
   («AÑO» encuentra «año»), y se muestran, abren y mandan a la papelera bien. Tests: tarea 4
   `match_unicode_case_insensitive`, tarea 8 (nombre `año-ñandú-😀.txt` en la imagen), tarea 14
   `recycle_long_unicode_path`.
2. **El índice cambia mientras se pagina o se mira una pestaña:** las filas de entradas borradas llegan con
   `deleted: true`, nunca con datos de otro archivo y nunca con pánico. Test: tarea 10
   `page_after_remove_marks_deleted`.
3. **La app muere a mitad de guardar el índice:** al abrir, el archivo roto se descarta y se reindexa.
   Tests: tarea 11 `truncated_snapshot_is_rejected` y `corrupted_byte_is_rejected`.
4. **Disco raro** (registros MFT corruptos o truncados, carpetas sin permiso, junctions en bucle): se
   saltean y se cuentan, nunca cuelgan el indexado. Tests: tarea 7 `truncated_records_never_panic`, tarea 3
   `walk_skips_junction_loop` y `walk_marks_no_access_dirs`.
5. **Búsquedas enormes y tipeo rápido** (una letra sobre 1,5 M): cada tecla cancela la anterior y solo la
   última generación devuelve páginas. Tests: tarea 4 `search_cancel_returns_none` y el benchmark ignorado,
   tarea 5 `rapid_searches_only_latest_gen_pages`.

---

## Mapa de archivos

```
AlphaDisk/
  package.json, index.html, vite.config.ts, vitest.config.ts, tsconfig.json   (copiados de AlphaTerm)
  build-release.bat, CLAUDE.md, .gitignore, .gitattributes
  scripts/  run-elevated.mjs, make-ntfs-fixture.mjs, cdp.mjs, release.mjs, install.mjs
  src/
    main.tsx, App.tsx, styles.css
    i18n/index.ts            t(), k() (copiado de AlphaTerm, sin traducciones todavía)
    widgets/confirm.ts, ConfirmModal.tsx
    model.ts                 espejo TS de los tipos compartidos (abajo)
    api.ts                   invoke() tipado + escuchas de eventos
    categories.ts            ids, etiquetas y colores
    format.ts                tamaños, números, fechas relativas, rutas abreviadas
    keys.ts                  atajos de teclado → acciones (puro)
    grid/cells.ts, grid/Grid.tsx
    list/FileList.tsx, list/group.ts
    TitleBar.tsx, Header.tsx, Legend.tsx, ShortcutBar.tsx, HelpOverlay.tsx, DrivePicker.tsx, actions.ts
    tabs/ SearchTab, LargeTab, FoldersTab, TypesTab, ProjectsTab, CleanupTab, AppsTab (.tsx)
  src-tauri/
    Cargo.toml, build.rs, windows-app-manifest.xml, tauri.conf.json, capabilities/default.json, icons/
    src/
      main.rs, lib.rs          arranque, relanzado elevado, ventana, comandos
      paths.rs                 carpeta de datos y de WebView2
      single_instance.rs       mutex con nombre + traer al frente
      model.rs                 tipos compartidos (serde camelCase)
      categories.rs            categoría por extensión y por ubicación
      index/mod.rs             Index (struct-of-arrays), totales, altas/bajas en vivo
      index/walk.rs            fuente de recorrido + cambios por ruta
      index/mft/{mod,boot,runlist,record,reader,live,usn}.rs
      index/reconcile.rs       aplicar un registro MFT fresco al índice
      index/snapshot.rs        guardar/cargar + plan de arranque
      testutil.rs              fake_index() para tests
      query.rs, search.rs
      volumes.rs, settings.rs, engine.rs, commands.rs
      elevation.rs, shell.rs, protected.rs
      tabs/{large,types,folders,projects,cleanup,apps}.rs
    tests/ mft_fixture.rs, live_c.rs, fixtures/ntfs-small.img.gz, fixtures/ntfs-small.expected.json
```

## Tipos compartidos (Rust `model.rs` ↔ TS `model.ts`, serde `camelCase`)

```rust
#[repr(u8)] pub enum Category { Video=0, Images=1, Docs=2, Dev=3, Models=4, Apps=5, AppData=6, Archives=7, System=8, Other=9 }
pub const CATEGORY_COUNT: usize = 10;
pub enum Mode { Mft, Walk }                                   // "mft" | "walk"
pub enum Phase { Loading, Scanning, Building, CatchingUp, Ready, Error }
pub enum SortKey { Match, Name, Size, Date, Path }
pub struct EntryRow { key: u64 /* (vol_idx<<32)|id */, id: u32, name: String, dir: String, is_dir: bool,
  size: u64, alloc: u64 /* carpetas: del subárbol */, mtime: i64 /* unix s */, cat: u8 /* carpetas: categoría dominante */,
  volume: String /* "C:" */, cloud: bool, deleted: bool }
pub struct VolumeInfo { letter: String, label: String, fs: String, capacity: u64, free: u64, cloud: bool, selected: bool }
pub struct VolumeStatus { letter: String, mode: Mode, phase: Phase, files: u64, bytes: u64, by_cat: [u64; 10],
  capacity: u64, free: u64, up_to_date: bool, error: Option<String> }
pub struct AppStatus { elevated: bool, first_run: bool, volumes: Vec<VolumeStatus> }
pub struct SearchPage { gen: u64, total: u64, rows: Vec<EntryRow> }
```

Categorías en la interfaz (`categories.ts`, etiqueta con `k()`, color):

| id | Etiqueta | Color |
|---|---|---|
| 0 | Video y audio | `#A855F7` |
| 1 | Imágenes | `#EC4899` |
| 2 | Documentos | `#EAB308` |
| 3 | Desarrollo | `#22C55E` |
| 4 | Modelos IA | `#F97316` |
| 5 | Apps | `#38BDF8` |
| 6 | Datos de apps | `#6366F1` |
| 7 | Comprimidos | `#14B8A6` |
| 8 | Sistema | `#64748B` |
| 9 | Otros | `#8B8B93` |

Estados de la grilla: Analizando `#3F3F46` (con brillo animado) y Libre `#1E1E22`. Fondo de la app
`#0E0E10`.

**Pestañas** (`TabId`, etiqueta, título del encabezado):

| TabId | Etiqueta | Título |
|---|---|---|
| `search` | Buscar | Buscar |
| `large` | Grandes | Archivos grandes |
| `folders` | Carpetas | Carpetas |
| `types` | Tipos | Tipos de archivo |
| `projects` | Proyectos | Proyectos |
| `cleanup` | Limpieza | Limpieza |
| `apps` | Apps | Apps |

**Comandos Tauri** (mismo nombre en TS):
- `volumes`, `set_volumes`, `status`, `elevate`;
- `search`, `page`;
- `large`, `types`, `folder`, `projects`, `cleanup`, `apps`;
- `open_path`, `reveal_path`, `check_protected`, `recycle`, `open_recycle_bin`, `open_apps_settings`.

**Eventos:** `index-progress` (`VolumeStatus`) e `index-changed` (`{ letter }`).

---

## Hito 1: la app funciona sin admin (modo lento + Buscar)

### Task 1: Esqueleto Tauri + Solid

**Files:**
- Create:
  - interfaz: `package.json`, `index.html`, `vite.config.ts`, `vitest.config.ts`, `tsconfig.json`,
    `src/main.tsx`, `src/App.tsx`, `src/styles.css`, `src/i18n/index.ts`, `src/i18n/index.test.ts`,
    `src/widgets/confirm.ts`, `src/widgets/ConfirmModal.tsx`;
  - backend: `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `src-tauri/windows-app-manifest.xml`,
    `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`, `src-tauri/src/main.rs`,
    `src-tauri/src/lib.rs`, `src-tauri/src/paths.rs`, `src-tauri/src/single_instance.rs`,
    `src-tauri/icons/*`;
  - repo: `.gitignore`, `.gitattributes`, `CLAUDE.md`, `scripts/cdp.mjs`.

**Interfaces:**
- Produces:
  - `paths::data_dir() -> PathBuf`: `ALPHADISK_DATA_DIR` o `%LOCALAPPDATA%\AlphaDisk`;
  - `paths::webview_dir(elevated: bool) -> PathBuf`: `data_dir()\webview` o `\webview-admin`;
  - `single_instance::acquire(wait_ms: u32) -> Option<InstanceGuard>`: mutex `Local\AlphaDisk.uy`;
  - `single_instance::focus_existing()`: busca la ventana por título «AlphaDisk» y la trae al frente;
  - `lib::run()`.
- `scripts/cdp.mjs`:
  - `node scripts/cdp.mjs shot <png>` y `node scripts/cdp.mjs eval "<js>"`, contra
    `http://127.0.0.1:9333/json`, con el WebSocket global de Node 22;
  - la ventana abre CDP si recibe `--cdp-port N`
    (`additional_browser_args("--remote-debugging-port=N")`).

- [ ] **Step 1: Escribir los tests**
  - `src/i18n/index.test.ts`: `t("Cerrar {n} pestañas", { n: 3 }) === "Cerrar 3 pestañas"`.
  - `paths.rs` (`#[cfg(test)]`): `data_dir_respects_env` (con `ALPHADISK_DATA_DIR=C:\x`,
    `data_dir()==PathBuf::from("C:\\x")` y `webview_dir(true)` termina en `webview-admin`).
  - `single_instance.rs`: `second_acquire_fails_while_first_held`. Se usa un nombre de mutex parametrizable
    por test.
- [ ] **Step 2: Correr y ver que fallan.** `npx vitest run src/i18n` y **R** `paths`: FAIL (no compila).
- [ ] **Step 3: Crear el esqueleto**
  - **Interfaz:** copiar de AlphaTerm `vite.config.ts`, `vitest.config.ts`, `tsconfig.json`, `index.html`
    (título AlphaDisk), `src/i18n/index.ts` y `src/widgets/confirm.ts`. Sin carpetas en/pt: el glob queda
    vacío.
  - `package.json`: solo `@tauri-apps/api` 2.12.5, `solid-js` 1.9.19 y las devDependencies de AlphaTerm.
  - `build.rs`: el del manifiesto de AlphaTerm, sin ConPTY, con `ALPHADISK_COMMIT`/`ALPHADISK_BUILT`.
  - Manifiesto: el de AlphaTerm más `<trustInfo>` con `requestedExecutionLevel level="asInvoker"`.
  - `tauri.conf.json`: sin `app.windows`. La ventana se crea en `setup` con `WebviewWindowBuilder`:
    - label `main`, 1200×780, mínimo 720×480;
    - `decorations(false)`, fondo `#0E0E10`;
    - `data_directory(webview_dir(false))`.
  - Capacidades: `core:default`, `core:window:allow-minimize`, `allow-toggle-maximize`, `allow-close` y
    `allow-start-dragging`.
  - Íconos: un SVG de 1024 px con cuadraditos de colores pasado por `npx tauri icon`.
  - Perfiles de Cargo como los de AlphaTerm.
  - `.gitattributes`: `*.bat eol=crlf`.
  - `CLAUDE.md`: estado, cómo correr y la lista de Global Constraints.
  - `App.tsx`: la barra de título vacía con la zona de arrastre y los botones de ventana.
  - `run()`: `single_instance::acquire(0)`; si no lo consigue, llama a `focus_existing()` y sale.
- [ ] **Step 4: Verificar**
  - `npm install`, `npx vitest run`, `npx tsc --noEmit` y **R**: todo PASS.
  - `ALPHADISK_NO_ELEVATE=1 npx tauri dev`: abre una ventana oscura sin marco que se arrastra.
  - Una segunda `alphadisk.exe` trae la primera al frente y se cierra.
- [ ] **Step 5: Commit** `Esqueleto de AlphaDisk (Tauri 2 + Solid)`.

### Task 2: Índice en memoria y categorías

**Files:**
- Create: `src-tauri/src/model.rs`, `src-tauri/src/categories.rs`, `src-tauri/src/index/mod.rs`,
  `src-tauri/src/testutil.rs`.
- Modify: `src-tauri/src/lib.rs` (módulos).

**Interfaces:**
- Produces:

```rust
pub type EntryId = u32;  pub const ROOT: EntryId = 0;  // ROOT = raíz del volumen, nombre "C:" (o la ruta raíz en tests)
pub struct Flags(pub u8); // DIR=1 HIDDEN=2 SYSTEM=4 REPARSE=8 DELETED=16 LINK_SECONDARY=32 NO_ACCESS=64
pub struct NewEntry<'a> { pub parent: EntryId, pub name: &'a str, pub size: u64, pub alloc: u64, pub mtime: i64, pub flags: Flags }
pub struct DirTotals { pub alloc: u64, pub size: u64, pub files: u64, pub by_cat: [u64; CATEGORY_COUNT] }
pub struct ScanProgress { pub files: u64, pub bytes: u64, pub by_cat: [u64; CATEGORY_COUNT] }
impl Index {
  pub fn new(root_name: &str) -> Self;
  pub fn add(&mut self, e: NewEntry) -> EntryId;        // carga masiva: sin totales hasta finalize
  pub fn finalize(&mut self);                           // hijos, categorías (2 pasos), totales
  pub fn insert(&mut self, e: NewEntry) -> EntryId;     // en vivo: mantiene totales
  pub fn remove(&mut self, id: EntryId);                // marca DELETED (con subárbol) y resta
  pub fn update_size(&mut self, id: EntryId, size: u64, alloc: u64, mtime: i64);
  pub fn rename(&mut self, id: EntryId, new_parent: EntryId, new_name: &str);
  pub fn len(&self) -> usize;  pub fn is_live(&self, id: EntryId) -> bool;
  pub fn name(&self, id) -> &str;  pub fn parent(&self, id) -> EntryId;  pub fn size/alloc/mtime(&self, id);
  pub fn flags(&self, id) -> Flags;  pub fn category(&self, id) -> Category;  pub fn ext(&self, id) -> &str; // minúsculas, sin punto
  pub fn path(&self, id) -> String;  pub fn children(&self, dir) -> Vec<EntryId>;
  pub fn find_child(&self, dir, name) -> Option<EntryId>;  pub fn find_path(&self, path: &str) -> Option<EntryId>; // sin distinguir mayúsculas
  pub fn subtree(&self, dir) -> &DirTotals;  pub fn is_ancestor(&self, anc, id) -> bool;  pub fn heap_bytes(&self) -> usize;
}
// categories.rs
pub fn classify_ext(ext_lower: &str) -> Category;
pub fn location_category(path_lower_segments: &[&str]) -> Option<Category>; // reglas de ubicación del spec 5.6
// testutil.rs (#[cfg(test)] pub)
pub fn fake_index(files: &[(&str, u64 /*alloc=size*/, i64 /*mtime*/)]) -> Index; // crea carpetas intermedias; ruta "C:\\..."; llama finalize
```

**Reglas** (spec 5.6):
- Prioridad por ubicación: Sistema > Modelos IA > Desarrollo > Apps > Datos de apps. Después va la
  extensión, en este orden: Video > Imágenes > Documentos > Comprimidos > Apps (`exe dll msi msix`) >
  Desarrollo (código fuente) > Otros.
- Un archivo con extensión de modelo (`gguf safetensors ckpt pt pth onnx tflite mlmodel`) es Modelos IA
  esté donde esté, salvo en Sistema.
- Las entradas `LINK_SECONDARY` se pueden buscar, pero no suman en los totales.

- [ ] **Step 1: Escribir los tests** (en `categories.rs` e `index/mod.rs`)
  - `classify_ext_maps_known_extensions`: `"mp4"`, `"mkv"` y `"mp3"`→Video; `"png"`→Images;
    `"pdf"`→Docs; `"7z"`→Archives; `"gguf"` y `"safetensors"`→Models; `"rs"`→Dev; `"exe"`→Apps;
    `"xyz"` y `""`→Other.
  - `location_rules_override_extension`, con `fake_index` y estas rutas → categoría:

    | Ruta | Categoría |
    |---|---|
    | `C:\Windows\System32\a.dll` | System |
    | `C:\hiberfil.sys` | System |
    | `C:\Program Files\X\intro.mp4` | Apps |
    | `C:\Users\usuario\AppData\Roaming\X\clip.mp4` | AppData |
    | `C:\Users\usuario\AppData\Local\X\m.gguf` | Models |
    | `C:\Users\usuario\.ollama\models\blobs\sha256-1` | Models |
    | `C:\Users\usuario\Desktop\p\node_modules\a.png` | Dev |
    | `C:\Users\usuario\Desktop\video.mp4` | Video |
    | `C:\Users\usuario\Desktop\x.exe` | Apps |
  - `aggregates_sum_subtree_and_categories`: archivos `C:\a\x.mp4` (4096) y `C:\a\b\y.png` (8192). Resultado:
    `subtree(a).alloc==12288`, `files==2`, `by_cat[0]==4096`, `by_cat[1]==8192`, y la raíz igual.
  - `live_updates_keep_aggregates`, sobre el índice anterior, en orden:
    1. `insert` de `C:\a\z.pdf` (4096) → `a` queda en 16384;
    2. `update_size(z, 100, 8192)` → 20480;
    3. `remove(y)` → 12288;
    4. `rename(x, ROOT, "x.mp4")` → `a` queda en 8192 y la raíz en 12288.
  - `remove_dir_removes_subtree`: después de `remove(a)`, `is_live` da false para todo el subárbol.
  - `hardlink_secondary_counts_once`: dos entradas del mismo archivo de 4096, la segunda `LINK_SECONDARY`.
    `subtree(ROOT).alloc==4096` y `len()` cuenta las dos.
  - `path_and_find_path`: `path(y)=="C:\\a\\b\\y.png"` y `find_path("c:\\A\\B\\Y.PNG")==Some(y)`.
  - `#[ignore] heap_under_150mb_for_1_5m_entries`: 1,5 M de nombres de 20 caracteres en promedio y
    `heap_bytes() < 150*1024*1024`.
- [ ] **Step 2: Correr** **R** `index:: categories::`: FAIL.
- [ ] **Step 3: Implementar.**
  - Arenas de nombres UTF-8 (original y en minúsculas con `to_lowercase`), con offsets `u32`.
  - Hijos en formato CSR armado en `finalize`, más un `HashMap<EntryId, Vec<EntryId>>` para las altas en
    vivo.
  - Totales por carpeta en un `Vec` denso indexado por «ordinal de carpeta».
  - Los totales se propagan subiendo por los padres.
- [ ] **Step 4: Correr** **R** `index:: categories::`: PASS. Después
  `… cargo test --release heap_under -- --ignored`: PASS.
- [ ] **Step 5: Commit** `Índice en memoria y categorías`.

### Task 3: Fuente de recorrido (modo lento)

**Files:**
- Create: `src-tauri/src/index/walk.rs`.
- Modify: `src-tauri/Cargo.toml` (rayon, windows, notify, tempfile como dev-dependency).

**Interfaces:**
- Consumes: `Index`, `NewEntry`, `Flags` y `ScanProgress` (tarea 2).
- Produces:

```rust
pub fn scan_walk(root: &Path, root_name: &str, cluster: u64, progress: &dyn Fn(ScanProgress), cancel: &AtomicBool) -> io::Result<Index>;
pub struct PathMeta { pub is_dir: bool, pub size: u64, pub alloc: u64, pub mtime: i64 }
pub fn stat_path(p: &Path, cluster: u64) -> Option<PathMeta>;
pub fn apply_path_changes(idx: &mut Index, root: &Path, changed: &[PathBuf], stat: &dyn Fn(&Path) -> Option<PathMeta>) -> bool;
pub fn watch_walk(root: PathBuf, on_changes: impl Fn(Vec<PathBuf>) + Send + 'static) -> notify::Result<notify::RecommendedWatcher>;
```

- [ ] **Step 1: Escribir los tests** (tempfile)
  - `walk_counts_files_and_sizes`: `a\b\c.txt` (1000 bytes) y `d.bin` (5000), con `cluster=4096`.
    Resultado: `size(c)==1000`, `alloc(c)==4096`, `alloc(d)==8192` y `subtree(ROOT).files==2`.
  - `walk_skips_junction_loop`: `cmd /c mklink /J loop <root>`. La entrada `loop` tiene `REPARSE` y no tiene
    hijos, y el scan termina.
  - `walk_marks_no_access_dirs`: carpeta `locked` con `icacls locked /deny %USERNAME%:(OI)(CI)(RD)`. Queda
    `NO_ACCESS` y el resto se indexa. Al final se restaura con `icacls /remove:d`.
  - `walk_cancels`: con `cancel=true` desde el inicio da `Err(kind==Interrupted)`.
  - `apply_path_changes_add_update_remove`: con un `stat` inyectado, un alta, un cambio de tamaño y una baja
    (stat→None) mueven `subtree(ROOT).alloc` como corresponde.
- [ ] **Step 2: Correr** **R** `walk::`: FAIL.
- [ ] **Step 3: Implementar.**
  - `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` con el prefijo `\\?\`.
  - Pool de rayon que se reparte las carpetas.
  - No entrar en reparse points.
  - `progress` cada 50 000 archivos.
  - `apply_path_changes` vuelve a recorrer la rama si la ruta es una carpeta nueva.
- [ ] **Step 4: Correr** **R** `walk::`: PASS.
- [ ] **Step 5: Commit** `Indexado por recorrido de carpetas`.

### Task 4: Consultas y búsqueda

**Files:**
- Create: `src-tauri/src/query.rs`, `src-tauri/src/search.rs`.
- Modify: `Cargo.toml` (memchr).

**Interfaces:**
- Consumes: `Index` (tarea 2).
- Produces:

```rust
pub struct Clock { pub now: i64, pub utc_offset_secs: i32 }
pub struct Query { /* pub(crate): terms, excludes, phrases, globs, path_terms, exts, cats, min_size, max_size, under, after, before, kind */ }
pub enum Kind { Any, Files, Folders }
pub fn parse(input: &str, clock: &Clock) -> Query;      // nunca falla: lo que no entiende es un término
impl Query { pub fn is_empty(&self) -> bool; pub fn matches(&self, idx: &Index, id: EntryId) -> bool; }
pub fn search(idx: &Index, q: &Query, sort: SortKey, cancel: &dyn Fn() -> bool) -> Option<Vec<EntryId>>; // None = cancelada
```

**Semántica**
- Términos: subcadena del nombre, sin distinguir mayúsculas (Unicode). Con `\` se comparan contra la ruta.
- Comodines: se comparan contra el nombre **completo**.
- `en:X`:
  - si X es un nombre, alguna carpeta ancestro se llama X;
  - si X es una ruta absoluta, esa carpeta es ancestro.
- `fecha:hoy` es desde la medianoche local; `semana`, `mes` y `año` (también `ano`) son 7, 30 y 365 días
  hacia atrás.
- `>AAAA-MM-DD` es desde la medianoche local de ese día.
- Orden `Match`: nombre exacto > prefijo > contiene, según el primer término; los empates van por `alloc`
  de mayor a menor.
- Una consulta vacía no devuelve nada (`Some(vec![])`).

- [ ] **Step 1: Escribir los tests**
  - `parse_terms_and_filters`: `parse("foto ext:jpg;png >1gb en:Desktop -tmp")` → términos `["foto"]`, exts
    `["jpg","png"]`, `min_size==Some(1<<30)`, `under==["desktop"]` y excludes `["tmp"]`.
  - `parse_sizes`: `"<10mb"` → `max_size==10<<20`; `"tamaño:1gb..5gb"` y `"tamano:1gb..5gb"` →
    `(1<<30, 5<<30)`.
  - `parse_dates`: con `Clock{now: 2026-11-25T15:00 UY, offset: -10800}`, `fecha:hoy` →
    `after == 2026-11-25T00:00-03:00`, y `>2026-01-01` → `after == 2026-01-01T00:00-03:00`.
  - `parse_quotes_glob_kind`: `"\"mi archivo\" *.gguf carpeta:"` → la frase, el glob y `Kind::Folders`.
  - `parse_tipo`: `tipo:video` → `[Video]`; `tipo:imágenes` y `tipo:imagenes` → `[Images]`;
    `tipo:xyz` → término `"tipo:xyz"`.
  - `match_unicode_case_insensitive`: «AÑO» encuentra `año-ñandú.txt`.
  - `search_and_terms`: sobre `C:\a\Foto playa.jpg`, `C:\b\foto.png` y `C:\c\otra.jpg`, «foto jpg» da solo
    `Foto playa.jpg`.
  - `search_filters_ext_size_under`: ext, tamaño y `en:` combinados.
  - `search_sort_match_then_size`: buscando «foto.jpg» el orden es `foto.jpg`, después `foto.jpg.bak`
    (prefijo) y después `mi-foto.jpg` (contiene).
  - `search_excludes_deleted`.
  - `search_cancel_returns_none`: un cancel que da true → `None`.
  - `#[ignore] search_1_5m_under_50ms`: 1,5 M de nombres al azar. «e», «foto» y `ext:mp4 >100mb`, 20
    corridas cada una: p95 < 50 ms. Se corre en `--release`.
- [ ] **Step 2: Correr** **R** `query:: search::`: FAIL.
- [ ] **Step 3: Implementar.**
  - Rayon por bloques de 64 k entradas, con los filtros baratos primero y después `memchr::memmem` sobre la
    arena en minúsculas.
  - El cancel se revisa en cada bloque.
  - Orden con `par_sort_unstable_by`.
- [ ] **Step 4: Correr** **R** `query:: search::`: PASS. Después el benchmark en `--release --ignored`: PASS.
- [ ] **Step 5: Commit** `Consultas y búsqueda`.

### Task 5: Motor, volúmenes y comandos (modo lento de punta a punta)

**Files:**
- Create: `src-tauri/src/volumes.rs`, `src-tauri/src/settings.rs`, `src-tauri/src/engine.rs`,
  `src-tauri/src/commands.rs`.
- Modify: `src-tauri/src/lib.rs`.

**Interfaces:**
- Consumes: `scan_walk`, `watch_walk`, `apply_path_changes` (tarea 3) y `parse`, `search` (tarea 4).
- Produces:

```rust
pub fn list_volumes() -> Vec<VolumeInfo>;                 // GetLogicalDrives + DRIVE_FIXED + GetVolumeInformationW + GetDiskFreeSpaceExW
pub fn is_cloud(label: &str, fs: &str) -> bool;            // "Google Drive" (sin distinguir mayúsculas)
pub fn default_selection(vols: &[VolumeInfo]) -> Vec<String>; // "C:" + las de nube
pub struct Settings { pub volumes: Vec<String>, pub first_run_done: bool }  // settings.json; load()/save(data_dir)
pub trait Sink: Send + Sync { fn progress(&self, s: &VolumeStatus); fn changed(&self, letter: &str); }
pub struct Throttle { /* interval */ }  impl Throttle { pub fn new(ms: u64) -> Self; pub fn ready(&mut self, now_ms: u64) -> bool; }
impl Engine {
  pub fn new(data_dir: PathBuf, sink: Arc<dyn Sink>, elevated: bool) -> Arc<Self>;
  pub fn volumes(&self) -> Vec<VolumeInfo>;  pub fn set_volumes(self: &Arc<Self>, letters: Vec<String>);
  pub fn status(&self) -> AppStatus;
  pub fn search(&self, q: &str, sort: SortKey) -> SearchPage;           // sube gen, corta la anterior, guarda ids
  pub fn page(&self, gen: u64, offset: usize, limit: usize) -> Vec<EntryRow>; // [] si gen vieja
  pub fn with_index<R>(&self, letter: &str, f: impl FnOnce(&Index) -> R) -> Option<R>;
  pub fn rows(&self, letter: &str, ids: &[EntryId]) -> Vec<EntryRow>;
  pub fn add_root(self: &Arc<Self>, letter: &str, root: PathBuf, cloud: bool); // tests y modo lento
  pub fn shutdown(&self);
}
```

- **Estado:** cada volumen tiene `RwLock<Index>`. La búsqueda toma lectura y los cambios toman escritura
  por un rato corto.
- **Google Drive:** se indexa después de que C: llegue a `Ready`, con
  `THREAD_MODE_BACKGROUND_BEGIN`. Si el vigía falla, hay nueva pasada cada 15 min. Si la unidad no existe,
  queda en `Phase::Error` con `error: "no disponible"`, y Buscar sigue con el resto.
- **Comandos:** `volumes`, `set_volumes`, `status`, `search(q, sort)` (devuelve las primeras 200), `page`.
  `Sink` de Tauri con los eventos de arriba.

- [ ] **Step 1: Escribir los tests**
  - `is_cloud_detects_google_drive`.
  - `default_selection_picks_c_and_cloud`: con [C: NTFS, G: FAT32 «Google Drive», D: NTFS] da
    `["C:","G:"]`.
  - `throttle_limits_rate`.
  - `engine_indexes_temp_root_and_searches`: `add_root("T:", tmp, false)`, esperar `Ready` (como mucho
    10 s) y `search("foto")` trae una fila con `dir` correcto y `volume=="T:"`.
  - `search_merges_volumes_and_tags_cloud`: dos raíces, una de nube. Llegan filas de las dos y la de nube
    con `cloud==true`.
  - `missing_cloud_volume_is_not_an_error_for_search`.
  - `page_with_stale_gen_is_empty`.
  - `rapid_searches_only_latest_gen_pages`: 50 búsquedas seguidas; solo la última `gen` devuelve páginas.
- [ ] **Step 2: Correr** **R** `engine:: volumes:: settings::`: FAIL.
- [ ] **Step 3: Implementar** y registrar los comandos en `lib.rs`. El motor arranca con los volúmenes de
  `Settings` (o con `default_selection` si es la primera vez).
- [ ] **Step 4: Correr** **R**: PASS.
- [ ] **Step 5: Commit** `Motor de indexado, volúmenes y búsqueda`.

### Task 6: Interfaz base y pestaña Buscar

**Files:**
- Create:
  - `src/model.ts`, `src/api.ts`, `src/categories.ts`, `src/format.ts` (+ `format.test.ts`);
  - `src/grid/cells.ts` (+ `cells.test.ts`), `src/grid/Grid.tsx`, `src/Legend.tsx`;
  - `src/keys.ts` (+ `keys.test.ts`);
  - `src/TitleBar.tsx`, `src/Header.tsx`, `src/list/FileList.tsx`, `src/ShortcutBar.tsx`,
    `src/HelpOverlay.tsx`, `src/DrivePicker.tsx`, `src/tabs/SearchTab.tsx`.
- Modify: `src/App.tsx`, `src/styles.css`.

**Interfaces:**
- Consumes: los comandos y eventos de la tarea 5.
- Produces:

```ts
export function formatSize(bytes: number): string;   // 0→"0 B", 1536→"1,5 KB", 58626355200→"54,6 GB", 255550554112→"238 GB" (sin decimales desde 100)
export function formatCount(n: number): string;      // 896109→"896.109"
export function formatRelative(mtime: number, now: number): string; // "hoy","ayer","hace 2 días","hace 1 semana","hace 3 semanas","hace 1 mes","hace 5 meses","hace 1 año","hace 3 años"
export function abbreviatePath(dir: string, home: string): string;   // "C:\\Users\\usuario\\Desktop" con home "C:\\Users\\usuario" → "~\\Desktop"
export type CellKind = number | "analyzing" | "free";
export function allocateCells(byCat: number[], capacity: number, used: number, indexed: number, cells: number, withFree: boolean): CellKind[];
export type TabId = "search" | "large" | "folders" | "types" | "projects" | "cleanup" | "apps";
export interface KeyInfo { key: string; ctrl: boolean; alt: boolean; shift: boolean }
export type Action = { type: "none" } | { type: "typeToSearch"; text: string } | { type: "move"; by: number } | { type: "reveal" } | { type: "open" }
  | { type: "mark" } | { type: "recycle" } | { type: "focusFilter" } | { type: "focusSearch" } | { type: "group" } | { type: "help" }
  | { type: "tab"; tab: TabId } | { type: "clear" } | { type: "up" };
export function resolveKey(k: KeyInfo, focus: "search" | "list", tab: TabId): Action;
```

**`allocateCells`**
- Método del resto mayor sobre: las categorías ordenadas de mayor a menor, después
  `analyzing = max(0, used - indexed)`, después `free = capacity - used` (solo si `withFree`).
- El total es `capacity`, o la suma si `!withFree`.
- Toda categoría con bytes > 0 recibe al menos 1 celda, que se le saca a la más grande.

**Grilla**
- 7 filas; columnas = `clamp(floor(ancho/14), 40, 70)`.
- Un div por celda con `transition: background-color 400ms`.
- Las celdas «analyzing» llevan una animación de brillo con un desfase según la columna.

**Lista**
- Filas de 56 px y 10 de margen arriba y abajo de lo visible.
- Pide la página siguiente al acercarse al final.

**Encabezado**
- Título de la pestaña y, en grande, `formatSize(capacity-free)`.
- Línea de estado: `t("Analizando… {files} archivos · {size}")`, o «Al día» con un punto verde.
- A la derecha: `t("{size} libres")` y el selector de volumen (solo los que no son de nube).

**Cuadro de arriba**
- En Buscar llama a `search`.
- En las demás pestañas guarda el texto como filtro de esa pestaña, una señal por `TabId`; las tareas 12 a
  17 se lo pasan a sus comandos.

**Detalles de grilla y lista**
- Pasar el mouse por una celda muestra categoría y tamaño. Clic en una celda o en la leyenda agrega `tipo:`
  al filtro.
- Las filas de nube llevan la etiqueta `t("Drive")`.
- Si `size != alloc`, el tooltip del tamaño muestra el tamaño real.
- `?` abre `HelpOverlay` con todos los atajos de `keys.ts`.

**DrivePicker**
- Aparece si `firstRun`.
- G: dice `t("nube · solo búsqueda")`.
- El botón `t("Empezar")` llama a `set_volumes`.

**Barra de atajos**
- Como la captura: `↑↓ mover · ↵ mostrar · espacio marcar · supr papelera · / filtrar · c agrupar · ? atajos`.

- [ ] **Step 1: Escribir los tests**
  - `format.test.ts`: todos los valores de arriba, más `formatRelative` en los bordes (exactamente 1 día →
    «ayer»; 7 días → «hace 1 semana»).
  - `cells.test.ts`:
    - `allocates_proportionally`: video 500 e imágenes 250, capacidad 1000, usado 750, indexado 750,
      8 celdas → `[0,0,0,0,1,1,"free","free"]`.
    - `analyzing_fills_unindexed_used`: video 250, capacidad 1000, usado 750, indexado 250, 4 celdas →
      `[0,"analyzing","analyzing","free"]`.
    - `tiny_nonzero_category_gets_one_cell`: video 990 y documentos 10, 10 celdas → 9 de video y 1 de
      documentos.
    - `without_free_uses_sum`.
    - `always_returns_exactly_cells`: 200 entradas al azar.
  - `keys.test.ts`:
    - con foco en la lista: `f` → `typeToSearch "f"`; `c` → group; `?` → help; `1`…`7` → las pestañas en el
      orden de `TabId`; espacio → mark; `Delete` → recycle; `/` → focusFilter; `Enter` → reveal;
      Ctrl+`Enter` → open; `Escape` → clear; `Backspace` en folders → up; `ArrowDown` → move 1.
    - con foco en el buscador: `c` → none; `ArrowDown` → move 1; `Enter` → reveal; Ctrl+`Enter` → open.
    - en cualquier foco: Ctrl+`f` y Ctrl+`k` → focusSearch; Ctrl+Alt+cualquier tecla → none.
- [ ] **Step 2: Correr** `npx vitest run src/format.test.ts src/grid src/keys.test.ts`: FAIL.
- [ ] **Step 3: Implementar** los módulos puros y después los componentes. En la pestaña Buscar, cada
  `input` llama a `search` y descarta las respuestas con `gen` vieja.
- [ ] **Step 4: Verificar**
  - vitest y `tsc`: PASS.
  - `ALPHADISK_NO_ELEVATE=1 npx tauri dev -- -- --cdp-port 9333`:
    - con datos nuevos, aparece el DrivePicker;
    - después de «Empezar», la grilla se pinta mientras indexa;
    - escribir «alphaterm» trae filas al toque.
  - `node scripts/cdp.mjs shot docs/screenshots/h1.png` y compararla con la captura de referencia: mismo
    orden de zonas y colores.
- [ ] **Step 5: Commit** `Interfaz base y pestaña Buscar`.

## Hito 2: modo rápido (MFT + USN)

### Task 7: Parser NTFS (sector de arranque, runlists, registros)

**Files:**
- Create: `src-tauri/src/index/mft/mod.rs`, `src-tauri/src/index/mft/boot.rs`,
  `src-tauri/src/index/mft/runlist.rs`, `src-tauri/src/index/mft/record.rs`.

**Interfaces:**
- Produces:

```rust
pub enum MftError { BadBoot, BadSignature, BadFixup, Truncated, BadRunlist, Io(io::Error) }
pub struct NtfsGeometry { pub bytes_per_sector: u32, pub cluster_size: u64, pub mft_lcn: u64, pub record_size: u32 }
pub fn parse_boot(sector: &[u8]) -> Result<NtfsGeometry, MftError>;           // OEM "NTFS    " en 3..11
pub struct Extent { pub lcn: Option<u64> /* None = sparse */, pub clusters: u64 }
pub fn decode_runlist(bytes: &[u8]) -> Result<Vec<Extent>, MftError>;
pub struct FileName { pub parent_record: u64, pub parent_seq: u16, pub name: String, pub namespace: u8 }
pub struct RawRecord { pub number: u64, pub seq: u16, pub base: Option<u64>, pub in_use: bool, pub is_dir: bool,
  pub names: Vec<FileName> /* sin los solo-DOS */, pub size: u64, pub alloc: u64, pub mtime: i64, pub attributes: u32,
  pub data_runs: Option<Vec<Extent>> /* $DATA sin nombre no residente */, pub attr_list_refs: Vec<u64> }
pub fn parse_record(buf: &mut [u8], number: u64, bytes_per_sector: u32) -> Result<RawRecord, MftError>; // aplica fixups in situ
```

**Tamaños**
- `$DATA` sin nombre residente: `size` = largo del valor y `alloc` = 0.
- No residente: `size` = data size; `alloc` = allocated size, o el compressed size si el atributo está
  comprimido o es sparse.
- Los streams con nombre (ADS) suman **solo** a `alloc`.
- `mtime` sale de la fecha de modificación de `$STANDARD_INFORMATION` (FILETIME → segundos unix).

- [ ] **Step 1: Escribir los tests**, con un `RecordBuilder` de tests que arma registros FILE con fixups.
  - `boot_sector_parses_geometry`:
    - entrada: 512 en 0x0B, 8 en 0x0D, mft_lcn 786432 en 0x30, 0xF6 en 0x40;
    - resultado: `cluster_size==4096` y `record_size==1024`.
  - `boot_rejects_non_ntfs`.
  - `runlist_decodes_relative_offsets`: `[0x21,0x18,0x34,0x56, 0x11,0x30,0x60, 0x01,0x10, 0x00]` →
    `[{Some(22068),24}, {Some(22164),48}, {None,16}]`.
  - `runlist_negative_offset`: `[0x21,0x10,0x00,0x01, 0x11,0x08,0xF0, 0x00]` → lcn 256 y después 240.
  - `record_with_resident_data`: `size==100` y `alloc==0`.
  - `record_with_nonresident_data`: 5 000 000 de tamaño y 5 001 216 asignados.
  - `record_drops_dos_names_keeps_win32`.
  - `record_hardlinks_two_win32_names`.
  - `record_not_in_use_flag`.
  - `extension_record_has_base`.
  - `sparse_data_uses_compressed_size_for_alloc`.
  - `ads_adds_to_alloc_only`.
  - `record_bad_fixup_is_error` → `Err(BadFixup)`.
  - `truncated_records_never_panic`: un registro válido cortado en cada largo de 0 a 1023, y con
    longitudes de atributo corrompidas, siempre da `Ok` o `Err`, nunca pánico.
- [ ] **Step 2: Correr** **R** `mft::`: FAIL.
- [ ] **Step 3: Implementar** con lecturas con límites revisados (sin `unsafe`, sin indexar fuera de rango).
- [ ] **Step 4: Correr** **R** `mft::`: PASS.
- [ ] **Step 5: Commit** `Parser de registros NTFS`.

### Task 8: Imagen NTFS de prueba y lector de la MFT

**Files:**
- Create: `scripts/run-elevated.mjs`, `scripts/make-ntfs-fixture.mjs`,
  `src-tauri/src/index/mft/reader.rs`, `src-tauri/tests/mft_fixture.rs`,
  `src-tauri/tests/fixtures/ntfs-small.img.gz`, `src-tauri/tests/fixtures/ntfs-small.expected.json`.
- Modify: `src-tauri/src/index/mod.rs` (mapa de registros), `Cargo.toml` (flate2 como dev-dependency).

**Interfaces:**
- Consumes: el parser (tarea 7) y `Index` (tarea 2).
- Produces:

```rust
impl Index { pub fn set_record(&mut self, id: EntryId, record: u64); pub fn entries_for_record(&self, record: u64) -> Vec<EntryId>; pub fn record_of(&self, id) -> Option<u64>; }
pub struct MftMeta { pub geometry: NtfsGeometry, pub records: u64 }
pub fn scan_mft<R: Read + Seek>(dev: &mut R, root_name: &str, progress: &dyn Fn(ScanProgress), cancel: &AtomicBool) -> Result<(Index, MftMeta), MftError>;
pub fn mft_index_from_records(records: impl IntoIterator<Item = RawRecord>, root_name: &str) -> Index; // pura
```

**`scan_mft`**
- Lee el sector 0 → geometría → registro 0 → `data_runs`.
- Lee los extents de la MFT en bloques de 4 MB y los parsea en paralelo.
- Los registros de extensión se suman a su base. Los que no están en uso o están corruptos se saltean
  (y se cuentan).
- El registro 5 es la raíz `ROOT`.
- Una entrada cuyo padre no es una carpeta en uso se cuelga de `ROOT`, no se pierde.
- La categoría por extensión va sumando en `progress` desde el primer bloque.
- Al final, `finalize`.

**`run-elevated.mjs`**
- Uso: `node scripts/run-elevated.mjs <cmd> [args…]`.
- Escribe un `.cmd` temporal que:
  - fija la carpeta del repo, `PATH` con `%USERPROFILE%\.cargo\bin` y `CARGO_BUILD_JOBS=2`;
  - corre el comando y manda la salida a un log.
- Lo lanza con
  `powershell -NoProfile -Command "Start-Process cmd -ArgumentList '/c','<cmd>' -Verb RunAs -Wait -WindowStyle Hidden"`,
  imprime el log y sale con el código del comando.

**`make-ntfs-fixture.mjs`** (corre elevado)
1. Crea con diskpart un VHD fijo de 64 MB en el scratchpad.
2. Lo adjunta, `convert mbr`, crea la partición primaria, `format fs=ntfs quick label=FIXTURE` y le asigna
   una letra libre.
3. Llena el volumen:
   - `a\b\c\deep.txt` de 1234 bytes;
   - `big.bin` de 5 000 000;
   - `tiny.txt` de 100;
   - `fragmented.bin` y `other.bin`, escritos alternando bloques de 64 KB hasta 1 MB cada uno;
   - `link-target.txt` con 3 hardlinks en carpetas distintas;
   - `many-links.txt` con 60 hardlinks en `links\`, para forzar `$ATTRIBUTE_LIST`;
   - `año-ñandú-😀.txt`;
   - `deleted.txt`, creado y borrado;
   - `withstream.txt` con un ADS `:extra` de 2000 bytes;
   - `sparse.bin` de 10 MiB lógicos y sparse;
   - `many\f0000.txt` … `f1999.txt`.
4. Escribe `expected.json` recorriendo el volumen, con `{path, size, isDir}`, los grupos de hardlinks y
   `volumeUsed`.
5. Desmonta el VHD.
6. Saca la partición del `.vhd` leyendo el MBR (LBA de inicio × 512 y tamaño), la comprime con gzip a
   `ntfs-small.img.gz` y borra el VHD temporal.

- [ ] **Step 1: Escribir los tests**
  - `mft_index_from_records_builds_tree` (unidad, con registros sintéticos): un huérfano termina bajo
    `ROOT` y el hardlink secundario sale marcado.
  - `tests/mft_fixture.rs::mft_fixture_matches_expected`: descomprime la imagen a un `Cursor` y corre
    `scan_mft`.
    - Para cada entrada esperada, `find_path` da el mismo tamaño y si es carpeta.
    - `deleted.txt` no está.
    - Los 60 nombres de `many-links.txt` están, y `subtree(ROOT)` lo cuenta una vez.
    - `sparse.bin`: `size==10<<20` y `alloc < 1<<20`.
    - `subtree(ROOT).alloc` está a menos del 2 % de `volumeUsed`.
- [ ] **Step 2: Avisar al usuario y crear la imagen (UAC: a mano):**
  `node scripts/run-elevated.mjs node scripts/make-ntfs-fixture.mjs`. Se esperan los dos archivos de
  fixtures, con el `.gz` de menos de 3 MB.
- [ ] **Step 3: Correr** **R** `--test mft_fixture` y `mft::reader`: FAIL.
- [ ] **Step 4: Implementar** `reader.rs` y los métodos de registro del `Index`.
- [ ] **Step 5: Correr** **R**: PASS.
- [ ] **Step 6: Commit** `Lector de MFT e imagen NTFS de prueba`.

### Task 9: Elevación y lectura de C: real

**Files:**
- Create: `src-tauri/src/elevation.rs`, `src-tauri/src/index/mft/live.rs`, `src-tauri/tests/live_c.rs`.
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/single_instance.rs`, `src-tauri/src/engine.rs`,
  `src-tauri/src/commands.rs`, `src/Header.tsx`.

**Interfaces:**
- Consumes: `scan_mft` (tarea 8) y el `Engine` (tarea 5).
- Produces:

```rust
pub fn is_elevated() -> bool;                                    // TokenElevation
pub enum Relaunch { Started, Cancelled, Failed(String) }
pub fn relaunch_elevated(args: &[String]) -> Relaunch;           // ShellExecuteExW "runas"; ERROR_CANCELLED (1223) → Cancelled
pub struct VolumeHandle;  impl VolumeHandle { pub fn open(letter: &str) -> io::Result<Self>; }  // \\.\C:, GENERIC_READ, comparte lectura y escritura
pub struct VolumeReader;  impl VolumeReader { pub fn new(h: Arc<VolumeHandle>, bytes_per_sector: u32) -> Self; } // Read + Seek alineado, búfer de 4 MB
```

**Arranque en `run()`**
- Si `!is_elevated()`, sin `ALPHADISK_NO_ELEVATE` ni `--no-elevate`: `relaunch_elevated(args)`. Si da
  `Started`, sale; si no, sigue en modo lento.
- Con `--replace`: `single_instance::acquire(5000)`, que espera a que la instancia sin admin suelte el
  mutex.
- La WebView2 usa `webview_dir(is_elevated())`.
- `--bench <archivo>` agrega líneas JSON `{event, ms, files, heapBytes}`, igual que `ALPHADISK_BENCH`.

**Comando `elevate`:** `relaunch_elevated(args + ["--replace"])`. Si da `Started`, `app.exit(0)`. Si se
cancela, devuelve `false` y la interfaz sigue igual.

**Encabezado:** si `!elevated`, aviso `t("Modo lento (sin admin)")` con el botón `t("Abrir como admin")`.

**Motor:** usa `Mode::Mft` si está elevado, el sistema de archivos es NTFS y el volumen no es de nube. Si
no, `Walk`.

- [ ] **Step 1: Escribir los tests**
  - `is_elevated_false_in_tests` (Claude Code corre sin admin).
  - `tests/live_c.rs`, todos `#[ignore]`:
    - `live_c_mft_scan_under_15s_and_matches_used`:
      - escaneo completo de C: en menos de 15 s;
      - `|alloc(ROOT) - (capacity-free)| / (capacity-free) < 0.02`;
      - `heap_bytes() < 150 MB`;
      - imprime archivos, ms y MB.
    - `live_c_folder_matches_walk`: el subárbol de `C:\Users\usuario\Desktop\AlphaTerm\src` da la misma
      cantidad de archivos y los mismos tamaños lógicos por MFT que por `scan_walk`.
- [ ] **Step 2: Implementar** todo lo de arriba.
- [ ] **Step 3: Correr** **R** `elevation::`: PASS. Después avisar al usuario y correr **(UAC: a mano)**
  `node scripts/run-elevated.mjs cargo test --release --test live_c -- --ignored --nocapture`: PASS, con los
  números anotados en `docs/es/Verification.md`.
- [ ] **Step 4: Verificar a mano**
  - **(UAC: a mano)** `npx tauri build --no-bundle` y abrir el exe sin admin:
    - aparece el aviso de Windows;
    - si el usuario acepta: modo rápido y «Al día» en menos de 15 s;
    - si cancela: abre en modo lento con el aviso.
  - El botón «Abrir como admin» reemplaza la ventana.
- [ ] **Step 5: Commit** `Modo rápido: elevación y lectura de la MFT de C:`.

### Task 10: Cambios en vivo por el USN journal

**Files:**
- Create: `src-tauri/src/index/mft/usn.rs`, `src-tauri/src/index/reconcile.rs`.
- Modify: `src-tauri/src/engine.rs`.

**Interfaces:**
- Consumes: `VolumeHandle` (tarea 9), `parse_record` (tarea 7) y `set_record`/`entries_for_record`
  (tarea 8).
- Produces:

```rust
pub struct JournalState { pub journal_id: u64, pub next_usn: i64 }
pub fn query_journal(h: &VolumeHandle) -> io::Result<Option<JournalState>>;   // None = inactivo (no se crea)
pub struct UsnChange { pub record: u64, pub seq: u16, pub parent_record: u64, pub reason: u32, pub name: String }
pub fn parse_usn_buffer(buf: &[u8]) -> (i64, Vec<UsnChange>);                // V2 y V3
pub fn read_record(h: &VolumeHandle, record: u64, geo: &NtfsGeometry) -> io::Result<Option<RawRecord>>; // FSCTL_GET_NTFS_FILE_RECORD; None si el número devuelto difiere o no está en uso
pub fn reconcile(idx: &mut Index, record: u64, fresh: Option<&RawRecord>) -> bool;  // único camino: alta, baja, renombre, tamaño, hardlinks
pub fn watch_usn(h: Arc<VolumeHandle>, geo: NtfsGeometry, from: JournalState, apply: impl Fn(Vec<u64>) + Send + 'static) -> JoinHandle<()>;
```

**Lazo**
- `FSCTL_READ_USN_JOURNAL` con `BytesToWaitFor=1` y `Timeout=1 s`.
- Junta los números de registro con `USN_REASON_CLOSE` y los deduplica.
- Para cada uno: `read_record` + `reconcile` con lock de escritura. Si el registro tiene `attr_list_refs`,
  lee también esos registros.
- `changed` con `Throttle(500)`.
- Si el journal está inactivo, reindexado cada 10 min.

- [ ] **Step 1: Escribir los tests**
  - `parse_usn_v2_record`: los bytes de un `USN_RECORD_V2` con razón `0x80000100` y el nombre
    UTF-16 «nuevo.txt» detrás de un next USN de 8 bytes. Da ese next y un cambio con ese nombre y CLOSE.
  - `parse_usn_v3_record`: FRN de 128 bits, se usa la parte baja.
  - Con `fake_index` + `set_record`:
    - `reconcile_create`;
    - `reconcile_delete`;
    - `reconcile_rename_moves_aggregates`;
    - `reconcile_grow_updates_size`;
    - `reconcile_hardlink_added`.
  - `page_after_remove_marks_deleted`: buscar, `remove` de una entrada del resultado y `page`. Esa fila llega
    con `deleted==true` y el nombre original; las demás, intactas.
  - `live_c.rs` `#[ignore] live_usn_reflects_create_grow_delete_under_2s`: motor sobre C: en `Ready`.
    1. Crear `%TEMP%\alphadisk-usn-<rand>.bin` de 1 MB → la búsqueda lo encuentra en menos de 2 s.
    2. Agregarle 1 MB → `size==2 MB` en menos de 2 s.
    3. Borrarlo → desaparece en menos de 2 s.
- [ ] **Step 2: Correr** **R** `usn:: reconcile:: engine::`: FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4: Correr** **R**: PASS. Después **(UAC: a mano)** el test vivo: PASS.
- [ ] **Step 5: Commit** `Cambios en vivo por USN journal`.

### Task 11: Índice guardado y puesta al día al abrir

**Files:**
- Create: `src-tauri/src/index/snapshot.rs`.
- Modify: `src-tauri/src/index/mod.rs` (`write_to`/`read_from`), `src-tauri/src/engine.rs`,
  `src-tauri/src/lib.rs` (guardar al cerrar).

**Interfaces:**
- Produces:

```rust
pub struct SnapshotHeader { pub version: u32, pub volume_serial: u32, pub mode: Mode, pub journal: Option<JournalState>, pub saved_at: i64 }
pub fn save(path: &Path, h: &SnapshotHeader, idx: &Index) -> io::Result<()>;   // escribe .tmp + rename; magia "ADSK", versión 1, checksum al final
pub fn load(path: &Path) -> io::Result<(SnapshotHeader, Index)>;               // Err si magia, versión, checksum o largo no cierran
pub enum StartupPlan { FullScan, LoadThenCatchUp { from_usn: i64 }, LoadThenRescan }
pub fn startup_plan(saved: Option<&SnapshotHeader>, live: Option<&JournalState>, mode: Mode, volume_serial: u32) -> StartupPlan;
impl Index { pub fn write_to(&self, w: &mut impl Write) -> io::Result<()> /* compacta bajas */; pub fn read_from(r: &mut impl Read) -> io::Result<Self>; }
```

**Reglas de `startup_plan`**
- Sin guardado, o con otra serie de volumen → `FullScan`.
- Modo MFT, mismo `journal_id` y `next_usn` guardado ≤ actual → `LoadThenCatchUp`.
- Otro `journal_id`, guardado en modo `Walk`, modo cambiado o journal inactivo → `LoadThenRescan`.
- Si durante la puesta al día el journal responde `ERROR_JOURNAL_ENTRY_DELETED`, se pasa a reindexar.
- Guardado: en `data_dir\index\<serie-hex>.bin`, al cerrar (`RunEvent::ExitRequested` → `shutdown`) y
  cada 10 min.

- [ ] **Step 1: Escribir los tests**
  - `roundtrip_preserves_entries_and_aggregates`: las mismas rutas, tamaños y `subtree`; las bajas
    compactadas.
  - `truncated_snapshot_is_rejected`: cortado en 7 largos distintos → `Err`.
  - `corrupted_byte_is_rejected`.
  - `startup_plan_cases`: un caso por regla.
  - `engine_loads_snapshot_before_scanning`:
    - primera corrida: raíz temporal y `shutdown()`;
    - segunda corrida: la búsqueda trae resultados mientras `phase` todavía es `Loading` o `Scanning`, con
      `up_to_date==false`.
- [ ] **Step 2: Correr** **R** `snapshot:: engine::`: FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4: Correr** **R**: PASS. **(UAC: a mano)** Abrir el build y cerrarlo, abrirlo de nuevo: hay
  datos en pantalla en menos de 2 s (`--bench`); anotarlo en `Verification.md`.
- [ ] **Step 5: Commit** `Índice guardado y puesta al día al abrir`.

## Hito 3: pestañas de espacio y acciones

### Task 12: Grandes y Tipos

**Files:**
- Create: `src-tauri/src/tabs/{mod,large,types}.rs`, `src/tabs/LargeTab.tsx`, `src/tabs/TypesTab.tsx`,
  `src/list/group.ts` (+ `group.test.ts`).
- Modify: `src-tauri/src/commands.rs`, `src/App.tsx`, `src/Legend.tsx` (clic → filtro).

**Interfaces:**
- Consumes: `Query::matches` (tarea 4) y `Engine::with_index`/`rows` (tarea 5).
- Produces:

```rust
pub fn large(idx: &Index, filter: &Query, offset: usize, limit: usize) -> (u64, Vec<EntryId>); // solo archivos vivos y no secundarios, alloc de mayor a menor; orden guardado en caché hasta el próximo cambio
pub struct ExtTotal { pub ext: String, pub bytes: u64, pub files: u64 }
pub struct CatTotal { pub cat: u8, pub bytes: u64, pub files: u64, pub exts: Vec<ExtTotal> } // de mayor a menor; top 50 + "(otras)"
pub fn types(idx: &Index) -> Vec<CatTotal>;
// comandos: large(letter, filter, offset, limit) -> { total, rows }; types(letter) -> CatTotal[]
```
```ts
export type GroupMode = "none" | "category" | "folder";
export interface Group { key: string; label: string; bytes: number; rows: EntryRow[] }
export function groupRows(rows: EntryRow[], mode: GroupMode): Group[]; // grupos de mayor a menor
```

- [ ] **Step 1: Escribir los tests**
  - `large_sorted_desc_files_only`: deja afuera carpetas, borrados y secundarios.
  - `large_applies_filter`.
  - `types_sum_matches_root_by_cat`.
  - `types_no_ext_label`: los archivos sin extensión van a `"(sin extensión)"`.
  - `group.test.ts`: por categoría y por carpeta, con el orden de grupos por bytes.
- [ ] **Step 2: Correr** **R** `tabs::` y `npx vitest run src/list`: FAIL.
- [ ] **Step 3: Implementar**
  - **Grandes:** la pantalla de la captura.
    - Clic en la leyenda agrega `tipo:` al filtro.
    - `c` va rotando el modo de agrupar.
    - Las filas `deleted` se muestran tachadas y atenuadas.
  - **Tipos:** categorías con su barra; se despliegan las extensiones; elegir una lleva a Buscar con
    `ext:x`.
- [ ] **Step 4: Correr** los tests: PASS. Verificar con CDP (captura `docs/screenshots/large.png`).
- [ ] **Step 5: Commit** `Pestañas Grandes y Tipos`.

### Task 13: Carpetas

**Files:**
- Create: `src-tauri/src/tabs/folders.rs`, `src/tabs/FoldersTab.tsx`.
- Modify: `commands.rs`, `src/App.tsx`.

**Interfaces:**
- Produces:

```rust
pub struct FolderView { pub id: EntryId, pub crumbs: Vec<(EntryId, String)>, pub totals: DirTotals, pub children: Vec<EntryId> }
pub fn folder(idx: &Index, id: Option<EntryId>, filter: &Query) -> FolderView; // hijos por alloc (subárbol si es carpeta) de mayor a menor; id inválido o borrado → raíz
// comando folder(letter, id?, filter) -> { id, crumbs, totals, rows }
```

- [ ] **Step 1: Escribir los tests**
  - `children_sorted_by_subtree`.
  - `crumbs_from_root`.
  - `filter_narrows_children`.
  - `deleted_id_falls_back_to_root`.
- [ ] **Step 2: Correr** **R** `folders::`: FAIL.
- [ ] **Step 3: Implementar**
  - La grilla usa `withFree=false` sobre `totals.by_cat`.
  - ↵ sobre una carpeta entra y Retroceso sube.
  - Las migas de pan se pueden cliquear.
- [ ] **Step 4: Correr**: PASS. Verificar con CDP navegando a `C:\Users\usuario\Desktop`.
- [ ] **Step 5: Commit** `Pestaña Carpetas`.

### Task 14: Abrir, mostrar y papelera

**Files:**
- Create: `src-tauri/src/shell.rs`, `src-tauri/src/protected.rs`, `src/actions.ts`.
- Modify: `commands.rs`, `src/list/FileList.tsx` (marcas), `src/App.tsx` (montar `ConfirmModal`).

**Interfaces:**
- Produces:

```rust
pub struct ProtectedEnv { pub windows: String, pub program_files: Vec<String>, pub program_data: String, pub system_drive: String }
impl ProtectedEnv { pub fn from_system() -> Self; }
pub fn protected_reason(path: &str, env: &ProtectedEnv) -> Option<&'static str>; // texto en español (se traduce con t() en la UI)
pub fn open_unelevated(path: &str) -> Result<(), String>;   // IShellWindows → vista del escritorio → IShellDispatch2::ShellExecute
pub fn reveal_unelevated(path: &str) -> Result<(), String>; // explorer.exe /select,"<path>" por el mismo camino
pub struct RecycleReport { pub recycled: Vec<String>, pub failed: Vec<(String, String)>, pub blocked: Vec<(String, String)> }
pub fn recycle(paths: &[String], env: &ProtectedEnv) -> RecycleReport; // los protegidos nunca llegan a IFileOperation
// comandos: open_path, reveal_path, check_protected(paths) -> [(path, reason)], recycle(paths) -> RecycleReport, open_recycle_bin, open_apps_settings ("ms-settings:appsfeatures")
```

**Rutas:** se normalizan (`\\?\`, mayúsculas, `..` resuelto de forma léxica) antes de comparar.

**Zonas protegidas** (spec 5.8), con la carpeta de sistema `C:`:
- `C:\Windows\**`, salvo `C:\Windows\Temp\**`;
- `Program Files`, `Program Files (x86)` y `Program Files\WindowsApps`;
- `C:\ProgramData\Microsoft\**`, salvo `…\Windows\WER\**`;
- `System Volume Information` y `$Recycle.Bin`;
- en la raíz: archivos `$…`, `hiberfil.sys`, `pagefile.sys` y `swapfile.sys`.

**Interfaz**
1. Espacio marca y desmarca.
2. Supr llama a `check_protected`. Si hay bloqueados, se muestra el motivo.
3. `askConfirm(t("¿Mandar {n} elementos ({size}) a la papelera?"), t("Mandar a la papelera"))` y después
   `recycle`.
4. Al final, el resumen y la lista de fallidos.

- [ ] **Step 1: Escribir los tests**
  - `protects_windows_but_not_windows_temp`.
  - `protects_program_files_and_windowsapps`.
  - `programdata_microsoft_except_wer`.
  - `protects_root_system_files_only_at_root`: `C:\Users\usuario\$x.txt` → None.
  - `normalizes_prefix_case_and_dotdot`: `\\?\c:\WINDOWS\x` → Some; `C:\Windows\..\Users\x` → None.
  - `recycle_long_unicode_path`: un archivo temporal con «ñandú😀» en una ruta de más de 260 caracteres.
    Después de `recycle` ya no existe y `C:\$Recycle.Bin\<SID>` tiene un `$I*` nuevo.
  - `recycle_blocks_protected_without_touching`: `C:\Windows\win.ini` queda en `blocked` y sigue existiendo.
- [ ] **Step 2: Correr** **R** `protected:: shell::`: FAIL.
- [ ] **Step 3: Implementar** con COM del crate `windows` (`IFileOperation`, `IShellWindows`,
  `IShellDispatch2`).
- [ ] **Step 4: Correr** **R**: PASS. **(UAC: a mano)** En la app elevada:
  - Ctrl+↵ sobre un `.txt` abre el Bloc de notas, y en el Administrador de tareas → Detalles, columna
    «Elevado», dice «No»;
  - ↵ muestra el archivo seleccionado en el Explorador.

  Anotarlo en `Verification.md`.
- [ ] **Step 5: Commit** `Abrir sin admin y papelera con zonas protegidas`.

### Task 15: Proyectos

**Files:**
- Create: `src-tauri/src/tabs/projects.rs`, `src/tabs/ProjectsTab.tsx`.
- Modify: `commands.rs`, `src/App.tsx`.

**Interfaces:**
- Produces:

```rust
pub enum HeavyKind { NodeModules, Target, Venv, PyCache, Next, Nuxt, Gradle, Turbo, ParcelCache, PytestCache, Dist, Build }
pub struct HeavyDir { pub id: EntryId, pub kind: HeavyKind, pub alloc: u64 }
pub struct Project { pub id: EntryId, pub markers: Vec<String>, pub alloc: u64, pub heavy: Vec<HeavyDir>, pub heavy_alloc: u64, pub last_activity: i64 }
pub fn detect_projects(idx: &Index) -> Vec<Project>;   // de mayor a menor por heavy_alloc
pub fn regenerate_hint(kind: HeavyKind) -> &'static str; // "npm install", "cargo build", "pip install -r requirements.txt", …
// comando projects(letter, filter) -> ProjectRow[] (Project + path + nombres de carpetas pesadas)
```

**Reglas** (spec 5.7 + decisión de la revisión)
- Los marcadores son los del spec. `.git` cuenta solo si es una carpeta con `HEAD`.
- Gana la más interna. Cada carpeta pesada pertenece al proyecto más cercano hacia arriba.
- No se buscan marcadores dentro de carpetas pesadas ni de `.git`.
- `target` solo con un `Cargo.toml` al lado. `.venv`/`venv` solo con `pyvenv.cfg` adentro. `dist`/`build`
  solo con un `package.json` al lado.
- `last_activity` = el `mtime` más nuevo de los archivos, sin contar las carpetas pesadas ni `.git`.

- [ ] **Step 1: Escribir los tests**
  - `nested_projects_innermost_wins`, con `fake_index`:
    - `Desktop\.git\config`, sin HEAD;
    - `Desktop\AlphaTerm\.git\HEAD`, `AlphaTerm\package.json` y
      `AlphaTerm\node_modules\x\package.json`;
    - `AlphaTerm\src-tauri\Cargo.toml` y `src-tauri\target\a.bin`.

    Resultado:
    - proyectos: `AlphaTerm` (con `node_modules`) y `AlphaTerm\src-tauri` (con `target`);
    - ni `Desktop` ni `node_modules\x` son proyectos.
  - `last_activity_ignores_heavy_and_git`.
  - `target_requires_cargo_toml`.
  - `venv_requires_pyvenv_cfg`.
  - `dist_requires_package_json`.
- [ ] **Step 2: Correr** **R** `projects::`: FAIL.
- [ ] **Step 3: Implementar**
  - Filas con nombre, ruta, total, `t("dependencias {size}")` con barra y última actividad.
  - Al desplegar se ven las carpetas pesadas.
  - Supr sobre un proyecto manda sus carpetas pesadas a la papelera (tarea 14), con la confirmación
    `t("Se regeneran con: {cmds}")`.
- [ ] **Step 4: Correr**: PASS. Verificar con CDP que aparecen AlphaTerm y `src-tauri` por separado.
- [ ] **Step 5: Commit** `Pestaña Proyectos`.

### Task 16: Limpieza

**Files:**
- Create: `src-tauri/src/tabs/cleanup.rs`, `src/tabs/CleanupTab.tsx`.
- Modify: `commands.rs`, `src/App.tsx`.

**Interfaces:**
- Consumes: `detect_projects` (tarea 15) y `recycle` (tarea 14).
- Produces:

```rust
pub struct CleanupEnv { pub now: i64, pub temp: String, pub windows_temp: String, pub local_appdata: String, pub appdata: String,
  pub user_profile: String, pub program_data: String, pub downloads: String }
impl CleanupEnv { pub fn from_system(now: i64) -> Self; }
pub enum GroupAction { Recycle, OpenRecycleBin }
pub struct CleanupGroup { pub key: &'static str, pub title: &'static str, pub note: Option<String>, pub items: Vec<EntryId>, pub alloc: u64, pub action: GroupAction }
pub fn cleanup_groups(idx: &Index, projects: &[Project], env: &CleanupEnv, running: &dyn Fn(&str) -> bool) -> Vec<CleanupGroup>;
```

**Grupos**, por clave y en este orden. Títulos con `t()` en la interfaz.

| Clave | Título | Qué junta |
|---|---|---|
| `temp-user` | Temporales del usuario | hijos de `%TEMP%` con su `mtime` más nuevo de hace más de 1 día |
| `temp-windows` | Temporales de Windows | lo mismo sobre `C:\Windows\Temp` |
| `browser-cache` | Cachés de navegadores | ver abajo |
| `tool-cache` | Cachés de herramientas | las carpetas `%LOCALAPPDATA%\npm-cache`, `pip\Cache`, `Yarn\Cache`, `NuGet\v3-cache` y `%USERPROFILE%\.cargo\registry\cache` |
| `crash-dumps` | Volcados de errores | hijos de `%LOCALAPPDATA%\CrashDumps` y de `%PROGRAMDATA%\Microsoft\Windows\WER\ReportArchive` y `ReportQueue` |
| `old-downloads` | Descargas viejas | hijos de Descargas sin tocar hace 90 días o más |
| `stale-deps` | Dependencias sin uso | las carpetas pesadas de proyectos con `last_activity` de hace 60 días o más |
| `recycle-bin` | Papelera | el total de `C:\$Recycle.Bin`; sin items; `OpenRecycleBin`; nota «Se vacía desde Windows» |

**`browser-cache`**
- Carpetas `Cache_Data`, `Code Cache` y `GPUCache` bajo:
  - `%LOCALAPPDATA%\Google\Chrome\User Data`;
  - `%LOCALAPPDATA%\Microsoft\Edge\User Data`;
  - `%LOCALAPPDATA%\Opera Software` y `%APPDATA%\Opera Software`.
- `cache2` bajo `%LOCALAPPDATA%\Mozilla\Firefox\Profiles`.
- Si `running("chrome.exe" | "msedge.exe" | "opera.exe" | "firefox.exe")`, la nota dice
  `Cerrá {navegador} antes: hay archivos en uso`.

En la interfaz no viene **nada** marcado.

- [ ] **Step 1: Escribir los tests** (`fake_index` + un `CleanupEnv` con rutas falsas)
  - Un test por grupo.
  - `thresholds_boundaries`: Descargas a 89 días queda afuera y a 91 entra; temporales a 23 h quedan afuera
    y a 25 h entran.
  - `browser_note_when_running`.
  - `recycle_bin_group_has_no_items`.
- [ ] **Step 2: Correr** **R** `cleanup::`: FAIL.
- [ ] **Step 3: Implementar**
  - Secciones que se pliegan, con una casilla por item y por grupo (sin marcar).
  - Pie con `t("Mandar a la papelera ({size})")`.
  - La papelera de Windows se abre con `open_recycle_bin` (`shell:RecycleBinFolder` sin elevación).
- [ ] **Step 4: Correr**: PASS. Verificar con CDP.
- [ ] **Step 5: Commit** `Pestaña Limpieza`.

### Task 17: Apps

**Files:**
- Create: `src-tauri/src/tabs/apps.rs`, `src/tabs/AppsTab.tsx`.
- Modify: `commands.rs`, `Cargo.toml` (winreg), `src/App.tsx`.

**Interfaces:**
- Produces:

```rust
pub struct UninstallEntry { pub name: String, pub publisher: Option<String>, pub location: Option<String>, pub estimated_kb: Option<u64>,
  pub install_date: Option<String>, pub system_component: bool, pub has_parent: bool }
pub fn read_uninstall_entries() -> Vec<UninstallEntry>;   // HKLM 64, HKLM WOW6432Node, HKCU
pub struct AppRow { pub name: String, pub publisher: Option<String>, pub location: Option<String>, pub bytes: u64, pub from_index: bool, pub install_date: Option<String> }
pub fn app_rows(entries: Vec<UninstallEntry>, idx: Option<&Index>) -> Vec<AppRow>;
// comando apps() -> AppRow[]
```

**Reglas de `app_rows`**
- Se saltean `SystemComponent=1`, `ParentKeyName` y las entradas sin `DisplayName`.
- Se deduplica por (nombre, ubicación).
- `bytes`:
  - el subárbol de `location`, si está en el índice y no es una carpeta compartida (raíz de unidad,
    `Program Files`, `Program Files (x86)`);
  - si no, `estimated_kb × 1024`.
- De mayor a menor.

- [ ] **Step 1: Escribir los tests**
  - `location_found_uses_subtree`.
  - `location_missing_uses_estimate`.
  - `shared_location_uses_estimate`.
  - `system_components_skipped`.
  - `duplicates_merged`.
- [ ] **Step 2: Correr** **R** `apps::`: FAIL.
- [ ] **Step 3: Implementar.**
  - Lista: ↵ muestra la carpeta.
  - Botón `t("Desinstalar")` → `open_apps_settings`.
- [ ] **Step 4: Correr**: PASS. Verificar con CDP que la lista coincide a ojo con
  Configuración › Aplicaciones.
- [ ] **Step 5: Commit** `Pestaña Apps`.

## Hito 4: entrega

### Task 18: Versiones, documentación y verificación final

**Files:**
- Create: `scripts/release.mjs`, `scripts/install.mjs`, `build-release.bat` (CRLF),
  `docs/es/Verification.md`.
- Modify: `CLAUDE.md`, `.gitignore`.

**Interfaces:**
- **`release.mjs`:** el de AlphaTerm sin el paso de traducciones ni el changelog.
  - Sube la versión en `package.json`, `tauri.conf.json`, `Cargo.toml` y `Cargo.lock` (paquete
    `alphadisk`).
  - Hace el commit «Versión X» y el tag `vX`.
  - Compila con `npx tauri build --no-bundle`, en `target\prueba` si el exe está abierto.
  - Llama a `install.mjs`. Si falla, deshace.
- **`install.mjs`:** el de AlphaTerm con `FILES = ["alphadisk.exe"]`.
  - Instala en `%LOCALAPPDATA%\AlphaDisk\versiones\<v>`.
  - Acceso directo «AlphaDisk <v>» en el escritorio y en el anclado de la barra si existe.
  - Sin tarea programada.

- [ ] **Step 1: Escribir los scripts** y `build-release.bat` (`node scripts\release.mjs %*` + `pause`,
  con CRLF). Comprobar con `file build-release.bat` que diga CRLF.
- [ ] **Step 2: Correr todo:** **R**, `npx vitest run` y `npx tsc --noEmit`: PASS.
- [ ] **Step 3: Sacar la primera versión:** `node scripts/release.mjs --minor` → 0.1.0, commit, tag `v0.1.0`,
  instalada y con acceso directo en el escritorio.
- [ ] **Step 4: Verificación final (UAC: a mano)**, con el acceso directo instalado y `--bench`:
  - índice completo de C: < 15 s;
  - al reabrir, datos en < 2 s;
  - búsquedas p95 < 50 ms (benchmark de la tarea 4 en `--release`);
  - un cambio se ve en < 2 s (test vivo de la tarea 10);
  - índice < 150 MB;
  - app completa < 400 MB, sumando `alphadisk.exe` + sus procesos `msedgewebview2.exe` hijos en el
    Administrador de tareas;
  - Google Drive aparece en Buscar con la etiqueta «Drive» y no suma a la grilla de C:.

  Anotar todo en `docs/es/Verification.md`; lo que no se cumpla se marca como no cumplido.
- [ ] **Step 5: `CLAUDE.md` final:** estado, cómo correr y probar, gotchas que aparecieron y decisiones
  tomadas.
- [ ] **Step 6: Commit** `Documentación y verificación de la 0.1.0`.
